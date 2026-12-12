//! The kept parts of v1, wired into the v2 run loop (PLAN-RUNNER-V2 step 13a): usage-limit and outage waits, the
//! return point, copy-first and the pause. Nothing is copied from `plan/run.rs`: the readers of the agent's own error
//! end are `limits.rs` and `health.rs`, the return point and the copy are `return_points` and `copy_first`, reached
//! through the same `RunEnv` the v1 run uses (so a copy-first run's real project keeps the return point).
//!
//! A wait is no failure and no try: the run says so once in its timeline, waits (the clock and the sleep are the
//! env's, so a test needs no real time) and sends the same prompt again. No agent session stays open while it waits.

use super::db::{self, Res, Status};
use crate::plan::env::RunEnv;
use crate::plan::health::{self, Down};
use crate::plan::limits::{NOTICE_MAX, limit_notice, limit_reset_at, own_error_text};
use crate::plan::turn::{Controls, TurnSetup};
use crate::store::Db;
use std::path::Path;
use std::time::Duration;

/// How long a wait sleeps between looks at the clock and at the owner's Stop and Pause.
const TICK: Duration = Duration::from_secs(5);

/// What the agent's own error end says the run must wait for.
#[derive(Clone, Debug, PartialEq)]
pub enum Wait {
    /// A usage limit that resets at this moment (milliseconds).
    Limit(i64),
    /// The proxy or the model provider is down.
    Down(Down),
}

/// How a wait ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waited {
    /// The moment came, or the provider is back: the step is tried again.
    Back,
    /// The owner pressed Stop.
    Stopped,
    /// The owner pressed Pause.
    Paused,
}

/// The proxy the paid agent's turns go through: the run's own address, else the one Claude Code's settings on this
/// machine name (for Claude Code only).
fn proxy_url(env: &dyn RunEnv, setup: &TurnSetup) -> Option<String> {
    setup
        .base_url
        .clone()
        .filter(|u| !u.trim().is_empty())
        .or_else(|| {
            (setup.provider == "claude-code" && setup.agent_override.is_none())
                .then(|| env.agent_proxy())
                .flatten()
                .filter(|u| !u.trim().is_empty())
        })
}

/// What a session's last lines say the run waits for, or None. Only the agent's own error end counts (never what a
/// step's work says or reads); a usage limit first, then an outage, then an error the knowledge release says to wait out.
/// The model provider's own address, probed when a turn failed with nothing in its lines (None: not known).
const CLAUDE_API: &str = "https://api.anthropic.com";

/// A turn that failed with no limit or outage in its lines (the agent's process ended, or never started): its error
/// text names an outage, or the proxy or the provider cannot be reached (the network is down). Then the run waits as
/// for an outage, instead of counting the failure against the step.
pub fn down_after_error(env: &dyn RunEnv, setup: &TurnSetup, note: &str) -> Option<Wait> {
    let note = note.trim();
    if !note.is_empty() && note.len() <= NOTICE_MAX * 4 && health::is_outage(note) {
        return Some(Wait::Down(Down::Provider(note.to_string())));
    }
    if let Some(url) = proxy_url(env, setup) {
        return (!env.reachable(&url)).then_some(Wait::Down(Down::Proxy(url)));
    }
    let api = (setup.provider == "claude-code" && setup.agent_override.is_none())
        .then_some(CLAUDE_API)?;
    (!env.reachable(api)).then(|| {
        Wait::Down(Down::Provider(
            "the model provider cannot be reached (the network may be down)".into(),
        ))
    })
}

pub fn detect(env: &dyn RunEnv, setup: &TurnSetup, session_id: &str, from: usize) -> Option<Wait> {
    if session_id.is_empty() {
        return None;
    }
    // Only what this turn added: a session that went on after an earlier wait still has the old error end in it.
    let all = env.session_lines(session_id);
    let lines = all.get(from..).unwrap_or_default();
    let now = jiff::Timestamp::from_millisecond(env.now_ms()).ok()?;
    for l in lines.iter().rev().take(8) {
        if let Some(notice) = limit_notice(l)
            && let Some(at) = limit_reset_at(&notice, now)
        {
            return Some(Wait::Limit(at));
        }
    }
    if let Some(notice) = lines
        .iter()
        .rev()
        .take(8)
        .find_map(|l| health::outage_notice(l))
    {
        return Some(Wait::Down(match proxy_url(env, setup) {
            Some(url) if !env.reachable(&url) => Down::Proxy(url),
            _ => Down::Provider(notice),
        }));
    }
    let known: Vec<_> = env
        .known_responses()
        .into_iter()
        .filter(|r| r.act == "wait")
        .collect();
    if known.is_empty() {
        return None;
    }
    lines.iter().rev().take(8).find_map(|l| {
        let text = own_error_text(l)?;
        let text = text.trim();
        if text.len() > NOTICE_MAX * 4 {
            return None;
        }
        known.iter().find(|r| r.matches(text)).map(|r| {
            Wait::Down(Down::Known {
                id: r.id.clone(),
                say: r.say.clone(),
                minutes: r.minutes,
            })
        })
    })
}

fn interrupted(controls: &Controls) -> Option<Waited> {
    if controls.stop_asked().is_some() {
        Some(Waited::Stopped)
    } else if controls.pausing() {
        Some(Waited::Paused)
    } else {
        None
    }
}

/// Waits until the moment (Stop or Pause ends it).
pub fn wait_until(env: &dyn RunEnv, controls: &Controls, at: i64) -> Waited {
    loop {
        if env.now_ms() >= at {
            return Waited::Back;
        }
        if let Some(w) = interrupted(controls) {
            return w;
        }
        env.sleep(TICK);
    }
}

/// Waits while it is down (Stop or Pause ends it): a proxy until its port answers again, the provider for a while that
/// grows with the outages in a row. Answers how it ended and the minutes waited.
pub fn wait_healthy(
    env: &dyn RunEnv,
    controls: &Controls,
    setup: &TurnSetup,
    down: &Down,
    in_a_row: u32,
) -> (Waited, i64) {
    let started = env.now_ms();
    let wait_ms = match down {
        Down::Known { minutes, .. } => (*minutes as i64) * 60_000,
        _ => health::provider_wait(in_a_row).as_millis() as i64,
    };
    let poll_ms = health::PROXY_POLL.as_millis() as i64;
    let proxy = match down {
        Down::Proxy(url) => Some(url.clone()),
        Down::Provider(_) | Down::Known { .. } => proxy_url(env, setup),
    };
    let mut looked = started;
    let how = loop {
        if let Some(w) = interrupted(controls) {
            break w;
        }
        let now = env.now_ms();
        let waited_enough = matches!(down, Down::Proxy(_)) || now - started >= wait_ms;
        if waited_enough && now - looked >= poll_ms.min(wait_ms) {
            looked = now;
            if proxy.as_deref().is_none_or(|u| env.reachable(u)) {
                break Waited::Back;
            }
        }
        env.sleep(TICK);
    };
    let minutes = ((env.now_ms() - started) as f64 / 60_000.0).round() as i64;
    (how, minutes)
}

/// The outage the run is in: the step, how many in a row, since when, and whether it was said.
#[derive(Clone, Debug, Default)]
pub struct Outage {
    step_id: i64,
    in_a_row: u32,
    since: i64,
    said: bool,
}

impl Outage {
    /// Another outage on this step (the count goes up when the step is the same one).
    pub fn met(&mut self, step_id: i64, now: i64) -> u32 {
        if self.in_a_row > 0 && self.step_id == step_id {
            self.in_a_row += 1;
        } else {
            *self = Outage {
                step_id,
                in_a_row: 1,
                since: now,
                said: self.said,
            };
        }
        self.in_a_row
    }

    /// A step that met outages for hours is set aside (a "server error" that never goes away is not an outage).
    pub fn too_long(&self, now: i64) -> bool {
        now - self.since >= health::GIVE_UP_AFTER.as_millis() as i64
    }

    /// True the first time in an outage: it is said once.
    pub fn say_once(&mut self) -> bool {
        !std::mem::replace(&mut self.said, true)
    }

    /// The provider answered: the next outage is a new one, said again.
    pub fn over(&mut self) {
        *self = Outage::default();
    }

    pub fn is_on(&self) -> bool {
        self.in_a_row > 0
    }
}

/// The words for the run's notice, "The model provider is not answering: the run waits and goes on by itself when it
/// is back."
pub fn outage_said(down: &Down) -> String {
    let says = down.says();
    let mut first = says.clone();
    if let Some(c) = says.get(..1) {
        first = c.to_uppercase() + &says[1..];
    }
    format!("{first}: the run waits and goes on by itself when it is back.")
}

/// What an outage that was waited out is called in the timeline.
pub fn outage_detail(down: &Down) -> String {
    match down {
        Down::Provider(notice) => format!("{} ({notice})", down.says()),
        Down::Known { id, .. } => format!("{} (knowledge: {id})", down.says()),
        Down::Proxy(_) => down.says(),
    }
}

/// The return point before the run's first step: the project's files and database, so the whole run can be rewound in
/// one action. Answers what was saved, in plain words. The env keeps it for the real project in a copy-first run.
pub fn return_point_open(
    env: &dyn RunEnv,
    root: &Path,
    run_id: &str,
    plan_file: &str,
) -> Result<String, String> {
    let also: Vec<String> = vec![crate::plan::run::folder_of(plan_file)]
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect();
    let taken = crate::snapshots::take(root, &also)
        .map_err(|e| format!("Jagnar could not record the project's files: {e}"))?;
    env.return_point_save(run_id, plan_file, &taken.id, &also)
}

/// The note every step of a copy-first run is told (its address and database are the copy's), and what the copy says
/// about itself, or None when the run names no copy that exists.
pub fn copy_notes(copy_id: &str) -> Option<(String, String)> {
    let copy = crate::copy_first::load(copy_id)?;
    Some((copy.said.clone(), crate::copy_first::step_note(&copy)))
}

/// Puts the copy's note into the plan's facts once (a run that goes on in the same copy finds it there already).
pub fn copy_fact(db: &Db, plan_id: i64, note: &str) -> Res<()> {
    if !db::facts(db, plan_id)?.iter().any(|f| f.text == note) {
        db::fact_add(db, plan_id, None, "finding", note, "")?;
    }
    Ok(())
}

/// Every step of the plan is done (a dropped step does not count): only then does a copy's work go to the project.
pub fn every_step_done(db: &Db, plan_id: i64) -> Res<bool> {
    Ok(db::steps(db, plan_id)?
        .iter()
        .all(|s| s.archived || matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)))
}

/// The run's caller ends a copy-first run with this: with every step done the copy's work is applied to the project
/// (and the return point learns the project as the apply left it), otherwise the copy is kept for the owner. Answers
/// what was said, for the Inbox. `real_root` is the real project, not the copy.
pub fn copy_first_end(
    copy_id: &str,
    real_root: &Path,
    run_id: &str,
    all_done: bool,
) -> Result<String, String> {
    let said = crate::copy_first::finish(copy_id, all_done)?;
    if all_done {
        let _ = crate::return_points::close(real_root, run_id);
    }
    Ok(said)
}

/// The copy a run of this plan goes on in: its unfinished work in the same copy (Resume, after an update or a
/// shutdown), never a new one and never the real project.
pub fn copy_going_on(copy_id: &str, real_root: &Path) -> Option<crate::copy_first::CopyState> {
    crate::copy_first::going_on(copy_id, real_root)
}
