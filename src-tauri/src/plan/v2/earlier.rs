//! Done steps stay done. A step's own checks were run once, when it was verified; a later step (or a chat, or a hand
//! edit between runs) could break that work and the run still ended "finished" (a dirova run: step 54 broke Enter to
//! save, step 19's dashboard links went to 404 pages, and every step read done). So the done steps' own checks run
//! again:
//! - after every later step, as a stage of its verify: a check that passed and fails now is that step's fault (sent
//!   back to fix it; the plan's judge reads it first, like the other mechanical gates);
//! - before the run's first step: a check that fails now was broken since its step was done; the judge reads it and a
//!   step really broken is opened again for this run;
//! - at the plan's end, in the evidence of the judge's last verdict (which sends fixes to a worker session).
//!
//! Checks a person reads (eyes), checks that send something real (`once`) and test commands the whole-project compare
//! already runs are left out.

use super::baseline::Probe;
use super::checks::{self, Env};
use super::db::{self, Check, Res, Status, Step};
use super::view;
use crate::store::Db;
use std::collections::HashSet;

/// A step's verify found it broke a done step's check (data: the check's id). The step's next try runs that check
/// again even though it now reads failed.
pub const BROKEN_EVENT: &str = "earlier_broken";
/// A done step opened again at the run's start: its own check fails now.
pub const REOPENED_EVENT: &str = "step_reopened";
/// The verify stage's name (gate.rs).
pub const STAGE: &str = "earlier_steps";
/// The judge question's kind at the run's start.
pub const START_KIND: &str = "done_step_broken";
/// The heading of the end evidence's list; `run::evidence_fails` reads it.
pub const END_MARK: &str = "Done steps whose own checks fail now";

/// Whether a check can be run again to see that its step's work still holds.
pub fn rerunnable(c: &Check, probes: &[Probe]) -> bool {
    if c.kind == "eyes" || c.spec["once"].as_bool() == Some(true) {
        return false;
    }
    if c.kind == "tests"
        && let Some(cmd) = c.spec["command"].as_str()
        && probes
            .iter()
            .any(|p| p.kind == "tests" && p.command.trim() == cmd.trim())
    {
        return false;
    }
    true
}

/// A done step of the plan (archived steps are older work the run does not hold).
pub fn done(s: &Step) -> bool {
    s.status == Status::Done && !s.archived
}

/// The checks `step_id` broke on an earlier try, in any run.
pub fn broken_by(db: &Db, plan_id: i64, step_id: i64) -> Res<HashSet<i64>> {
    Ok(db::timeline(db, plan_id, 0)?
        .into_iter()
        .filter(|e| e.event == BROKEN_EVENT && e.step_id == Some(step_id))
        .filter_map(|e| e.data["check_id"].as_i64())
        .collect())
}

/// A done step's check that failed when run again.
#[derive(Clone, Debug)]
pub struct Broken {
    pub step_id: i64,
    pub number: String,
    pub title: String,
    pub check: Check,
    pub output: String,
}

impl Broken {
    /// The words that name it, the same on every try (the gate's key; no output).
    pub fn item(&self) -> String {
        format!(
            "step {} ({}): {}",
            self.number,
            self.title,
            view::check_words(&self.check)
        )
    }

    /// The failure as the step's agent and the judge read it.
    pub fn failure(&self, out_chars: usize) -> String {
        format!(
            "{} passed when step {} was done and fails now:\n{}",
            self.item(),
            self.number,
            checks::tail(&self.output, out_chars)
        )
    }
}

/// Runs the done steps' own checks again (each result is a timeline line under its own step) and answers the ones
/// that fail. With `current` (a step being verified), only checks that passed before, or that this step broke on an
/// earlier try, count: a check already failing before the step is not its fault. Without it, every rerunnable check of
/// every done step runs.
pub fn rerun(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    current: Option<&Step>,
    probes: &[Probe],
    env: &mut Env,
) -> Res<Vec<Broken>> {
    let steps = db::steps(db, plan_id)?;
    let mine = match current {
        Some(s) => broken_by(db, plan_id, s.id)?,
        None => HashSet::new(),
    };
    let mut out = Vec::new();
    for s in steps.iter().filter(|s| done(s)) {
        if current.is_some_and(|c| c.id == s.id) {
            continue;
        }
        for c in db::checks(db, plan_id, Some(s.id))? {
            if !rerunnable(&c, probes) {
                continue;
            }
            if current.is_some() && c.last_ok != Some(true) && !mine.contains(&c.id) {
                continue;
            }
            let o = checks::run_check(db, &c, Some(run_id), env)?;
            if o.ok == Some(false) {
                out.push(Broken {
                    step_id: s.id,
                    number: s.number.clone(),
                    title: s.title.clone(),
                    check: c,
                    output: o.output,
                });
            }
        }
    }
    Ok(out)
}

/// The judge's question for a done step whose check fails at the run's start.
pub fn start_question(number: &str) -> String {
    format!(
        "Step {number} is marked done, but one or more of its own checks fail now, before this run's first step (the \
         failures are in the evidence). Something changed since it was done: a later step, a chat, a hand edit, or a \
         server or setting the check needs is not up. Read the failure against the step's case and the files, then \
         answer: \"send_back\" when the step's work is really broken (it is opened again and worked in this run; say \
         what is broken and the file, line or output it rests on), \"decided\" when it is a false alarm for this step \
         (say exactly why; the step stays done), or \"ask_owner\" only when neither you nor a worker can settle it."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::v2::db::{NewStep, check_add, plan_open, step_add, step_set_status};
    use serde_json::json;

    fn step(db: &Db, plan: i64, n: &str) -> Step {
        step_add(
            db,
            plan,
            &NewStep {
                number: n.into(),
                title: format!("Step {n}"),
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn eyes_senders_and_whole_project_tests_are_not_run_again() {
        let mk = |kind: &str, spec: serde_json::Value| Check {
            id: 1,
            plan_id: 1,
            step_id: Some(1),
            kind: kind.into(),
            spec,
            last_ok: Some(true),
            last_output: String::new(),
            last_run_at: None,
        };
        let probes = vec![Probe {
            kind: "tests".into(),
            command: "npm test".into(),
        }];
        assert!(!rerunnable(
            &mk("eyes", json!({"text": "looks right"})),
            &probes
        ));
        assert!(!rerunnable(
            &mk("command", json!({"command": "node post.js", "once": true})),
            &probes
        ));
        assert!(!rerunnable(
            &mk("tests", json!({"command": "npm test"})),
            &probes
        ));
        assert!(rerunnable(
            &mk("tests", json!({"command": "npm test -- cart"})),
            &probes
        ));
        assert!(rerunnable(
            &mk("url", json!({"url": "http://x/app"})),
            &probes
        ));
        assert!(rerunnable(
            &mk("command", json!({"command": "php -l a.php"})),
            &probes
        ));
    }

    /// A dirova run: a later step broke a done step's work and every step still read done. The done step's check runs
    /// again after the later step and its failure is that step's; a check already failing before is not; the later
    /// step's next try runs the check it broke again, though it now reads failed.
    #[test]
    fn a_later_step_that_breaks_a_done_step_is_found() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("save.txt"), "enter saves").unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let one = step(&db, p.id, "1");
        let two = step(&db, p.id, "2");
        let three = step(&db, p.id, "3");
        let check = json!({"command": "grep -q 'enter saves' save.txt"});
        let c1 = check_add(&db, p.id, Some(one.id), "command", &check).unwrap();
        // Step 2 is done but its check never passed (failing before step 3): not step 3's fault.
        check_add(
            &db,
            p.id,
            Some(two.id),
            "command",
            &json!({"command": "false"}),
        )
        .unwrap();
        let mut env = Env::new(dir.path());
        checks::run_all(&db, p.id, Some(one.id), Some("r1"), &mut env).unwrap();
        step_set_status(&db, one.id, Status::Done).unwrap();
        step_set_status(&db, two.id, Status::Done).unwrap();

        // Step 3 leaves step 1's work alone: nothing broken.
        let three = db::steps(&db, p.id)
            .unwrap()
            .into_iter()
            .find(|s| s.id == three.id)
            .unwrap();
        assert!(
            rerun(&db, p.id, "r1", Some(&three), &[], &mut env)
                .unwrap()
                .is_empty()
        );

        // Step 3 breaks it.
        std::fs::write(dir.path().join("save.txt"), "changed").unwrap();
        let b = rerun(&db, p.id, "r1", Some(&three), &[], &mut env).unwrap();
        assert_eq!(b.len(), 1, "{b:?}");
        assert_eq!(b[0].number, "1");
        assert!(
            b[0].failure(200)
                .contains("passed when step 1 was done and fails now")
        );

        // Recorded as step 3's; its next try runs the check again although it now reads failed.
        db::timeline_add(
            &db,
            p.id,
            Some("r1"),
            Some(three.id),
            "runner",
            BROKEN_EVENT,
            "x",
            &json!({"check_id": c1.id}),
        )
        .unwrap();
        assert_eq!(
            rerun(&db, p.id, "r1", Some(&three), &[], &mut env)
                .unwrap()
                .len(),
            1
        );
        std::fs::write(dir.path().join("save.txt"), "enter saves").unwrap();
        assert!(
            rerun(&db, p.id, "r1", Some(&three), &[], &mut env)
                .unwrap()
                .is_empty()
        );

        // Without a step (run start, plan end) every done step's check runs: step 2's failing one shows.
        let all = rerun(&db, p.id, "r1", None, &[], &mut env).unwrap();
        assert_eq!(
            all.iter().map(|b| b.number.as_str()).collect::<Vec<_>>(),
            vec!["2"]
        );
    }
}

#[cfg(test)]
#[path = "earlier_tests.rs"]
mod run_tests;
