//! Resume after a pause, a stop or a judge that keeps failing (owner 2026-12-10): every Pause and first Stop asks the
//! step's session for its handover note, Resume goes on in the step's own session while its conversation is there
//! (else a new session from the runner's record), and a judge error that never clears pauses the run with an Inbox
//! notice.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::NewStep;
use crate::plan::v2::tools::RunTools;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

const RUN: &str = "run-resume-1";
const ASKED: &str = "QUESTION (step_verdict)";
const PAUSE_ASK: &str = "the owner pauses the run now";
const STOP_ASK: &str = "the owner stops the run now";
const OWN: &str = "it now goes on in this same session";
const LOST: &str = "that session cannot go on";

struct W {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    step: i64,
    env: FakeEnv,
    /// The step's turns: their session and prompt, in order.
    turns: Arc<Mutex<Vec<(String, String)>>>,
}

fn w() -> W {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    let s = db::step_add(
        &db,
        plan,
        &NewStep {
            number: "1".into(),
            title: "Test step 1".into(),
            goal: "write 1.txt".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &db,
        plan,
        Some(s.id),
        "file",
        &json!({"path": "1.txt", "contains": "one"}),
    )
    .unwrap();
    W {
        _dir: dir,
        root,
        db,
        plan,
        step: s.id,
        env: FakeEnv::new(),
        turns: Arc::new(Mutex::new(Vec::new())),
    }
}

/// Read-only turns go to `judge`. The step's agent writes 1.txt and calls step_ready; asked for its note at a pause or
/// a stop, it writes a handover when `writes_note`, and only answers otherwise.
fn script(
    w: &W,
    writes_note: bool,
    judge: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) {
    let (db, root, step, turns) = (w.db.clone(), w.root.clone(), w.step, w.turns.clone());
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.01),
                result: judge(call.prompt),
                ..Default::default()
            };
        }
        turns
            .lock()
            .unwrap()
            .push((call.session_id.to_string(), call.prompt.to_string()));
        let t = RunTools::new(db.clone(), &root, RUN, step, call.session_id).unwrap();
        if call.prompt.contains(PAUSE_ASK) || call.prompt.contains(STOP_ASK) {
            if writes_note {
                t.run_tool(
                    "handover_write",
                    &json!({"goal_check": "1.txt says one", "done_so_far": "1.txt written",
                            "next_action": "have the step checked again"}),
                )
                .unwrap();
            }
            return AgentReply {
                result: Some("Paused.".into()),
                cost: Some(0.02),
                ..Default::default()
            };
        }
        std::fs::write(root.join("1.txt"), "one\n").unwrap();
        t.run_tool(
            "step_ready",
            &json!({"summary": "1.txt written", "claims": [{"claim": "1.txt says one", "proof": "check"}]}),
        )
        .unwrap();
        AgentReply {
            result: Some("Done.".into()),
            lines: vec![
                json!({"type": "assistant", "message": {"content": [
                    {"type": "text", "text": "Wrote 1.txt with the word one."}]}})
                .to_string(),
            ],
            ..Default::default()
        }
    });
}

/// The judge: `first` answers its first step-verdict question (None: it cannot be read), later ones say done.
fn judge_then_done(
    asked: Arc<AtomicU32>,
    first: impl Fn() -> Option<String> + Send + Sync + 'static,
) -> impl Fn(&str) -> Option<String> + Send + Sync + 'static {
    move |p: &str| {
        if !p.contains(ASKED) {
            return p.contains("QUESTION (").then(|| {
                json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string()
            });
        }
        if asked.fetch_add(1, Ordering::SeqCst) == 0 {
            return first();
        }
        Some(json!({"verdict": "decided", "answer": "done", "why": "test"}).to_string())
    }
}

fn run_with(w: &W, id: &str, controls: &Controls) -> RunReport {
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join(".data/jagnar.db"),
        Path::new("/bin/jagnar"),
        id,
        "test-model",
    );
    cfg.judge_model = "judge-big".into();
    run_plan(&w.db, w.plan, cfg, &w.env, controls, &mut |_| {}).unwrap()
}

fn events(w: &W, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn outcomes(w: &W) -> Vec<String> {
    db::attempts(&w.db, w.step)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect()
}

/// The first run: the owner presses `press` (Pause or Stop) while the step's verdict waits for a silent judge, so the
/// step's session is idle when it comes.
fn cut_while_checked(w: &W, writes_note: bool, press: fn(&Controls)) -> (RunReport, String) {
    *w.env.judge_silent.lock().unwrap() = true;
    let controls = Arc::new(Controls::default());
    let cc = controls.clone();
    script(
        w,
        writes_note,
        judge_then_done(Arc::new(AtomicU32::new(0)), move || {
            press(&cc);
            None
        }),
    );
    let r = run_with(w, RUN, &controls);
    let first = w.turns.lock().unwrap()[0].0.clone();
    (r, first)
}

#[test]
fn a_pause_while_the_step_is_checked_asks_its_session_for_a_note_and_resume_goes_on_in_it() {
    let w = w();
    let (r, session) = cut_while_checked(&w, true, |c| c.pause());
    assert_eq!(r.status, "paused", "{r:?}");
    assert_eq!(outcomes(&w), vec!["paused"]);
    let turns = w.turns.lock().unwrap().clone();
    assert_eq!(turns.len(), 2, "the work, then the note: {turns:?}");
    assert_eq!(
        turns[1].0, session,
        "the note is asked of the step's own session"
    );
    assert!(turns[1].1.contains(PAUSE_ASK) && turns[1].1.contains("handover_write"));
    let noted = events(&w, NOTE_EVENT);
    assert_eq!(noted.len(), 1, "{noted:?}");
    assert_eq!(noted[0].data["written"], json!(true));
    assert_eq!(noted[0].data["how"], json!("paused"));
    assert_eq!(db::handovers(&w.db, w.step).unwrap().len(), 1);
    let tries = db::attempts(&w.db, w.step).unwrap();
    assert!(
        tries[0].cost >= 0.02,
        "the note's cost counts with the try: {}",
        tries[0].cost
    );

    // Resume: the step's own session goes on (its conversation is still there), not a new one from the handover.
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        true,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    assert_eq!(outcomes(&w), vec!["paused", "done"]);
    let turns = w.turns.lock().unwrap().clone();
    assert_eq!(turns.len(), 3, "{turns:?}");
    assert_eq!(turns[2].0, session, "the same session goes on");
    assert!(turns[2].1.contains(OWN), "{}", turns[2].1);
    assert_eq!(events(&w, OWN_SESSION_EVENT).len(), 1);
    assert!(events(&w, "handover_taken").is_empty());
}

#[test]
fn a_resume_more_than_an_hour_after_the_cut_starts_a_new_session_from_the_handover() {
    let w = w();
    let (r, session) = cut_while_checked(&w, true, |c| c.pause());
    assert_eq!(r.status, "paused", "{r:?}");
    assert_eq!(db::handovers(&w.db, w.step).unwrap().len(), 1);

    // Two hours pass (a usage-limit wait): the session's prompt cache is gone, so it is not picked up again.
    w.db.conn()
        .execute(
            "UPDATE v2_attempts SET started_at = started_at - 7200, ended_at = ended_at - 7200 WHERE step_id = ?1",
            [w.step],
        )
        .unwrap();
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        false,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    let (sid, _) = w.turns.lock().unwrap().last().unwrap().clone();
    assert_ne!(sid, session, "a new session");
    assert!(events(&w, OWN_SESSION_EVENT).is_empty());
}

/// Owner 2026-12-17 (C1): a cut step whose session is already past the handover limit is not resumed (it would load
/// its whole conversation only to hand over at once); a new session goes on from its handover.
#[test]
fn a_resume_whose_session_is_past_the_handover_limit_starts_a_new_session_from_the_handover() {
    let w = w();
    let (r, session) = cut_while_checked(&w, true, |c| c.pause());
    assert_eq!(r.status, "paused", "{r:?}");
    assert_eq!(db::handovers(&w.db, w.step).unwrap().len(), 1);

    // The session's last call read 180k tokens, past the default limit (80k).
    w.env.add_session_line(
        &session,
        &json!({"type": "assistant", "message": {"usage": {"input_tokens": 10, "cache_read_input_tokens": 180_000}}})
            .to_string(),
    );
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        false,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    let (sid, prompt) = w.turns.lock().unwrap().last().unwrap().clone();
    assert_ne!(sid, session, "a new session");
    assert!(!prompt.contains(OWN), "{prompt}");
    assert!(events(&w, OWN_SESSION_EVENT).is_empty());
    let full = events(&w, FULL_SESSION_EVENT);
    assert_eq!(full.len(), 1, "{full:?}");
    assert!(
        full[0].reason.contains("about 180k tokens"),
        "{}",
        full[0].reason
    );
    assert_eq!(events(&w, "handover_taken").len(), 1, "from its handover");
}

/// dirova 2026-12-17 (0.1.106): a session near the limit (80% or more) is not resumed either; it would hand over soon.
#[test]
fn a_resume_whose_session_is_near_the_handover_limit_starts_a_new_session() {
    let w = w();
    let (r, session) = cut_while_checked(&w, true, |c| c.pause());
    assert_eq!(r.status, "paused", "{r:?}");
    // 70k of the default 80k limit: near it.
    w.env.add_session_line(
        &session,
        &json!({"type": "assistant", "message": {"usage": {"input_tokens": 10, "cache_read_input_tokens": 70_000}}})
            .to_string(),
    );
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        false,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    let (sid, _) = w.turns.lock().unwrap().last().unwrap().clone();
    assert_ne!(sid, session, "a new session");
    assert!(events(&w, OWN_SESSION_EVENT).is_empty());
    let full = events(&w, FULL_SESSION_EVENT);
    assert_eq!(full.len(), 1, "{full:?}");
    assert!(
        full[0].reason.contains("near or past"),
        "{}",
        full[0].reason
    );
}

#[test]
fn a_resume_whose_session_is_gone_and_left_no_note_starts_from_the_runners_record() {
    let w = w();
    let (r, session) = cut_while_checked(&w, false, |c| c.pause());
    assert_eq!(r.status, "paused", "{r:?}");
    let noted = events(&w, NOTE_EVENT);
    assert_eq!(
        noted[0].data["written"],
        json!(false),
        "asked, none written"
    );
    assert!(db::handovers(&w.db, w.step).unwrap().is_empty());

    // The agent lost the conversation (its transcript was cleaned up): a new session goes on from all that is known.
    w.env.gone_sessions.lock().unwrap().push(session.clone());
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        false,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    let turns = w.turns.lock().unwrap().clone();
    let (sid, prompt) = turns.last().unwrap().clone();
    assert_ne!(sid, session, "a new session");
    assert!(prompt.contains(LOST), "{prompt}");
    assert!(
        prompt.contains("1.txt"),
        "the diff since the step started: {prompt}"
    );
    assert!(
        prompt.contains("Wrote 1.txt with the word one."),
        "the earlier session's last words: {prompt}"
    );
    assert!(
        prompt.contains("Step 1: Test step 1"),
        "the packet: {prompt}"
    );
    assert_eq!(events(&w, LOST_SESSION_EVENT).len(), 1);
    assert!(events(&w, OWN_SESSION_EVENT).is_empty());
}

#[test]
fn a_first_stop_asks_for_the_note_and_a_second_stop_does_not() {
    let w = w();
    let (r, session) = cut_while_checked(&w, true, |c| c.stop());
    assert_eq!(r.status, "stopped", "{r:?}");
    let turns = w.turns.lock().unwrap().clone();
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(turns[1].0, session);
    assert!(turns[1].1.contains(STOP_ASK), "{}", turns[1].1);
    let noted = events(&w, NOTE_EVENT);
    assert_eq!(
        (
            noted.len(),
            &noted[0].data["how"],
            &noted[0].data["written"]
        ),
        (1, &json!("stopped"), &json!(true))
    );

    // Stop pressed twice: the owner wants it at once, so nothing more is asked.
    let w2 = super::resume_tests::w();
    let (r, _) = cut_while_checked(&w2, true, |c| {
        c.stop();
        c.stop();
    });
    assert_eq!(r.status, "stopped", "{r:?}");
    assert_eq!(w2.turns.lock().unwrap().len(), 1, "no note turn");
    assert!(events(&w2, NOTE_EVENT).is_empty());
}

#[test]
fn a_judge_error_that_never_clears_pauses_the_run_with_an_inbox_notice() {
    let w = w();
    *w.env.judge_silent.lock().unwrap() = true;
    let asked = Arc::new(AtomicU32::new(0));
    let a = asked.clone();
    // The judge never gives an answer that can be read (no usage limit, no outage: the provider answers).
    script(&w, true, move |p| {
        if p.contains(ASKED) {
            a.fetch_add(1, Ordering::SeqCst);
            return Some("I am not sure what to say.".into());
        }
        p.contains("QUESTION (")
            .then(|| json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string())
    });
    let r = run_with(&w, RUN, &Controls::default());
    assert_eq!(r.status, "paused", "{r:?}");
    assert_eq!(outcomes(&w), vec!["paused"], "no failed try");
    assert!(
        asked.load(Ordering::SeqCst) >= JUDGE_ERRORS,
        "asked again first"
    );
    let gave_up = events(&w, JUDGE_GAVE_UP_EVENT);
    assert_eq!(gave_up.len(), 1, "{gave_up:?}");
    assert_eq!(gave_up[0].data["tries"], json!(JUDGE_ERRORS));
    let inbox = w.env.inbox();
    assert_eq!(inbox.len(), 1, "{inbox:?}");
    assert_eq!(
        inbox[0].kind_of, "problem",
        "shown at the default notification setting"
    );
    assert!(
        inbox[0].title.contains("its judge keeps failing"),
        "{}",
        inbox[0].title
    );
    assert!(inbox[0].text.contains("Resume"), "{}", inbox[0].text);
    // The paused step's session was asked for its note like any pause.
    assert_eq!(events(&w, NOTE_EVENT).len(), 1);

    // Fixed and resumed: the judge answers and the plan is finished.
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        true,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    assert_eq!(outcomes(&w), vec!["paused", "done"]);
}

#[test]
fn an_outage_on_the_judge_is_waited_out_and_never_counted_as_an_error() {
    let w = w();
    *w.env.judge_silent.lock().unwrap() = true;
    let asked = Arc::new(AtomicU32::new(0));
    let a = asked.clone();
    // Overloaded more times than the error count allows, then back: an outage clears by itself.
    script(&w, true, move |p| {
        if p.contains(ASKED) {
            return Some(if a.fetch_add(1, Ordering::SeqCst) < 2 * JUDGE_ERRORS {
                "API Error: 529 Overloaded".into()
            } else {
                json!({"verdict": "decided", "answer": "done", "why": "test"}).to_string()
            });
        }
        p.contains("QUESTION (")
            .then(|| json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string())
    });
    let r = run_with(&w, RUN, &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    assert!(events(&w, JUDGE_GAVE_UP_EVENT).is_empty());
    assert!(w.env.inbox().is_empty(), "{:?}", w.env.inbox());
}

/// Found live (step 62, Zorin): the owner paused while the step's checks ran and they failed. The try ended as
/// `not_yet` (its checks did fail), then the run paused; Resume took a new session from the handover although the
/// step's own session still had its conversation.
#[test]
fn a_pause_while_failing_checks_run_resumes_in_the_steps_own_session_with_what_failed() {
    let w = w();
    let controls = Arc::new(Controls::default());
    let (db, root, step, turns, cc) = (
        w.db.clone(),
        w.root.clone(),
        w.step,
        w.turns.clone(),
        controls.clone(),
    );
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            let answer = if call.prompt.contains(ASKED) { "done" } else { "go on" };
            return AgentReply {
                cost: Some(0.01),
                result: Some(json!({"verdict": "decided", "answer": answer, "why": "test"}).to_string()),
                ..Default::default()
            };
        }
        turns
            .lock()
            .unwrap()
            .push((call.session_id.to_string(), call.prompt.to_string()));
        let t = RunTools::new(db.clone(), &root, RUN, step, call.session_id).unwrap();
        if call.prompt.contains(PAUSE_ASK) {
            t.run_tool(
                "handover_write",
                &json!({"goal_check": "1.txt says one", "done_so_far": "1.txt written", "next_action": "fix 1.txt"}),
            )
            .unwrap();
            return AgentReply {
                result: Some("Paused.".into()),
                cost: Some(0.02),
                ..Default::default()
            };
        }
        // The first turn writes the wrong word; the owner presses Pause as its checks start.
        let first = turns.lock().unwrap().len() == 1;
        std::fs::write(root.join("1.txt"), if first { "zero\n" } else { "one\n" }).unwrap();
        t.run_tool(
            "step_ready",
            &json!({"summary": "1.txt written", "claims": [{"claim": "1.txt says one", "proof": "check"}]}),
        )
        .unwrap();
        if first {
            cc.pause();
        }
        AgentReply {
            result: Some("Done.".into()),
            ..Default::default()
        }
    });
    let r = run_with(&w, RUN, &controls);
    assert_eq!(r.status, "paused", "{r:?}");
    assert_eq!(outcomes(&w), vec!["not_yet"], "its checks did fail");
    let session = w.turns.lock().unwrap()[0].0.clone();

    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    let turns = w.turns.lock().unwrap().clone();
    let last = turns.last().unwrap();
    assert_eq!(last.0, session, "the same session goes on: {turns:?}");
    assert!(last.1.contains(OWN), "{}", last.1);
    assert!(
        last.1.contains("1.txt"),
        "it is told what failed: {}",
        last.1
    );
    assert_eq!(events(&w, OWN_SESSION_EVENT).len(), 1);
    assert!(events(&w, "handover_taken").is_empty());
}

#[test]
fn f48_a_resumed_step_is_checked_on_all_it_changed_since_its_first_start() {
    let w = w();
    let (r, _) = cut_while_checked(&w, true, |c| c.stop());
    assert_eq!(r.status, "stopped", "{r:?}");
    // Code the step wrote before the stop (Zorin b3 r71: its main.rs) is on disk when the next run takes its return
    // point; the resumed step's diff and red proof still count it as the step's own.
    std::fs::write(w.root.join("app.js"), "export const top = 10;\n").unwrap();
    *w.env.judge_silent.lock().unwrap() = false;
    script(
        &w,
        true,
        judge_then_done(Arc::new(AtomicU32::new(1)), || None),
    );
    let r = run_with(&w, "run-resume-2", &Controls::default());
    assert_eq!(r.status, "finished", "{r:?}");
    let proofs: Vec<_> = db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event.starts_with("red_proof"))
        .collect();
    let last = proofs.last().expect("a red proof in the resumed run");
    assert_eq!(
        last.data["status"],
        json!("no_tests"),
        "app.js counts as the step's code, not \"no code changed\": {last:?}"
    );
}
