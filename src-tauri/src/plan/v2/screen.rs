//! The run screen (docs/RUNNER-V2.md section 10, "One timeline per run"; PLAN-RUNNER-V2 step 26). What the window
//! shows of a v2 plan at any moment, read from the v2 tables and the timeline, never from a second record:
//!
//! - **Doing now**: the run at work and each step it is working, with what the step's newest timeline line says.
//! - **Waiting for**: the unsigned start form, every open blocker (with the confirm it waits for, if any), every plan
//!   change card waiting for the owner, a usage limit or provider outage the run waits out by itself, and a step set
//!   aside with no blocker (with the reason it was set aside).
//! - **Spend**: what each step's attempts cost, in this run and in all runs, shown as information only. It is never a
//!   question and never a limit.
//! - **The timeline**: every line, read after an id (the window's newest) and before an id (paging back), with a page
//!   size only when the caller asks for one. Nothing caps what can be read.
//!
//! Read only: nothing here writes a row. No counters anywhere.

use super::blockers;
use super::change;
use super::db::{self, Event, Res, Status, Step};
use super::startform;
use crate::store::Db;
use rusqlite::OptionalExtension;
use serde::Serialize;
use std::collections::HashMap;

/// The run the screen (and the end report) is about: the plan's newest v2 run by default.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunLine {
    pub id: String,
    /// running / finished / stopped / … as the run wrote it.
    pub status: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

/// A step the run is working now.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Doing {
    pub step: String,
    pub title: String,
    pub model: String,
    /// When its current attempt began (None when it has none yet).
    pub since: Option<i64>,
    /// The step's newest timeline line in this run: what it is doing.
    pub now: String,
    /// Who wrote that line (runner / agent / doctor / owner) and when.
    pub actor: String,
    pub at: Option<i64>,
    /// Lanes plan step 5: the piece of the step at work now, in one line ("Step 3 · piece 2/4: <title>").
    pub piece: Option<String>,
    /// Lanes plan step 8: the lane the step works in (from 1), when the run works with lanes.
    pub lane: Option<i64>,
}

/// One thing the run waits for.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    /// start_form / blocker / change / limit / outage / set_aside / owner_step
    pub kind: String,
    /// The step it holds ("" for the whole plan).
    pub step: String,
    /// What it waits for, in plain words.
    pub text: String,
    /// The owner's part: an answer, a confirm, or nothing (the run waits it out by itself).
    pub yours: String,
    /// The Inbox item that carries it, if any.
    pub inbox: Option<String>,
}

/// What a step has spent: information only.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spend {
    pub step: String,
    pub title: String,
    /// open / working / done / set_aside / dropped
    pub status: String,
    /// In the run on the screen.
    pub run_usd: f64,
    /// In every run of the plan.
    pub usd: f64,
    pub at_work: bool,
    /// The tokens its turns used in the run on the screen, and the seconds its agent worked in it.
    pub run_tokens: i64,
    pub run_secs: f64,
    /// The slim meter of the step in the run on the screen (PLAN-SLIM step 9): sessions, tokens by kind, start-up
    /// size, index calls against whole reads, fetched-back cuts; the judge's and the checker's turns count too.
    pub meter: super::meter::Meter,
}

/// The run screen of a v2 plan.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub plan_id: i64,
    pub title: String,
    pub plan_status: String,
    pub run: Option<RunLine>,
    pub doing: Vec<Doing>,
    pub waiting: Vec<Waiting>,
    pub spend: Vec<Spend>,
    /// The slim meter of the run on the screen over all its steps and the plan's own questions (PLAN-SLIM step 9).
    pub meter: super::meter::Meter,
    pub run_usd: f64,
    pub usd: f64,
    /// The newest timeline id, so the window reads only what came after it.
    pub last_event: i64,
    /// The owner's remembered decisions in force in this plan's project (newest first), each one he may take back.
    pub decisions: Vec<DecisionLine>,
    /// What the plan's judge settled alone in the newest run (step 52), each one the owner may overturn.
    pub judged: Vec<super::runjudge::Judged>,
    /// Steps set aside with no question to the owner open: the Plan view offers Try again and Skip on them (F27).
    pub set_aside: Vec<String>,
    /// Steps that wait for the owner (the owner chose to leave them open): the Plan view offers "I did it".
    #[serde(default)]
    pub for_owner: Vec<String>,
}

/// One remembered owner decision as the window lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionLine {
    pub id: i64,
    /// "you allowed deploy host basevm376 on 8 Dec, for this project".
    pub text: String,
    /// The owner's own words, when he gave them.
    pub words: String,
    pub said_no: bool,
    /// Given in another plan of the project (it holds here because it is for the whole project).
    pub other_plan: bool,
}

/// The owner's decisions that hold for this plan: its own and the project-wide ones (newest first).
pub fn decisions(db: &Db, plan_id: i64) -> Res<Vec<DecisionLine>> {
    let project = db::plan_project(db, plan_id)?;
    Ok(db::decisions_of_project(db, &project)?
        .into_iter()
        .filter(|g| g.granted_by == "owner" && (g.plan_id == plan_id || g.scope == "project"))
        .map(|g| DecisionLine {
            id: g.id,
            text: g.reminder(),
            words: g.words.clone(),
            said_no: g.said_no,
            other_plan: g.plan_id != plan_id,
        })
        .collect())
}

/// A timeline line as the window shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub id: i64,
    pub at: i64,
    pub run_id: Option<String>,
    pub actor: String,
    pub event: String,
    /// The step's number ("" for a line about the plan or the run).
    pub step: String,
    pub text: String,
}

/// A part of the timeline.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub lines: Vec<Line>,
    /// Older lines exist before the first one here (only when a page size was asked).
    pub more_before: bool,
}

/// The event names that mean the run waits something out by itself (while one is a step's newest line), and the
/// kind the screen shows.
const WAITS: &[(&str, &str)] = &[("limit_wait", "limit"), ("outage_wait", "outage")];

pub fn newest_run(db: &Db, plan_id: i64) -> Res<Option<RunLine>> {
    db.conn()
        .query_row(
            "SELECT id, status, started_at, ended_at FROM v2_runs WHERE plan_id = ?1
             ORDER BY started_at DESC, rowid DESC LIMIT 1",
            [plan_id],
            |r| {
                Ok(RunLine {
                    id: r.get(0)?,
                    status: r.get(1)?,
                    started_at: r.get(2)?,
                    ended_at: r.get(3)?,
                })
            },
        )
        .optional()
}

/// A timeline line in plain words: its reason, or its event name when it has none.
pub fn words(e: &Event) -> String {
    let reason = e.reason.trim();
    if reason.is_empty() {
        e.event.replace('_', " ")
    } else {
        reason.to_string()
    }
}

fn line(e: &Event, numbers: &HashMap<i64, String>) -> Line {
    Line {
        id: e.id,
        at: e.at,
        run_id: e.run_id.clone(),
        actor: e.actor.clone(),
        event: e.event.clone(),
        step: e
            .step_id
            .and_then(|id| numbers.get(&id).cloned())
            .unwrap_or_default(),
        text: words(e),
    }
}

fn numbers(steps: &[Step]) -> HashMap<i64, String> {
    steps.iter().map(|s| (s.id, s.number.clone())).collect()
}

/// The timeline lines after `after` (0: from the start) and before `before`, oldest first. With `size`, only the
/// newest `size` of them and whether older ones are left; without it, every one.
pub fn page(
    db: &Db,
    plan_id: i64,
    after: i64,
    before: Option<i64>,
    size: Option<usize>,
) -> Res<Page> {
    let mut events = db::timeline_between(db, plan_id, after, before)?;
    let mut more_before = false;
    if let Some(n) = size.filter(|n| *n < events.len()) {
        events.drain(..events.len() - n);
        more_before = true;
    }
    let numbers = numbers(&db::steps(db, plan_id)?);
    Ok(Page {
        lines: events.iter().map(|e| line(e, &numbers)).collect(),
        more_before,
    })
}

/// The run screen of the plan: doing now, waiting for, spend.
pub fn screen(db: &Db, plan_id: i64) -> Res<Screen> {
    let plan = db::plan_get(db, plan_id)?;
    let steps = db::steps(db, plan_id)?;
    let run = newest_run(db, plan_id)?;
    let running = run.as_ref().filter(|r| r.status == "running");
    let events = db::timeline(db, plan_id, 0)?;
    let last_event = events.last().map_or(0, |e| e.id);
    // The newest line of each step, in the run on the screen (any line when there is no run yet).
    let mut newest: HashMap<i64, &Event> = HashMap::new();
    let mut newest_set_aside: HashMap<i64, &Event> = HashMap::new();
    let mut lanes: HashMap<i64, i64> = HashMap::new();
    for e in &events {
        let Some(id) = e.step_id else { continue };
        if run
            .as_ref()
            .is_none_or(|r| e.run_id.as_deref() == Some(r.id.as_str()))
        {
            newest.insert(id, e);
            if e.event == "lane_started"
                && let Some(n) = e.data["lane"].as_i64()
            {
                lanes.insert(id, n);
            }
        }
        if e.event == "step_set_aside" {
            newest_set_aside.insert(id, e);
        }
    }

    let mut doing = Vec::new();
    let mut waiting = Vec::new();
    if let Some(why) = startform::waits(db, plan_id)? {
        waiting.push(Waiting {
            kind: "start_form".into(),
            step: String::new(),
            text: why,
            yours: "Answer the start form once.".into(),
            inbox: None,
        });
    }

    for s in steps.iter().filter(|s| !s.archived) {
        let at_work = s.status == Status::Working && running.is_some();
        if at_work {
            let attempts = db::attempts(db, s.id)?;
            let current = attempts
                .iter()
                .rev()
                .find(|a| running.is_some_and(|r| r.id == a.run_id));
            let last = newest.get(&s.id);
            doing.push(Doing {
                step: s.number.clone(),
                title: s.title.clone(),
                model: current
                    .map(|a| a.model.clone())
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| s.model.clone()),
                since: current.map(|a| a.started_at),
                now: last.map(|e| words(e)).unwrap_or_else(|| "starting".into()),
                actor: last
                    .map(|e| e.actor.clone())
                    .unwrap_or_else(|| "runner".into()),
                at: last.map(|e| e.at),
                piece: {
                    let ps = super::pieces::of_step(db, s.id)?;
                    ps.iter()
                        .find(|p| p.state == super::pieces::RUNNING)
                        .map(|p| super::pieces::label(&s.number, p, ps.len()))
                },
                lane: lanes.get(&s.id).copied(),
            });
            if let Some(e) = last
                && let Some((_, kind)) = WAITS.iter().find(|(ev, _)| *ev == e.event)
            {
                waiting.push(Waiting {
                    kind: (*kind).into(),
                    step: s.number.clone(),
                    text: words(e),
                    yours: String::new(),
                    inbox: None,
                });
            }
        }
    }
    let (spend, run_usd, usd) = spend(
        db,
        &steps,
        run.as_ref().map(|r| r.id.as_str()),
        running.is_some(),
    )?;
    let meter = match &run {
        Some(r) => super::meter::total(&super::meter::of_run(db, &r.id)?),
        None => Default::default(),
    };

    let by_id: HashMap<i64, &Step> = steps.iter().map(|s| (s.id, s)).collect();
    let mut blocked: Vec<i64> = Vec::new();
    for b in db::blockers_open(db, plan_id)? {
        let step = b.step_id.and_then(|id| by_id.get(&id).copied());
        if let Some(s) = step {
            blocked.push(s.id);
        }
        let card = b
            .pending
            .get("card")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let yours = if card.is_empty() {
            "Answer it in the Inbox; the other steps go on.".to_string()
        } else {
            format!("Your confirm: {card}")
        };
        waiting.push(Waiting {
            kind: "blocker".into(),
            step: step.map(|s| s.number.clone()).unwrap_or_default(),
            text: format!(
                "{}: {}",
                upper_first(blockers::kind_words(&b.kind)),
                b.need.trim()
            ),
            yours,
            inbox: Some(blockers::key(b.id)),
        });
    }
    for c in change::pending(db, plan_id)? {
        waiting.push(Waiting {
            kind: "change".into(),
            step: c
                .step_id
                .and_then(|id| by_id.get(&id))
                .map(|s| s.number.clone())
                .unwrap_or_default(),
            text: c.card.trim().to_string(),
            yours: if change::is_lesson(&c) {
                "Confirm or leave the retro's lesson; no step waits for it.".into()
            } else {
                "Confirm or leave the plan change; only the steps it touches wait.".into()
            },
            inbox: Some(change::key(c.id)),
        });
    }
    for s in steps
        .iter()
        .filter(|s| !s.archived && s.status == Status::SetAside && !blocked.contains(&s.id))
    {
        let why = newest_set_aside
            .get(&s.id)
            .map(|e| words(e))
            .unwrap_or_else(|| "set aside".into());
        waiting.push(Waiting {
            kind: "set_aside".into(),
            step: s.number.clone(),
            text: why,
            yours: String::new(),
            inbox: None,
        });
    }

    for s in steps.iter().filter(|s| !s.archived) {
        match s.status {
            Status::Waiting => {
                let ready = db::owner_step(db, s.id)?
                    .map(|o| o.ready)
                    .unwrap_or_default();
                waiting.push(Waiting {
                    kind: "owner_step".into(),
                    step: s.number.clone(),
                    text: if ready.trim().is_empty() {
                        "the step is yours to do".into()
                    } else {
                        ready.trim().to_string()
                    },
                    yours: "Do your part, then mark the step done.".into(),
                    inbox: None,
                });
            }
            Status::Skipped => waiting.push(Waiting {
                kind: "owner_step".into(),
                step: s.number.clone(),
                text: "you chose to do this step yourself; the run does not touch it".into(),
                yours: "Do it, then mark the step done.".into(),
                inbox: None,
            }),
            _ => {}
        }
    }

    let judged = match &run {
        Some(r) => super::runjudge::judged(db, plan_id, Some(&r.id))?,
        None => Vec::new(),
    };
    Ok(Screen {
        plan_id,
        title: plan.title,
        plan_status: plan.status,
        run,
        doing,
        waiting,
        spend,
        meter,
        run_usd,
        usd,
        last_event,
        decisions: decisions(db, plan_id)?,
        judged,
        set_aside: set_aside(db, plan_id)?,
        for_owner: steps
            .iter()
            .filter(|s| !s.archived && matches!(s.status, Status::Waiting | Status::Skipped))
            .map(|s| s.number.clone())
            .collect(),
    })
}

/// The numbers of the steps set aside that wait for no answer of the owner's (those are answered in the Inbox).
fn set_aside(db: &Db, plan_id: i64) -> Res<Vec<String>> {
    let asked: Vec<i64> = db::blockers_open(db, plan_id)?
        .iter()
        .filter_map(|b| b.step_id)
        .collect();
    Ok(db::steps(db, plan_id)?
        .into_iter()
        .filter(|s| s.status == Status::SetAside && !asked.contains(&s.id))
        .map(|s| s.number)
        .collect())
}

/// What each step has spent, in the run `run_id` and in every run of the plan, with the totals (run, all): information
/// only, never a limit. A step is listed when it has attempts or is at work (`running`: the run is at work). The run
/// screen and the end report (`report.rs`) both read it.
pub fn spend(
    db: &Db,
    steps: &[Step],
    run_id: Option<&str>,
    running: bool,
) -> Res<(Vec<Spend>, f64, f64)> {
    let mut out = Vec::new();
    let (mut run_usd, mut usd) = (0.0, 0.0);
    let metered = match run_id {
        Some(r) => super::meter::of_run(db, r)?,
        None => HashMap::new(),
    };
    for s in steps.iter().filter(|s| !s.archived) {
        let attempts = db::attempts(db, s.id)?;
        let at_work = s.status == Status::Working && running;
        let all: f64 = attempts.iter().map(|a| a.cost).sum();
        let in_run: Vec<&db::Attempt> = attempts
            .iter()
            .filter(|a| run_id.is_some_and(|r| a.run_id == r))
            .collect();
        let this: f64 = in_run.iter().map(|a| a.cost).sum();
        usd += all;
        run_usd += this;
        if !attempts.is_empty() || at_work {
            out.push(Spend {
                step: s.number.clone(),
                title: s.title.clone(),
                status: s.status.as_str().into(),
                run_usd: this,
                usd: all,
                at_work,
                run_tokens: in_run.iter().map(|a| a.usage.tokens()).sum(),
                run_secs: in_run.iter().map(|a| a.usage.seconds).sum(),
                meter: metered.get(&Some(s.id)).copied().unwrap_or_default(),
            });
        }
    }
    Ok((out, run_usd, usd))
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
