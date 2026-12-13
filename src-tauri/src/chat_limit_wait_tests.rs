use super::*;
use crate::chat_handover::Hub as HandoverHub;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Fake {
    writes: Arc<Mutex<Vec<(String, String, String)>>>,
    shown: Arc<Mutex<Vec<String>>>,
    runs: Arc<Mutex<Vec<String>>>,
}

impl HandoverHub for Fake {
    fn write(
        &self,
        db: &Db,
        id: Option<&str>,
        prompt: &str,
        _like: &Session,
        via: &str,
    ) -> Result<Session, String> {
        let id = id.unwrap().to_string();
        agent::append_event(
            db,
            &id,
            &json!({"type": "jagnar_user", "text": prompt}).to_string(),
        );
        self.writes
            .lock()
            .unwrap()
            .push((id.clone(), prompt.into(), via.into()));
        agent::get(db, &id)
    }
    fn stop(&self, _id: &str) {}
    fn link(&self, _db: &Db, _id: &str, _from: &str) -> Result<(), String> {
        Ok(())
    }
    fn tell(&self, _id: &str, _handover: Value) {}
    fn in_run(&self, id: &str) -> bool {
        self.runs.lock().unwrap().iter().any(|r| r == id)
    }
}

impl Hub for Fake {
    fn show(&self, _id: &str, line: &str) {
        self.shown.lock().unwrap().push(line.to_string());
    }
}

const NOW: i64 = 1_800_000_000_000;

fn limit_result() -> String {
    json!({"type": "result", "is_error": true, "result": "You've hit your session limit · resets 1:10pm (UTC)"})
        .to_string()
}

fn chat(lines: &[String]) -> (Db, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("jagnar.db")).unwrap();
    let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
    db.conn()
        .execute(
            "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
             VALUES ('s1', ?1, 'Work', 'claude-code', 'm', 'default', 'failed', 1, 1)",
            [&project.id],
        )
        .unwrap();
    for l in lines {
        agent::append_event(&db, "s1", l);
    }
    (db, dir)
}

fn user(t: &str) -> String {
    json!({"type": "jagnar_user", "text": t}).to_string()
}

#[test]
fn a_turn_ending_on_the_limit_is_read_with_its_reset() {
    let (notice, at) = ended_on_limit(&[user("hi"), limit_result()], NOW).unwrap();
    assert!(notice.contains("session limit"));
    assert!(at > NOW && at <= NOW + 24 * 3_600_000 + 120_000);
}

#[test]
fn other_ends_and_later_messages_are_no_wait() {
    let ok = json!({"type": "result", "is_error": false, "result": "all done"}).to_string();
    assert!(ended_on_limit(&[user("hi"), ok], NOW).is_none());
    // The work talking about a limit is no limit.
    let talk =
        json!({"type": "result", "is_error": false, "result": "You've hit your session limit"})
            .to_string();
    assert!(ended_on_limit(&[talk], NOW).is_none());
    // The owner wrote after it.
    assert!(ended_on_limit(&[limit_result(), user("go on myself")], NOW).is_none());
}

#[test]
fn the_wait_is_kept_shown_and_goes_on_once_at_the_reset() {
    let (db, _d) = chat(&[user("hi"), limit_result()]);
    let hub = Fake::default();
    turn_ended(&hub, &db, "s1", NOW);
    let at = waiting_until(&db, "s1").unwrap();
    assert!(hub.shown.lock().unwrap()[0].contains("jagnar_limit_wait"));
    // The same end seen again changes nothing.
    turn_ended(&hub, &db, "s1", NOW);
    assert_eq!(hub.shown.lock().unwrap().len(), 1);
    // Before the reset nothing is sent.
    assert_eq!(run_due(&hub, &db, at - 1), 0);
    assert!(hub.writes.lock().unwrap().is_empty());
    // At the reset: one "go on", resuming the same session; asked again, nothing more.
    assert_eq!(run_due(&hub, &db, at), 1);
    assert_eq!(run_due(&hub, &db, at + 60_000), 0);
    let w = hub.writes.lock().unwrap().clone();
    assert_eq!(w, vec![("s1".into(), GO_ON.into(), VIA.into())]);
    assert!(waiting_until(&db, "s1").is_none());
}

#[test]
fn a_wait_kept_before_a_restart_goes_on_when_overdue() {
    let (db, _d) = chat(&[user("hi"), limit_result()]);
    turn_ended(&Fake::default(), &db, "s1", NOW);
    let after_restart = Fake::default();
    assert_eq!(run_due(&after_restart, &db, NOW + 48 * 3_600_000), 1);
}

#[test]
fn the_owner_cancelling_ends_the_wait() {
    let (db, _d) = chat(&[user("hi"), limit_result()]);
    let hub = Fake::default();
    turn_ended(&hub, &db, "s1", NOW);
    assert!(cancel(&hub, &db, "s1", "owner"));
    assert!(!cancel(&hub, &db, "s1", "owner"));
    assert_eq!(run_due(&hub, &db, NOW + 48 * 3_600_000), 0);
    assert!(hub.writes.lock().unwrap().is_empty());
    assert!(
        hub.shown
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("jagnar_limit_wait_end")
    );
}

#[test]
fn a_session_working_again_is_not_written_to_and_plan_runs_are_left_alone() {
    let (db, _d) = chat(&[user("hi"), limit_result()]);
    let hub = Fake::default();
    turn_ended(&hub, &db, "s1", NOW);
    let at = waiting_until(&db, "s1").unwrap();
    crate::agent::set_status(&db, "s1", "running");
    assert_eq!(run_due(&hub, &db, at), 0);
    let (db2, _d2) = chat(&[user("hi"), limit_result()]);
    let run = Fake::default();
    run.runs.lock().unwrap().push("s1".into());
    turn_ended(&run, &db2, "s1", NOW);
    assert!(waiting_until(&db2, "s1").is_none());
}
