//! The owner's own word on one step of a v2 plan, from the Plan view: "Try again" for a step set aside, "Skip this
//! step" for one he leaves. The plan's rows are the truth, so this changes the row and says so in the timeline; the
//! file is written again from the rows. A step that waits for his answer in the Inbox is answered there, and a step at
//! work is not touched (b8 2026-12-10, F27: a step the import took as set aside could not be tried again, and the
//! status dot only edited the file, which the run does not read).

use super::db::{self, Res, Status};
use crate::store::Db;
use serde_json::json;
use std::path::Path;

/// What the owner asked for a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// A step set aside (or skipped before) is open again; the next run works on it.
    Again,
    /// The step is left: the run does not work on it, and the steps that need it wait.
    Skip,
    /// The owner did the step: it is done.
    Done,
}

impl Act {
    pub fn parse(s: &str) -> Option<Act> {
        match s {
            "again" => Some(Act::Again),
            "skip" => Some(Act::Skip),
            "done" => Some(Act::Done),
            _ => None,
        }
    }
}

/// The event the timeline gets.
pub const EVENT: &str = "owner_step";

/// Applies the owner's act to step `number` and writes the plan file at `path` again. Ok: the line for the window;
/// Err: why nothing was changed, in plain words.
pub fn apply(db: &Db, plan_id: i64, number: &str, act: Act, path: &Path) -> Result<String, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let steps = db::steps(db, plan_id).map_err(e)?;
    let step = steps
        .iter()
        .find(|s| s.number == number)
        .ok_or_else(|| format!("Step {number} is not in this plan."))?;
    if step.status == Status::Working {
        return Err(format!(
            "Step {number} is at work now: tell its chat instead."
        ));
    }
    if db::blockers_open(db, plan_id)
        .map_err(e)?
        .iter()
        .any(|b| b.step_id == Some(step.id))
    {
        return Err(format!(
            "Step {number} waits for your answer in the Inbox: answer it there."
        ));
    }
    let (to, said) = match (act, step.status) {
        (Act::Again, Status::SetAside | Status::Dropped | Status::Waiting | Status::Skipped) => (
            Status::Open,
            format!("You let step {number} try again: the next run works on it."),
        ),
        (Act::Again, Status::Open) => return Ok(format!("Step {number} is open already.")),
        (Act::Skip, Status::Open | Status::SetAside | Status::Waiting) => (
            Status::Dropped,
            format!(
                "You skipped step {number}: the run leaves it, and the steps that need it wait."
            ),
        ),
        (Act::Skip, Status::Dropped | Status::Skipped) => {
            return Ok(format!("Step {number} is skipped already."));
        }
        (
            Act::Done,
            Status::Open | Status::SetAside | Status::Waiting | Status::Skipped | Status::Dropped,
        ) => (
            Status::Done,
            format!("You did step {number} yourself: it is done."),
        ),
        (_, Status::Done) => return Err(format!("Step {number} is done.")),
        (_, Status::Working) => unreachable!(),
    };
    change(db, plan_id, step.id, to, &said, act).map_err(e)?;
    super::view::write(db, plan_id, path, None).map_err(e)?;
    Ok(said)
}

/// The Inbox key of the alert that a step waits for the owner (run.rs `wait_for_owner` adds it).
pub fn alert_key(plan_id: i64, step_id: i64) -> String {
    format!("owner-step:{plan_id}:{step_id}")
}

/// The answer form of a step's "waits for you" alert: the owner did it, or lets the run do it (as the Plan view's
/// buttons), from the desktop or the phone.
pub fn alert_form() -> serde_json::Value {
    json!({"choices": [{"id": "done", "label": "I did it"}, {"id": "again", "label": "Let the run do it"}]})
}

/// What an answer to a step's alert asks: the plan, the step and the act. None: not such an alert, or no choice
/// the form offers.
pub fn alert_answer(key: &str, answer: &serde_json::Value) -> Option<(i64, i64, Act)> {
    let rest = key.strip_prefix("owner-step:")?;
    let (plan, step) = rest.split_once(':')?;
    let act = match answer["choice"].as_str()? {
        "done" => Act::Done,
        "again" => Act::Again,
        _ => return None,
    };
    Some((plan.parse().ok()?, step.parse().ok()?, act))
}

/// Takes away the alerts of steps that no longer wait for the owner (done in the Plan view, ticked in the file, let
/// the run do it, skipped). `resolve` removes one Inbox item by key and says whether there was one. Answers how many
/// went.
pub fn clear_alerts(
    db: &Db,
    plan_id: i64,
    resolve: &dyn Fn(&str) -> Result<bool, String>,
) -> Result<usize, String> {
    let mut gone = 0;
    for s in db::steps(db, plan_id).map_err(|e| e.to_string())? {
        if s.status != Status::Waiting && resolve(&alert_key(plan_id, s.id))? {
            gone += 1;
        }
    }
    Ok(gone)
}

/// The timeline line when a step is set up as the owner chose in the start form.
pub const CHOICE_EVENT: &str = "owner_step_choice";

/// Puts the plan's steps as the owner's start-form choices say (code, never a model): a step the owner chose to do
/// (`skip`) is never started, so it is set to skipped (a step already done or at work is left). Answers the numbers
/// of the steps changed.
pub fn apply_choices(db: &Db, plan_id: i64) -> Res<Vec<String>> {
    let mut changed = Vec::new();
    for o in db::owner_steps(db, plan_id)? {
        if o.mode != db::OwnerMode::Skip {
            continue;
        }
        let step = db::step_get(db, o.step_id)?;
        if !matches!(step.status, Status::Open | Status::SetAside) {
            continue;
        }
        db::step_set_status(db, step.id, Status::Skipped)?;
        db::timeline_add(
            db,
            plan_id,
            None,
            Some(step.id),
            "runner",
            CHOICE_EVENT,
            &format!(
                "step {}: you chose to do this one yourself; the run never starts it, and the steps that need it are skipped",
                step.number
            ),
            &json!({"mode": o.mode.as_str()}),
        )?;
        changed.push(step.number);
    }
    Ok(changed)
}

/// The owner's own tick in the plan file: a step that waits for the owner (or the owner chose to do) that the file shows as
/// `[x]` is done: he did it. The only outside edit that is read; every other one is written over. Answers the numbers.
pub fn read_ticks(db: &Db, plan_id: i64, file_text: &str) -> Res<Vec<String>> {
    let ticked: Vec<String> = crate::plan::tasklist::parse_plan(file_text)
        .steps
        .into_iter()
        .filter(|s| s.status == crate::plan::tasklist::StepStatus::Done)
        .filter_map(|s| s.number)
        .collect();
    let mut done = Vec::new();
    for s in db::steps(db, plan_id)? {
        if !matches!(s.status, Status::Waiting | Status::Skipped) || !ticked.contains(&s.number) {
            continue;
        }
        let said = format!("You ticked step {} in the plan file: it is done.", s.number);
        change(db, plan_id, s.id, Status::Done, &said, Act::Done)?;
        done.push(s.number);
    }
    Ok(done)
}

fn change(db: &Db, plan_id: i64, step_id: i64, to: Status, said: &str, act: Act) -> Res<()> {
    db::step_set_status(db, step_id, to)?;
    // The owner took the step back to the run, or did it: the start-form choice no longer holds it.
    if matches!(act, Act::Again) && db::owner_step(db, step_id)?.is_some() {
        db::owner_step_set(db, step_id, db::OwnerMode::DoIt)?;
    }
    db::timeline_add(
        db,
        plan_id,
        None,
        Some(step_id),
        "owner",
        EVENT,
        said,
        &json!({"act": match act { Act::Again => "again", Act::Skip => "skip", Act::Done => "done" }, "status": to.as_str()}),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::v2::import::import_v1;

    const PLAN: &str = "# Auth\n\n## A. Accounts\n\n- [!] **1. Port the plugin**\n- [ ] **2. Settings page**\n  - Needs: 1\n- [x] **3. Old work**\n";

    fn world() -> (tempfile::TempDir, Db, i64, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PLAN.md");
        std::fs::write(&path, PLAN).unwrap();
        let db = Db::open_in_memory().unwrap();
        let plan = import_v1(&db, "p1", "PLAN.md", PLAN, None).unwrap().id;
        super::super::view::write(&db, plan, &path, None).unwrap();
        (dir, db, plan, path)
    }

    fn status(db: &Db, plan: i64, n: &str) -> Status {
        db::steps(db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.number == n)
            .unwrap()
            .status
    }

    #[test]
    fn f27_a_step_the_import_set_aside_can_be_tried_again_and_the_file_follows_the_row() {
        let (_d, db, plan, path) = world();
        assert_eq!(status(&db, plan, "1"), Status::SetAside);
        // The run screen tells the Plan view which steps get Try again and Skip, from the rows.
        let screen = |db: &Db| super::super::screen::screen(db, plan).unwrap().set_aside;
        assert_eq!(screen(&db), vec!["1".to_string()]);
        let said = apply(&db, plan, "1", Act::Again, &path).unwrap();
        assert!(said.contains("try again"), "{said}");
        assert_eq!(status(&db, plan, "1"), Status::Open);
        assert!(screen(&db).is_empty());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("- [ ] **1. Port the plugin**"), "{text}");
        let t = db::timeline(&db, plan, 0).unwrap();
        assert!(
            t.iter().any(|l| l.event == EVENT && l.actor == "owner"),
            "{t:?}"
        );
        // No outside edit is noted: the owner's act went through the rows.
        assert!(!t.iter().any(|l| l.event == "outside_edit"), "{t:?}");
    }

    #[test]
    fn a_skipped_step_is_dropped_and_can_be_tried_again() {
        let (_d, db, plan, path) = world();
        apply(&db, plan, "2", Act::Skip, &path).unwrap();
        assert_eq!(status(&db, plan, "2"), Status::Dropped);
        apply(&db, plan, "2", Act::Again, &path).unwrap();
        assert_eq!(status(&db, plan, "2"), Status::Open);
    }

    #[test]
    fn a_done_step_a_missing_one_and_one_at_work_are_not_touched() {
        let (_d, db, plan, path) = world();
        assert!(
            apply(&db, plan, "3", Act::Again, &path)
                .unwrap_err()
                .contains("done")
        );
        assert!(
            apply(&db, plan, "9", Act::Skip, &path)
                .unwrap_err()
                .contains("not in this plan")
        );
        let id = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.number == "2")
            .unwrap()
            .id;
        db::step_set_status(&db, id, Status::Working).unwrap();
        assert!(
            apply(&db, plan, "2", Act::Skip, &path)
                .unwrap_err()
                .contains("at work")
        );
        assert_eq!(status(&db, plan, "2"), Status::Working);
    }

    #[test]
    fn the_owner_marks_a_waiting_step_done_and_the_file_follows_the_row() {
        let (_d, db, plan, path) = world();
        let id = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.number == "2")
            .unwrap()
            .id;
        db::owner_step_set(&db, id, db::OwnerMode::LeaveOpen).unwrap();
        db::owner_step_ready(&db, id, "LIVE-TEST.md written").unwrap();
        db::step_set_status(&db, id, Status::Waiting).unwrap();
        super::super::view::write(&db, plan, &path, None).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("  - Waiting: owner (LIVE-TEST.md written)"),
            "{text}"
        );
        let screen = super::super::screen::screen(&db, plan).unwrap();
        assert_eq!(screen.for_owner, vec!["2".to_string()]);
        let said = apply(&db, plan, "2", Act::Done, &path).unwrap();
        assert!(said.contains("did step 2 yourself"), "{said}");
        assert_eq!(status(&db, plan, "2"), Status::Done);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("- [x] **2. Settings page**") && !text.contains("Waiting: owner"),
            "{text}"
        );
    }
}
