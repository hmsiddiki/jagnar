//! The loop guard (docs/RUNNER-V2.md section 6; PLAN-RUNNER-V2 step 15). What stops a step from going in circles is
//! not a counter: every repeat must be different and must move.
//!
//! 1. Progress is measured: each failed try records how many of the step's checks pass after it. 1/3 to 2/3 is
//!    progress; the same count with the same failures is not.
//! 2. Every failure has a fingerprint: the failing checks' names, the normalised first error line and the set of files
//!    the try touched. The same fingerprint again means the work is going in circles.
//! 3. A repeat that is not new is not allowed. A failed check goes back to the same session while the work moves.
//!    When it stops moving, the session writes its handover and **fresh eyes** take over: a new session (one model up
//!    when the agent has a stronger one) with the handover and the approaches already tried and why each failed. It
//!    names a different approach with `approach_name` before it starts; the code compares it with the tried list and
//!    refuses one the list already holds, and the runner checks nothing until an approach is accepted.
//!
//! When fresh eyes also stop moving, the doctor takes over (`doctor.rs`, from `run.rs`). There is no count of
//! tries, sessions or refusals anywhere: a step goes on for as long as it moves.

use super::db::{self, Res, Step};
use super::handover::part;
use super::redproof::Changed;
use super::run::Verdict;
use crate::plan::turn::TurnSetup;
use crate::store::Db;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// The timeline line the loop guard writes for every failed try: its fingerprint, the checks passing and the verdict.
pub const PROGRESS_EVENT: &str = "progress_judged";
/// Fresh eyes took the step over (a naming of the approach is due until `NAMED_EVENT`).
pub const FRESH_EYES_EVENT: &str = "fresh_eyes";
/// A session named its approach and the code accepted it.
pub const NAMED_EVENT: &str = "approach_named";
/// A named approach was already in the tried list.
pub const REFUSED_EVENT: &str = "approach_refused";

/// A failed try as the loop guard sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failure {
    /// The stage that failed (`checks`, `red_proof`, `secrets`, `static`, `whole_project`).
    pub stage: String,
    /// The failing checks' names (for the other stages, the stage).
    pub checks: Vec<String>,
    /// The first error line, normalised (temp paths, addresses, times and line:column numbers left out).
    pub first_error: String,
    /// The files the try touched.
    pub files: Vec<String>,
}

static TEST_COUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r", \d+ tests ran, \d+ failed$").unwrap());
static ERROR_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)error|fail|panic|assert|expected|not found|does not|doesn't|cannot|can't|denied|refused|exception|traceback|undefined|missing|no such").unwrap()
});
static TEMP_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(/private)?/(tmp|var/folders)/\S*|[A-Za-z]:\\Users\\[^\\\s]+\\AppData\\Local\\Temp\\\S*",
    )
    .unwrap()
});
static HEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"0x[0-9a-fA-F]+|\b[0-9a-f]{8,}\b").unwrap());
static TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b\d+(\.\d+)?\s?(ms|µs|us|ns|s|sec|secs|seconds)\b").unwrap());
static LINE_COL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":\d+(:\d+)?\b").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// An error line with what changes from run to run left out, so the same failure reads the same.
pub fn normalise(line: &str) -> String {
    let l = TEMP_PATH.replace_all(line, "<temp>");
    let l = HEX.replace_all(&l, "<hex>");
    let l = TIME.replace_all(&l, "<time>");
    let l = LINE_COL.replace_all(&l, ":_");
    let l = SPACE.replace_all(&l, " ");
    crate::plan::js::cut(l.trim(), 300).to_string()
}

impl Failure {
    /// What failed in a verdict, and the files the try touched.
    pub fn of(v: &Verdict, changes: &[Changed]) -> Failure {
        let stage = v.stage.unwrap_or("check").to_string();
        let mut checks = Vec::new();
        let mut first_error = String::new();
        if stage == "checks" {
            for f in &v.failures {
                let mut lines = f.lines();
                let head = lines.next().unwrap_or("").trim().trim_end_matches(':');
                checks.push(TEST_COUNT.replace(head, "").to_string());
                if first_error.is_empty() {
                    let rest: Vec<&str> = lines.map(str::trim).filter(|l| !l.is_empty()).collect();
                    first_error = rest
                        .iter()
                        .find(|l| ERROR_LINE.is_match(l))
                        .or(rest.first())
                        .map_or_else(|| head.to_string(), |l| l.to_string());
                }
            }
        } else {
            checks.push(stage.clone());
            first_error = v
                .failures
                .first()
                .and_then(|f| f.lines().next())
                .unwrap_or("")
                .to_string();
        }
        let files: BTreeSet<String> = changes.iter().map(|c| c.path.clone()).collect();
        Failure {
            stage,
            checks,
            first_error: normalise(&first_error),
            files: files.into_iter().collect(),
        }
    }

    /// The failures without the files: two tries with the same key fail the same way.
    pub fn key(&self) -> String {
        format!("{}\n{}", self.checks.join("\n"), self.first_error)
    }

    /// Failing check names + the normalised first error line + the set of files touched.
    pub fn fingerprint(&self) -> String {
        crate::files::fingerprint(format!("{}\n{}", self.key(), self.files.join("\n")).as_bytes())
    }
}

fn short(fp: &str) -> &str {
    &fp[..fp.len().min(16)]
}

/// An earlier failed try of the step, from its loop-guard line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub attempt_id: i64,
    pub try_no: i64,
    pub fingerprint: String,
    pub key: String,
    pub stage: String,
    pub first_error: String,
    pub passing: i64,
}

/// The step's failed tries, oldest first (every run).
pub fn seen(db: &Db, step: &Step) -> Res<Vec<Seen>> {
    Ok(db::timeline(db, step.plan_id, 0)?
        .into_iter()
        .filter(|e| e.step_id == Some(step.id) && e.event == PROGRESS_EVENT)
        .map(|e| {
            let s = |k: &str| e.data[k].as_str().unwrap_or("").to_string();
            Seen {
                attempt_id: e.data["attempt_id"].as_i64().unwrap_or(0),
                try_no: e.data["try_no"].as_i64().unwrap_or(0),
                fingerprint: s("fingerprint"),
                key: s("key"),
                stage: s("stage"),
                first_error: s("first_error"),
                passing: e.data["passing"].as_i64().unwrap_or(0),
            }
        })
        .collect())
}

/// Whether a failed try moves, compared with the step's earlier failed tries, and why (in words). `passing` is the
/// number of the step's checks passing after it, of `total`.
pub fn compare(f: &Failure, passing: i64, total: i64, earlier: &[Seen]) -> (bool, String) {
    let Some(prev) = earlier.last() else {
        return (
            true,
            "the first failed try: its failures go back to the same session".into(),
        );
    };
    if passing > prev.passing {
        return (
            true,
            format!(
                "progress: {}/{total} → {passing}/{total} checks pass",
                prev.passing
            ),
        );
    }
    let fp = f.fingerprint();
    if let Some(same) = earlier.iter().find(|s| s.fingerprint == fp) {
        return (
            false,
            format!(
                "the same failure as try {} again (fingerprint {}): going in circles",
                same.try_no,
                short(&fp)
            ),
        );
    }
    if passing < prev.passing {
        return (
            false,
            format!(
                "fewer checks pass: {}/{total} → {passing}/{total}",
                prev.passing
            ),
        );
    }
    if f.key() == prev.key {
        return (
            false,
            format!(
                "no progress: {passing}/{total} checks pass as before, with the same failure ({})",
                f.first_error
            ),
        );
    }
    (
        true,
        format!(
            "the failure changed ({}): back to the same session",
            f.first_error
        ),
    )
}

/// The loop guard's verdict on a failed try.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Judgement {
    pub fingerprint: String,
    pub moving: bool,
    pub why: String,
}

/// Judges a failed try (the attempt is not finished yet) and writes the loop guard's line in the timeline.
pub fn judge(
    db: &Db,
    run_id: &str,
    step: &Step,
    attempt: &db::Attempt,
    v: &Verdict,
    changes: &[Changed],
    passing: i64,
) -> Res<Judgement> {
    let f = Failure::of(v, changes);
    let total = db::checks(db, step.plan_id, Some(step.id))?.len() as i64;
    let earlier = seen(db, step)?;
    let (moving, why) = compare(&f, passing, total, &earlier);
    let fingerprint = f.fingerprint();
    db::timeline_add(
        db,
        step.plan_id,
        Some(run_id),
        Some(step.id),
        "runner",
        PROGRESS_EVENT,
        &format!("step {}: {why}", step.number),
        &json!({
            "attempt_id": attempt.id, "try_no": attempt.try_no, "fingerprint": fingerprint, "key": f.key(),
            "stage": f.stage, "checks": f.checks, "first_error": f.first_error, "files": f.files,
            "passing": passing, "total": total, "moving": moving, "why": why,
        }),
    )?;
    Ok(Judgement {
        fingerprint,
        moving,
        why,
    })
}

/// A failed try in the tried list: the approach its session named (empty when none was named), why it failed and its
/// fingerprint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tried {
    pub approach: String,
    pub why: String,
    pub fingerprint: String,
}

impl Tried {
    /// One line: `approach "…": checks failed: … [fingerprint …]`.
    pub fn line(&self) -> String {
        let named = if self.approach.is_empty() {
            String::new()
        } else {
            format!("approach \"{}\": ", self.approach)
        };
        format!(
            "{named}{} [fingerprint {}]",
            self.why,
            short(&self.fingerprint)
        )
    }
}

/// The step's failed tries as the runner saw them (every run), oldest first. The handover's runner record and the
/// fresh-eyes list both read it.
pub fn tried(db: &Db, step: &Step) -> Res<Vec<Tried>> {
    let attempts = db::attempts(db, step.id)?;
    Ok(seen(db, step)?
        .into_iter()
        .map(|s| Tried {
            approach: attempts
                .iter()
                .find(|a| a.id == s.attempt_id)
                .map(|a| a.approach.clone())
                .unwrap_or_default(),
            why: format!("{} failed: {}", s.stage, s.first_error),
            fingerprint: s.fingerprint,
        })
        .collect())
}

/// The approaches already tried and why each failed: those named by sessions whose tries failed (the last failure
/// each), then each line of every handover's Tried and failed (the agents' own words).
pub fn approaches(db: &Db, step: &Step) -> Res<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for t in tried(db, step)?
        .into_iter()
        .filter(|t| !t.approach.is_empty())
    {
        match out.iter_mut().find(|(a, _)| *a == t.approach) {
            Some(known) => known.1 = t.why,
            None => out.push((t.approach, t.why)),
        }
    }
    for (_, _, body) in db::handovers(db, step.id)? {
        for line in part(&body, "tried_and_failed").lines() {
            let line = line.trim().trim_start_matches(['-', '*', '•']).trim();
            if !line.is_empty() && !out.iter().any(|(a, _)| a == line) {
                out.push((line.to_string(), String::new()));
            }
        }
    }
    Ok(out)
}

const FILLER: &[&str] = &[
    "the",
    "and",
    "with",
    "for",
    "from",
    "into",
    "onto",
    "that",
    "this",
    "then",
    "than",
    "again",
    "instead",
    "use",
    "using",
    "try",
    "trying",
    "tried",
    "way",
    "approach",
    "new",
    "different",
    "other",
    "another",
    "same",
    "once",
    "more",
    "now",
    "just",
    "also",
    "its",
    "it's",
    "all",
    "out",
];

/// The approach part of a tried line ("approach: why it failed" keeps "approach").
fn approach_part(text: &str) -> &str {
    let t = text.trim();
    let cut = [": ", " because ", " — ", " - ", " but "]
        .iter()
        .filter_map(|s| t.find(s))
        .min();
    match cut {
        Some(i) if !t[..i].trim().is_empty() => t[..i].trim(),
        _ => t,
    }
}

/// A word without its ending, so "writing", "writes" and "write" read the same.
fn stem(w: &str) -> &str {
    for end in ["ing", "ed", "es", "s", "e"] {
        if w.len() > end.len() + 2 && w.ends_with(end) && !(end == "s" && w.ends_with("ss")) {
            return &w[..w.len() - end.len()];
        }
    }
    w
}

fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !FILLER.contains(w))
        .map(|w| stem(w).to_string())
        .collect()
}

/// Whether a named approach is one already tried, by code: the same content words (filler such as "again", "instead"
/// or "different" left out), most of them shared, or every word of the new one inside the tried one.
pub fn same_approach(new: &str, tried: &str) -> bool {
    let (a, b) = (words(approach_part(new)), words(approach_part(tried)));
    if a.is_empty() || b.is_empty() {
        let (x, y) = (
            approach_part(new).trim().to_lowercase(),
            approach_part(tried).trim().to_lowercase(),
        );
        return !x.is_empty() && x == y;
    }
    let shared = a.intersection(&b).count();
    let all = a.union(&b).count();
    shared * 10 >= all * 6 || (shared == a.len() && a.len() >= 2)
}

/// The tried approach a named one repeats (and why it failed), or None when it is new.
pub fn refusal(db: &Db, step: &Step, approach: &str) -> Res<Option<(String, String)>> {
    Ok(approaches(db, step)?
        .into_iter()
        .find(|(a, _)| same_approach(approach, a)))
}

/// Fresh eyes took the step over in this run and no approach has been accepted since (nor has the doctor taken over):
/// the runner checks nothing yet.
pub fn naming_due(db: &Db, run_id: &str, step_id: i64) -> Res<bool> {
    let events: Vec<db::Event> = db::timeline_of_run(db, run_id)?
        .into_iter()
        .filter(|e| e.step_id == Some(step_id))
        .collect();
    let Some(at) = events.iter().rposition(|e| e.event == FRESH_EYES_EVENT) else {
        return Ok(false);
    };
    Ok(!events[at..]
        .iter()
        .any(|e| e.event == NAMED_EVENT || e.event == super::doctor::CALLED_EVENT))
}

/// The model fresh eyes work with: one up from the stuck session's in the agent's list (strongest first), when the
/// agent has a stronger one; else the same model.
pub fn stronger_model(setup: &TurnSetup, model: &str) -> String {
    let agent = setup.agent_override.as_deref().unwrap_or(&setup.provider);
    if agent == "claude-code"
        && let Some(i) = crate::plan::prompts::CLAUDE_CODE_MODELS
            .iter()
            .position(|m| *m == model)
        && i > 0
    {
        return crate::plan::prompts::CLAUDE_CODE_MODELS[i - 1].to_string();
    }
    model.to_string()
}

/// What the stuck session is told: no further fix; its handover, with the approach it took and why it failed.
pub fn handover_request(step: &Step, why: &str) -> String {
    format!(
        "(Jagnar: the runner checked step {} and it is not moving: {why}. A new session takes over with fresh eyes. \
         Do not try another fix now. Write the handover with handover_write (all eight parts): under Tried and failed, \
         each approach you took and why it failed, one line each (\"approach: why it failed\"), so the new session does \
         not take it again; Next action is what you would look at first now. Do not call step_ready. Then stop and \
         answer \"Handed over\".)",
        step.number
    )
}

/// Fresh eyes' first message: why, the packet (brief → contract → handover → facts → checks → grants), the
/// approaches already tried and why each failed, and the rule: name a different approach before anything else.
pub fn fresh_eyes_prompt(
    db: &Db,
    step: &Step,
    why: &str,
    packet: &str,
    plan_file: &str,
    gap: Option<&str>,
) -> Res<String> {
    let warn = gap.map_or(String::new(), |g| {
        format!(" The runner found a gap in that handover that its session did not put right: {g}. Check that part yourself.")
    });
    let file = if plan_file.is_empty() {
        String::new()
    } else {
        format!(" Do not edit {plan_file}: it is the plan's view and only the runner writes it.")
    };
    let mut list: Vec<String> = approaches(db, step)?
        .into_iter()
        .map(|(a, w)| {
            if w.is_empty() {
                format!("- {a}")
            } else {
                format!("- {a}: {w}")
            }
        })
        .collect();
    list.extend(
        tried(db, step)?
            .iter()
            .map(|t| format!("- (failed try) {}", t.line())),
    );
    Ok(format!(
        "(Jagnar: step {} stopped moving ({why}), so you take it over with fresh eyes, in a new session. The runner \
         checked the last session's handover against the diff and the check results.{warn})\n\n{packet}\n\n\
         ## Approaches already tried, and why each failed\n{}\n\nBefore you change anything, name the approach you \
         will take with approach_name. It must differ from every approach above: the runner compares it with this \
         list by code and refuses one the list already holds, and it checks nothing until an approach is accepted. \
         Then work it through. Keep the handover's Decisions and mind its Traps. When you think the step is done, \
         finish with step_ready, giving each claim and its proof; if your context grows too big, you hand over with \
         handover_write.{file}",
        step.number,
        list.join("\n")
    ))
}

/// Fresh eyes ended a turn with no approach accepted: name one first (with what was refused, if anything).
pub fn name_first(refused: &[(String, String)]) -> String {
    if refused.is_empty() {
        return "(Jagnar: name your approach with approach_name before anything else. Fresh eyes must take an approach \
                that is not in the tried list, and the runner checks nothing until one is accepted. Then do the work \
                and call step_ready.)"
            .into();
    }
    let said: Vec<String> = refused
        .iter()
        .map(|(a, t)| format!("\"{a}\" (already tried as \"{t}\")"))
        .collect();
    format!(
        "(Jagnar: the runner refused {}. Name an approach that is not in the tried list with approach_name, then do \
         the work and call step_ready.)",
        said.join(", ")
    )
}

/// The refusals in a turn's events: (approach named, the tried one it repeats).
pub fn refusals(events: &[db::Event]) -> Vec<(String, String)> {
    events
        .iter()
        .filter(|e| e.event == REFUSED_EVENT)
        .map(|e| {
            let s = |k: &str| e.data[k].as_str().unwrap_or("").to_string();
            (s("approach"), s("tried"))
        })
        .collect()
}

/// The approach accepted in a turn's events (the last one named), if any.
pub fn named(events: &[db::Event]) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|e| e.event == NAMED_EVENT)
        .and_then(|e| e.data["approach"].as_str().map(str::to_string))
}

/// The data of a refused approach (the tool writes it).
pub fn refused_data(approach: &str, tried: &str, session_id: &str) -> Value {
    json!({"approach": approach, "tried": tried, "session_id": session_id})
}

#[cfg(test)]
#[path = "loopguard_tests.rs"]
mod tests;
