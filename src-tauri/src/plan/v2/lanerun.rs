//! PLAN-RUNNER-LANES step 8: lanes. With "Agents at a time" above 1 the run works that many steps side by side, each
//! in its own lane: a runner of its own (its own session, controls and state) on a thread, all in the one run copy
//! (D1). The judge orders the plan's steps (`runjudge::order_lanes`: from Needs and the files in the plan index); the
//! run loop here only carries that order out (D5). Every lane start checks stop, range, budget and holds as the one-lane
//! run does.
//!
//! What the lanes share (`LaneShared`): a whole-project check waits until no lane is in a turn, and no lane starts a
//! turn while one waits or runs (D2); the files each step changed, found at each of its turn ends, so a step's checks,
//! red proof and reviews see only its own files (D3); and the plan's one judge, asked by one lane at a time. A file
//! written by an edit tool is taken by the per-file lock (step 6); a file a command wrote takes no lock, so each turn
//! end compares the lane's changed files with the other lanes' and a clash is a timeline line.

use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};

/// The run works with lanes: how many, said once at its start.
pub const LANES_EVENT: &str = "lanes_started";
/// The lane run heard the owner's Stop (once a run).
pub const HEARD_STOP_EVENT: &str = "stop_heard";
/// The lane run heard the owner's Pause (once each time it is pressed).
pub const HEARD_PAUSE_EVENT: &str = "pause_heard";
/// A step starts in a lane (`data.lane`, from 1).
pub const LANE_STARTED_EVENT: &str = "lane_started";
/// A step waits for a step at work beside it that the judge's lane order keeps it apart from.
pub const LANE_WAITS_EVENT: &str = "lane_waits";
/// Two lanes changed the same file.
pub const LANE_CLASH_EVENT: &str = "lane_clash";
/// Owner words in the run chat that name a lane went to it.
pub const LANE_WORDS_EVENT: &str = "lane_words";
/// A step at work was told that another lane changed a file it had read or named.
pub const LANE_NOTE_EVENT: &str = "lane_note";

/// How much of a step's own tool calls (the files and commands they named) is kept to tell it of other lanes' changes.
const NAMED_KEEP: usize = 200_000;

/// The lane a runner works its one step in.
#[derive(Clone, Copy, Debug)]
pub(super) struct LaneCtx {
    /// The lane's number, from 1.
    pub n: i64,
    pub step: i64,
}

/// Who changed a file, as the turn ends found it.
#[derive(Clone, Debug)]
struct Claim {
    step: i64,
    lane: i64,
    /// The file's content when the claim was made (0: gone).
    hash: u64,
    /// The lane took the file at the lock (an edit tool wrote it), so no other lane wrote it in that turn.
    sure: bool,
    /// The step is no longer at work: its claim only tells whose change a file is, never a clash.
    done: bool,
    /// How deep the step's own tool calls named the file: the number of path parts of the longest of the file and
    /// its folders they named (0: none). Several lanes keeping a file a command wrote: the deepest naming owns it.
    named: usize,
}

#[derive(Default)]
struct LaneState {
    /// The lanes in a turn now, each with the lanes that were in a turn at some time during it.
    active: BTreeMap<i64, BTreeSet<i64>>,
    /// Whole-project checks waiting for the turns to end, and whether one runs now.
    checks_wanted: usize,
    checking: bool,
    /// The steps that changed each file in this run (relative path).
    claims: BTreeMap<String, Vec<Claim>>,
    /// What each step at work named in its tool calls so far (reads too): paths and commands, slashes made forward.
    named: BTreeMap<i64, String>,
    /// Notes waiting for the run to pass on: (step to tell, file, the step that changed it).
    notes: Vec<Note>,
    /// Each step told once per content of a file: (step, file, content).
    told: BTreeSet<(i64, String, u64)>,
}

/// Another lane changed a file the step at work had read or named.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Note {
    pub step: i64,
    pub path: String,
    pub by_step: i64,
}

/// Two lanes changed the same file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Clash {
    pub path: String,
    pub other_step: i64,
    pub other_lane: i64,
    /// The lane waited for the file at the lock (an edit tool), or the turn's end found it (a command wrote it).
    pub by_lock: bool,
}

/// What the lanes of one run share.
#[derive(Default)]
pub(super) struct LaneShared {
    st: Mutex<LaneState>,
    cv: Condvar,
    judge: Mutex<()>,
}

impl LaneShared {
    fn state(&self) -> MutexGuard<'_, LaneState> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'g>(&self, g: MutexGuard<'g, LaneState>) -> MutexGuard<'g, LaneState> {
        self.cv.wait(g).unwrap_or_else(|e| e.into_inner())
    }

    /// The lane starts a turn: it waits while a whole-project check waits or runs.
    pub fn turn_begin(&self, lane: i64) {
        let mut s = self.state();
        while s.checks_wanted > 0 || s.checking {
            s = self.wait(s);
        }
        let others: BTreeSet<i64> = s.active.keys().copied().collect();
        for o in s.active.values_mut() {
            o.insert(lane);
        }
        s.active.insert(lane, others);
    }

    /// The lane's turn ended: `changed` are the files that changed during it with their content now, `mine` the files
    /// the lane took at the lock and `others` those other lanes hold. Each file is claimed for the step unless
    /// another lane holds it, or another step changed it and it has not changed since (when that lane was in a turn
    /// while this one ran and wrote it without the lock, either can have written it, and both keep it). Answers the
    /// clashes: a file the lane took at the lock that another step at work changed too, and a file another step at
    /// work changed whose lane was in no turn while this one ran (only this lane can have changed it since).
    /// `said` is the turn's tool calls (their inputs): a file another step's calls named deeper, unchanged since, is
    /// that step's, not this one's (`named_depth`).
    pub fn turn_end(
        &self,
        ctx: LaneCtx,
        changed: &[(String, u64)],
        mine: &BTreeSet<String>,
        others: &BTreeSet<String>,
        said: &str,
    ) -> Vec<Clash> {
        let said = said.replace("\\\\", "/").replace('\\', "/");
        let mut s = self.state();
        let overlap = s.active.remove(&ctx.n).unwrap_or_default();
        let mut clashes = Vec::new();
        for (path, hash) in changed {
            if others.contains(path) && !mine.contains(path) {
                continue;
            }
            let named = named_depth(path, &said);
            let claims = s.claims.entry(path.clone()).or_default();
            let mut theirs = false;
            for c in claims.iter().filter(|c| c.step != ctx.step) {
                if mine.contains(path) {
                    if !c.done {
                        clashes.push(Clash {
                            path: path.clone(),
                            other_step: c.step,
                            other_lane: c.lane,
                            by_lock: true,
                        });
                    }
                } else if c.hash == *hash
                    && (c.sure || !overlap.contains(&c.lane) || c.named > named)
                {
                    theirs = true;
                } else if overlap.contains(&c.lane) || c.done {
                    // Both lanes were in a turn and no lock tells who wrote it: both keep it. A done step's file
                    // changed again is this step's change.
                } else {
                    clashes.push(Clash {
                        path: path.clone(),
                        other_step: c.step,
                        other_lane: c.lane,
                        by_lock: false,
                    });
                }
            }
            if theirs {
                continue;
            }
            // Every other step at work that read or named this very file hears of the change once.
            let parts = path.split('/').filter(|p| !p.is_empty()).count();
            let already: BTreeSet<i64> = claims
                .iter()
                .filter(|c| c.hash == *hash)
                .map(|c| c.step)
                .collect();
            let tell: Vec<i64> = s
                .named
                .iter()
                .filter(|(st, text)| {
                    **st != ctx.step
                        && !already.contains(st)
                        && parts > 0
                        && named_depth(path, text) == parts
                })
                .map(|(st, _)| *st)
                .collect();
            for st in tell {
                if s.told.insert((st, path.clone(), *hash)) {
                    s.notes.push(Note {
                        step: st,
                        path: path.clone(),
                        by_step: ctx.step,
                    });
                }
            }
            let claims = s.claims.entry(path.clone()).or_default();
            let sure = mine.contains(path);
            match claims.iter_mut().find(|c| c.step == ctx.step) {
                Some(c) => {
                    c.hash = *hash;
                    c.sure = sure;
                    c.named = c.named.max(named);
                }
                None => claims.push(Claim {
                    step: ctx.step,
                    lane: ctx.n,
                    hash: *hash,
                    sure,
                    done: false,
                    named,
                }),
            }
        }
        self.cv.notify_all();
        clashes
    }

    /// Runs a whole-project check once no lane is in a turn (D2); no turn starts until it is done.
    pub fn check<T>(&self, f: impl FnOnce() -> T) -> T {
        {
            let mut s = self.state();
            s.checks_wanted += 1;
            while !s.active.is_empty() || s.checking {
                s = self.wait(s);
            }
            s.checks_wanted -= 1;
            s.checking = true;
        }
        struct Done<'s>(&'s LaneShared);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.state().checking = false;
                self.0.cv.notify_all();
            }
        }
        let _done = Done(self);
        f()
    }

    /// The files the step changed so far (D3).
    /// A file several lanes keep that another step's tool calls named deeper is that step's (unless this step wrote
    /// it at the lock).
    pub fn own(&self, step: i64) -> BTreeSet<String> {
        self.state()
            .claims
            .iter()
            .filter(|(_, cs)| {
                cs.iter().any(|c| {
                    c.step == step
                        && (c.sure || !cs.iter().any(|o| o.step != step && o.named > c.named))
                })
            })
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// The step's own tool calls named these paths and commands (reads too).
    pub fn heard(&self, step: i64, text: &str) {
        if text.is_empty() {
            return;
        }
        let text = text.replace("\\\\", "/").replace('\\', "/");
        let mut s = self.state();
        let kept = s.named.entry(step).or_default();
        kept.push_str(&text);
        if kept.len() > NAMED_KEEP {
            let mut cut = kept.len() - NAMED_KEEP;
            while !kept.is_char_boundary(cut) {
                cut += 1;
            }
            kept.drain(..cut);
        }
    }

    /// The notes waiting to be passed on to the steps at work.
    pub fn take_notes(&self) -> Vec<Note> {
        std::mem::take(&mut self.state().notes)
    }

    /// The step left its lane: its claims only tell whose change a file is from now on.
    pub fn step_done(&self, step: i64) {
        let mut s = self.state();
        s.named.remove(&step);
        s.notes.retain(|n| n.step != step);
        for c in s.claims.values_mut().flatten().filter(|c| c.step == step) {
            c.done = true;
        }
    }

    /// One lane at a time asks the plan's judge.
    pub fn judge_turn(&self) -> MutexGuard<'_, ()> {
        self.judge.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// How deep a turn's tool calls (`said`, backslashes made slashes) named a file: the number of parts of the longest of
/// the path and its folders that `said` holds, bounded by something that is not part of a name on both sides
/// (0: none). `cp -r src/qp-auth content/plugins/qp-auth` names content/plugins/qp-auth/inc/a.php 3 deep, `ls
/// content/plugins` 2 deep.
pub(super) fn named_depth(path: &str, said: &str) -> usize {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let part_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    for n in (1..=parts.len()).rev() {
        let want = parts[..n].join("/");
        let found = said.match_indices(&want).any(|(i, _)| {
            let before = said[..i].chars().next_back();
            let after = said[i + want.len()..].chars().next();
            !before.is_some_and(part_char) && !after.is_some_and(part_char)
        });
        if found {
            return n;
        }
    }
    0
}

/// The inputs of the tool calls in one agent line that can write files (commands and edit tools; reads name files they
/// do not change), for `named_depth`.
pub(super) fn writing_calls(line: &str) -> String {
    const WRITERS: &[&str] = &[
        "Bash",
        "PowerShell",
        "Write",
        "Edit",
        "MultiEdit",
        "NotebookEdit",
    ];
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return String::new();
    };
    if v["type"].as_str() != Some("assistant") {
        return String::new();
    }
    v["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| {
            b["type"].as_str() == Some("tool_use")
                && WRITERS.contains(&b["name"].as_str().unwrap_or(""))
        })
        .map(|b| format!("{}\n", b["input"]))
        .collect()
}

/// The files and commands the tool calls in one agent line named, reads included (paths, commands, patterns; never a
/// written file's content), to tell a step of another lane's change to a file it relies on.
pub(super) fn named_calls(line: &str) -> String {
    const KEYS: &[&str] = &["file_path", "notebook_path", "path", "command"];
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return String::new();
    };
    if v["type"].as_str() != Some("assistant") {
        return String::new();
    }
    let mut out = String::new();
    for b in v["message"]["content"].as_array().into_iter().flatten() {
        if b["type"].as_str() != Some("tool_use") {
            continue;
        }
        for k in KEYS {
            if let Some(t) = b["input"][*k].as_str() {
                out.push_str(t);
                out.push('\n');
            }
        }
    }
    out
}

/// What a step's agent is told when another lane changed a file it read or named.
pub(super) fn lane_note_text(by_step: &str, path: &str) -> String {
    format!(
        "Note from the runner: step {by_step}, working beside you in another lane, just changed {path}, which you read \
         or named earlier. Read it again before you rely on it or edit it; keep its changes."
    )
}

/// A file's content as a number (0: the file is gone).
/// PLAN-JUDGE-CHAT step 5: words for a step's agent sent to the run's own controls (a rule saved in the plan's chat,
/// the judge tab's words for a step at work) reach the lanes at work: each such message names its step and tells any
/// other step's agent to ignore it. With no lane at work they are dropped (later steps read rules from their packet).
pub(super) fn told_to_lanes(run: &Controls, ctl: &[Controls], busy: &[Option<Step>]) {
    for words in run.take_told() {
        for (i, _) in busy.iter().enumerate().filter(|(_, b)| b.is_some()) {
            ctl[i].tell_agent(&words);
        }
    }
}

fn file_hash(root: &Path, rel: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    match std::fs::read(root.join(rel)) {
        Ok(b) => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            b.hash(&mut h);
            h.finish().max(1)
        }
        Err(_) => 0,
    }
}

/// What a lane's thread sends the run loop.
enum Msg {
    Event(AgentEvent),
    Done {
        lane: usize,
        step: Box<Step>,
        worked: Res<Worked>,
        report: Box<RunReport>,
        budget_stop: Option<String>,
    },
}

/// Words the owner typed in the run chat that name a lane ("lane 2: ..." or "step 5: ..."), with the rest.
pub(super) fn named_lane(words: &str, lanes: &[Option<String>]) -> Option<(usize, String)> {
    let t = words.trim();
    let lower = t.to_lowercase();
    for (kind, by_step) in [("lane", false), ("step", true)] {
        let Some(rest) = lower.strip_prefix(kind) else {
            continue;
        };
        let rest_t = &t[t.len() - rest.len()..];
        let r = rest_t.trim_start();
        let end = r
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
            .unwrap_or(r.len());
        let name = r[..end].trim_end_matches('.');
        if name.is_empty() {
            continue;
        }
        let lane = if by_step {
            lanes.iter().position(|n| n.as_deref() == Some(name))
        } else {
            name.parse::<usize>()
                .ok()
                .filter(|n| *n >= 1 && *n <= lanes.len() && lanes[*n - 1].is_some())
                .map(|n| n - 1)
        };
        if let Some(i) = lane {
            let said = r[end..]
                .trim_start_matches(|c: char| c == ':' || c == ',' || c == '-' || c.is_whitespace())
                .to_string();
            return Some((i, if said.is_empty() { t.to_string() } else { said }));
        }
    }
    None
}

impl<'a> Runner<'a> {
    /// A runner for one step in lane `n`: the run's setup and judge, its own session, controls and state.
    fn lane_runner<'b>(
        &self,
        ctx: LaneCtx,
        controls: &'b Controls,
        shared: Arc<LaneShared>,
    ) -> Res<Runner<'b>>
    where
        'a: 'b,
    {
        let mut r = Runner::new(&self.db, self.plan_id, self.cfg.clone(), self.env, controls)?;
        r.lane = Some(ctx);
        r.shared = Some(shared);
        Ok(r)
    }

    /// A lane's turn starts (`one_turn`): it waits for checks, then the project as it is now, to tell its own changes
    /// at the turn's end. None for a one-lane run.
    pub(super) fn lane_turn_begin(&self) -> Option<Option<String>> {
        let (l, sh) = (self.lane?, self.shared.as_ref()?);
        sh.turn_begin(l.n);
        Some(self.snapshot().ok())
    }

    /// A lane's turn ended: its changed files are claimed for its step, and every clash with another lane is a
    /// timeline line.
    pub(super) fn lane_turn_end(
        &self,
        step: &Step,
        session: Option<&str>,
        begun: Option<Option<String>>,
        said: &str,
    ) -> Res<()> {
        let (Some(begun), Some(l), Some(sh)) = (begun, self.lane, self.shared.clone()) else {
            return Ok(());
        };
        let root = self.cfg.root.clone();
        let rel = |p: &str| {
            Path::new(p)
                .strip_prefix(&root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| p.replace('\\', "/"))
        };
        let held = crate::plan::v2::locks::held(&self.db, &self.cfg.run_id).unwrap_or_default();
        let mine: BTreeSet<String> = held
            .iter()
            .filter(|h| Some(h.session.as_str()) == session)
            .map(|h| rel(&h.path))
            .collect();
        let others: BTreeSet<String> = held
            .iter()
            .filter(|h| Some(h.session.as_str()) != session)
            .map(|h| rel(&h.path))
            .collect();
        let plan_file = self.plan_file.replace('\\', "/");
        let mut paths: BTreeSet<String> = begun
            .and_then(|snap| {
                crate::snapshots::changes(&root, &snap, &[], false, &|p| p == plan_file).ok()
            })
            .map(|c| c.changes.iter().map(|c| c.path.clone()).collect())
            .unwrap_or_default();
        paths.extend(mine.iter().cloned());
        let changed: Vec<(String, u64)> = paths
            .into_iter()
            .map(|p| {
                let h = file_hash(&root, &p);
                (p, h)
            })
            .collect();
        let clashes = sh.turn_end(l, &changed, &mine, &others, said);
        if clashes.is_empty() {
            return Ok(());
        }
        let all = db::steps(&self.db, self.plan_id)?;
        for c in clashes {
            let other = all
                .iter()
                .find(|s| s.id == c.other_step)
                .map_or_else(|| "?".to_string(), |s| s.number.clone());
            let how = if c.by_lock {
                "the lock held this lane's write until that turn ended".to_string()
            } else {
                "found at the turn's end (a command wrote it, which takes no lock)".to_string()
            };
            self.line(
                Some(step.id),
                LANE_CLASH_EVENT,
                &format!(
                    "step {} (lane {}) changed {}, which step {other} (lane {}) changed too; {how}",
                    step.number, l.n, c.path, c.other_lane
                ),
                json!({"path": c.path, "lane": l.n, "other_step": c.other_step, "other_lane": c.other_lane, "by_lock": c.by_lock}),
            )?;
        }
        Ok(())
    }

    /// The owner's Stop, Pause and mode go to every lane.
    fn mirror(&self, ctl: &[Controls]) {
        let stop = self.controls.stop_asked();
        let pausing = self.controls.pausing();
        let mode = self.controls.mode();
        for c in ctl {
            match stop {
                Some(StopAsk::Now) if c.stop_asked() != Some(StopAsk::Now) => c.stop_now(),
                Some(StopAsk::Gentle) if c.stop_asked().is_none() => c.stop(),
                _ => {}
            }
            if pausing && !c.pausing() {
                c.pause();
            }
            if let Some(m) = &mode
                && c.mode().as_ref() != Some(m)
            {
                c.set_mode(m);
            }
        }
    }

    /// Another lane changed a file a step at work read or named: that step's agent is told to read it again, and the
    /// timeline has a line for it.
    fn pass_notes(&mut self, sh: &LaneShared, ctl: &[Controls], busy: &[Option<Step>]) -> Res<()> {
        let notes = sh.take_notes();
        if notes.is_empty() {
            return Ok(());
        }
        let all = db::steps(&self.db, self.plan_id)?;
        let number = |id: i64| {
            all.iter()
                .find(|s| s.id == id)
                .map_or_else(|| "?".to_string(), |s| s.number.clone())
        };
        for n in notes {
            let Some(i) = busy
                .iter()
                .position(|b| b.as_ref().is_some_and(|b| b.id == n.step))
            else {
                continue;
            };
            let by = number(n.by_step);
            ctl[i].tell_agent(&lane_note_text(&by, &n.path));
            self.line(
                Some(n.step),
                LANE_NOTE_EVENT,
                &format!(
                    "step {} (lane {}) was told that step {by} changed {}, which it had read or named",
                    number(n.step),
                    i + 1,
                    n.path
                ),
                json!({"path": n.path, "lane": i + 1, "by_step": n.by_step}),
            )?;
        }
        Ok(())
    }

    /// The owner's words in the run chat: words that name a lane at work ("lane 2: ..." or "step 5: ...") go to that
    /// lane's agent; any other words go to the plan's judge, which passes those about a step at work to its lane.
    fn route_words(&mut self, ctl: &[Controls], busy: &[Option<Step>]) -> Res<()> {
        let words = self.controls.take_all_said();
        if words.is_empty() {
            return Ok(());
        }
        let names: Vec<Option<String>> = busy
            .iter()
            .map(|b| b.as_ref().map(|s| s.number.clone()))
            .collect();
        let mut to_judge = Vec::new();
        for w in words {
            match named_lane(&w, &names) {
                Some((i, said)) => {
                    ctl[i].owner_message(&said);
                    let step = busy[i].as_ref().map(|s| s.id);
                    self.line(
                        step,
                        LANE_WORDS_EVENT,
                        &format!(
                            "your words went to lane {} (step {})",
                            i + 1,
                            names[i].clone().unwrap_or_default()
                        ),
                        json!({"lane": i + 1}),
                    )?;
                }
                None => to_judge.push(w),
            }
        }
        if to_judge.is_empty() {
            return Ok(());
        }
        let all = db::steps(&self.db, self.plan_id)?;
        let step = busy
            .iter()
            .flatten()
            .next()
            .cloned()
            .or_else(|| all.iter().find(|s| !finished(s)).cloned())
            .or_else(|| all.last().cloned());
        if let Some(step) = step {
            // PLAN-JUDGE-CHAT step 2: the judge passes words about a step at work to the lane running it.
            let at_work: Vec<runjudge::AtWork> = busy
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    b.as_ref().map(|s| runjudge::AtWork {
                        step: s.clone(),
                        lane: Some(i + 1),
                        controls: &ctl[i],
                    })
                })
                .collect();
            self.judge_reads_chat(&step, &to_judge, false, &at_work)?;
        }
        Ok(())
    }

    /// The run with lanes: up to `cfg.lanes` steps at once, in the judge's lane order. Answers how the run ended
    /// early (stopped, paused) as the one-lane loop does.
    pub(super) fn run_lanes(
        &mut self,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<Option<(&'static str, String)>> {
        let n = self.cfg.lanes.max(1) as usize;
        let apart = match runjudge::order_lanes(&self.db, self.plan_id, Some(&self.cfg.run_id)) {
            Ok(a) => a,
            Err(e) => {
                self.line(None, crate::plan::v2::index::FAILED_EVENT, &e, json!({}))?;
                BTreeMap::new()
            }
        };
        self.line(
            None,
            LANES_EVENT,
            &format!("{n} agents at a time, in the judge's lane order (the plan index)"),
            json!({"lanes": n}),
        )?;
        let _seat = crate::plan::v2::lanes::GATE.join(&self.cfg.run_id, n);
        let shared = Arc::new(LaneShared::default());
        self.shared = Some(shared.clone());
        let ctl: Vec<Controls> = (0..n).map(|_| Controls::default()).collect();
        let (tx, rx) = mpsc::channel::<Msg>();
        let mut busy: Vec<Option<Step>> = vec![None; n];
        let mut ended: Option<(&'static str, String)> = None;
        let mut waits: HashSet<(i64, i64)> = HashSet::new();
        // dirova 2026-12-17: whether the run heard the owner's Stop and Pause is written once each, so a run that goes on
        // after one shows whether it ever reached the run.
        let (mut heard_stop, mut heard_pause) = (false, false);
        let r = std::thread::scope(|s| -> Res<()> {
            loop {
                self.mirror(&ctl);
                if !heard_stop && self.stop_asked() {
                    heard_stop = true;
                    self.line(
                        None,
                        HEARD_STOP_EVENT,
                        "the run heard your Stop: no new step starts; steps at work end",
                        json!({}),
                    )?;
                }
                if self.controls.pausing() != heard_pause {
                    heard_pause = !heard_pause;
                    if heard_pause {
                        self.line(
                            None,
                            HEARD_PAUSE_EVENT,
                            "the run heard your Pause: no new step starts; steps at work pause",
                            json!({}),
                        )?;
                    }
                }
                told_to_lanes(self.controls, &ctl, &busy);
                self.route_words(&ctl, &busy)?;
                self.pass_notes(&shared, &ctl, &busy)?;
                if ended.is_none() && self.stop_asked() {
                    ended = Some(("stopped", "Stopped by you.".into()));
                }
                let mut started = false;
                // No step starts while a Pause waits for the steps at work.
                if ended.is_none() && !self.controls.pausing() {
                    let order = work_order(&db::steps(&self.db, self.plan_id)?);
                    for id in order {
                        let Some(free) = busy.iter().position(Option::is_none) else {
                            break;
                        };
                        if self.stop_asked() {
                            ended = Some(("stopped", "Stopped by you.".into()));
                            break;
                        }
                        let all = db::steps(&self.db, self.plan_id)?;
                        let Some(step) = all.iter().find(|s| s.id == id).cloned() else {
                            continue;
                        };
                        if busy.iter().flatten().any(|b| b.id == step.id)
                            || finished(&step)
                            || step.status.parked()
                            || !self.cfg.covers(&step, &all)
                        {
                            continue;
                        }
                        if let Some(c) = change::holding(&self.db, &step)? {
                            if self.held.insert((step.id, c.id)) {
                                self.line(
                                    Some(step.id),
                                    change::HELD_EVENT,
                                    &format!("step {}: waits for plan change {} (your confirm); every other step goes on", step.number, c.id),
                                    json!({"change_id": c.id, "handover": false}),
                                )?;
                            }
                            continue;
                        }
                        let subs: Vec<&Step> = all
                            .iter()
                            .filter(|c| c.parent_id == Some(step.id))
                            .collect();
                        if waits_for_subs(&step, &all) {
                            continue;
                        }
                        if let Some(why) = unmet(&step, &all) {
                            if self.skipped.insert(step.id) {
                                self.line(
                                    Some(step.id),
                                    "step_skipped",
                                    &format!("step {}: {why}", step.number),
                                    json!({}),
                                )?;
                            }
                            continue;
                        }
                        // The judge's lane order: a step kept apart from one at work waits for it.
                        if let Some((other, why)) = busy.iter().flatten().find_map(|b| {
                            apart
                                .get(&step.id)
                                .and_then(|v| v.iter().find(|a| a.step_id == b.id))
                                .map(|a| (b.clone(), a.why.clone()))
                        }) {
                            if waits.insert((step.id, other.id)) {
                                self.line(
                                    Some(step.id),
                                    LANE_WAITS_EVENT,
                                    &format!(
                                        "step {}: waits for step {} at work beside it ({why})",
                                        step.number, other.number
                                    ),
                                    json!({"other_step": other.id}),
                                )?;
                            }
                            continue;
                        }
                        if !subs.is_empty() && subs.iter().all(|c| finished(c) || c.status.gone()) {
                            // A parent whose sub-steps are done: its own checks decide, here (D2 waits for the lanes).
                            if self.parent_done(&step)? {
                                started = true;
                                if let Some(e) = self.pause_after(&step, true)? {
                                    ended = Some(e);
                                    break;
                                }
                                continue;
                            }
                        }
                        if self.cfg.budget_usd > 0.0 {
                            let spent = self.run_cost()?;
                            if spent >= self.cfg.budget_usd {
                                let m = format!(
                                    "The run reached its budget of ${:.2} (spent ${spent:.2}) before step {}. Raise the budget and resume to go on.",
                                    self.cfg.budget_usd, step.number
                                );
                                self.line(
                                    Some(step.id),
                                    "budget_reached",
                                    &m,
                                    json!({"budget_usd": self.cfg.budget_usd, "spent_usd": spent}),
                                )?;
                                self.report.budget_reached = Some(self.cfg.budget_usd);
                                self.tell_budget(&step, &m)?;
                                ended = Some(("stopped", m));
                                break;
                            }
                        }
                        if !crate::plan::v2::lanes::GATE.try_start(&self.cfg.run_id) {
                            break;
                        }
                        started = true;
                        let lane = free + 1;
                        self.line(
                            Some(step.id),
                            LANE_STARTED_EVENT,
                            &format!("step {} starts in lane {lane}", step.number),
                            json!({"lane": lane}),
                        )?;
                        ctl[free].reset();
                        self.mirror(&ctl[free..=free]);
                        let ctx = LaneCtx {
                            n: lane as i64,
                            step: step.id,
                        };
                        let mut lr = self.lane_runner(ctx, &ctl[free], shared.clone())?;
                        busy[free] = Some(step.clone());
                        let tx = tx.clone();
                        s.spawn(move || {
                            let events = tx.clone();
                            // A lane that panics still tells the run it ended, so the run never waits for it forever.
                            let worked =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    lr.work(&step, &mut |e: &AgentEvent| {
                                        let _ = events.send(Msg::Event(e.clone()));
                                    })
                                }))
                                .unwrap_or_else(|p| {
                                    let why = p
                                        .downcast_ref::<String>()
                                        .cloned()
                                        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                                        .unwrap_or_else(|| "a lane stopped on an error".into());
                                    Err(rusqlite::Error::ToSqlConversionFailure(why.into()))
                                });
                            let _ = tx.send(Msg::Done {
                                lane: free,
                                step: Box::new(step),
                                worked,
                                budget_stop: lr.budget_stop.take(),
                                report: Box::new(std::mem::take(&mut lr.report)),
                            });
                        });
                    }
                }
                if busy.iter().all(Option::is_none) {
                    if ended.is_none() && self.controls.pausing() {
                        ended = Some(("paused", "Paused. Resume to go on.".into()));
                    }
                    if ended.is_some() {
                        break;
                    }
                    if !started {
                        // Nothing left to start: words the owner typed may still add a step (as the one-lane run).
                        let before = db::steps(&self.db, self.plan_id)?.len();
                        self.late_words()?;
                        if db::steps(&self.db, self.plan_id)?.len() == before {
                            break;
                        }
                    }
                    continue;
                }
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(Msg::Event(e)) => forward(&e),
                    Ok(Msg::Done {
                        lane,
                        step,
                        worked,
                        report,
                        budget_stop,
                    }) => {
                        busy[lane] = None;
                        crate::plan::v2::lanes::GATE.ended(&self.cfg.run_id);
                        shared.step_done(step.id);
                        self.take_report(*report);
                        match worked? {
                            Worked::Stopped => {
                                if ended.is_none() {
                                    ended = Some((
                                        "stopped",
                                        budget_stop.unwrap_or_else(|| "Stopped by you.".into()),
                                    ));
                                }
                            }
                            Worked::Paused => {
                                if !matches!(ended, Some(("paused", _))) {
                                    ended = Some((
                                        "paused",
                                        format!("Paused in step {}. Resume to go on.", step.number),
                                    ));
                                }
                                for (c, b) in ctl.iter().zip(&busy) {
                                    if b.is_some() {
                                        c.pause();
                                    }
                                }
                            }
                            w => {
                                if let Some(e) = self.pause_after(&step, w == Worked::Done)?
                                    && ended.is_none()
                                {
                                    ended = Some(e);
                                }
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            Ok(())
        });
        // Events sent after the last step ended are still shown.
        while let Ok(Msg::Event(e)) = rx.try_recv() {
            forward(&e);
        }
        if matches!(ended, Some(("paused", _))) {
            self.controls.clear_pause();
        }
        self.shared = None;
        r?;
        Ok(ended)
    }

    /// What a lane's step gave goes into the run's report.
    fn take_report(&mut self, r: RunReport) {
        self.report.done.extend(r.done);
        self.report.set_aside.extend(r.set_aside);
        self.report.not_verified.extend(r.not_verified);
        self.report.review_findings.extend(r.review_findings);
        if r.budget_reached.is_some() {
            self.report.budget_reached = r.budget_reached;
        }
    }
}
