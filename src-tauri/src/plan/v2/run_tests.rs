//! The v2 run loop end to end: a scripted agent (the v1 fake world for turns and the clock) works in a temp folder
//! and reports through the real runner tools; the runner checks each step itself.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::v2::db::{NewStep, Status};
use crate::plan::v2::tools::RunTools;

const RUN: &str = "run-test-1";

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    env: FakeEnv,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    World { _dir: dir, root, db, plan, env: FakeEnv::new() }
}

/// A step whose check is "<number>.txt contains `want`".
fn add_step(w: &World, number: &str, needs: &[&str], want: &str) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: format!("Test step {number}"),
            goal: format!("write {number}.txt"),
            needs: needs.iter().map(|n| n.to_string()).collect(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(&w.db, w.plan, Some(s.id), "file", &json!({"path": format!("{number}.txt"), "contains": want}))
        .unwrap();
    s
}

/// The step the runner works on now.
fn working(db: &Db, plan: i64) -> Step {
    db::steps(db, plan).unwrap().into_iter().find(|s| s.status == Status::Working).expect("a step at work")
}

fn tools(db: &Db, root: &Path, step: &Step, call: &AgentCall) -> RunTools {
    RunTools::new(db.clone(), root, RUN, step.id, call.session_id).unwrap()
}

fn ready(t: &RunTools) {
    t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}))
        .unwrap();
}

/// The agent: what it does in each turn, given the step at work and the turn's number in its session.
fn agent(w: &World, f: impl Fn(&Step, &AgentCall, &Path, &RunTools) + Send + Sync + 'static) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        let step = working(&db, plan);
        let t = tools(&db, &root, &step, call);
        f(&step, call, &root, &t);
        AgentReply::default()
    });
}

fn run(w: &World) -> RunReport {
    let controls = Controls::default();
    let cfg = RunConfig::new(&w.root, &w.root.join("jagnar.db"), Path::new("/bin/jagnar"), RUN, "test-model");
    run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, RUN).unwrap().into_iter().filter(|e| e.event == name).collect()
}

fn number_of(w: &World, step_id: Option<i64>) -> String {
    db::step_get(&w.db, step_id.unwrap()).unwrap().number
}

#[test]
fn a_three_step_plan_is_done_in_order_with_its_needs() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &["3"], "done");
    let s3 = add_step(&w, "3", &[], "done");
    agent(&w, |step, _, root, t| {
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(t);
    });
    let report = run(&w);

    assert_eq!(report.status, "finished");
    assert_eq!(report.done, vec!["1", "3", "2"], "step 2 waits for step 3, which it needs");
    let done: Vec<String> = events(&w, "step_done").iter().map(|e| number_of(&w, e.step_id)).collect();
    assert_eq!(done, vec!["1", "3", "2"]);
    let skipped = events(&w, "step_skipped");
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].step_id, Some(s2.id));
    assert!(skipped[0].reason.contains("needs step 3"));
    for s in [&s1, &s2, &s3] {
        let now = db::step_get(&w.db, s.id).unwrap();
        assert_eq!(now.status, Status::Done);
        assert!(now.done_note.contains("passed"), "{}", now.done_note);
        let a = db::attempts(&w.db, s.id).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].outcome, "done");
    }
    // The clean start came first, once.
    assert_eq!(events(&w, "clean_start").len(), 1);
    // Each step's session got the runner tools (its id filled in by the agent's start) and was told to start with
    // step_get and finish with step_ready.
    let reqs = w.env.requests();
    assert_eq!(reqs.len(), 3);
    for (r, s) in reqs.iter().zip([&s1, &s3, &s2]) {
        assert_eq!(r.session_id, None);
        let (name, entry) = r.mcp_servers.iter().find(|(n, _)| n == tools::SERVER_NAME).expect("runner tools");
        assert_eq!(name, "jagnar-run");
        let args: Vec<String> = entry["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect();
        assert!(args.windows(2).any(|p| p[0] == "--step" && p[1] == s.id.to_string()));
        assert!(args.windows(2).any(|p| p[0] == "--session" && p[1] == crate::agent::SESSION_ARG));
        assert!(r.prompt.contains("step_get") && r.prompt.contains("step_ready"));
    }
    // The plan's view shows them done.
    let view = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
    assert!(view.contains("- [x] **2. Test step 2**"), "{view}");
    assert_eq!(db::run_status(&w.db, RUN).unwrap().as_deref(), Some("finished"));
}

#[test]
fn a_failing_check_goes_back_to_the_same_session_and_then_passes() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    agent(&w, |step, call, root, t| {
        let text = if call.turn == 1 { "wrong\n" } else { "right\n" };
        std::fs::write(root.join(format!("{}.txt", step.number)), text).unwrap();
        ready(t);
    });
    let report = run(&w);

    assert_eq!(report.done, vec!["1"]);
    let a = db::attempts(&w.db, s.id).unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!(a[0].outcome, "not_yet");
    assert_eq!(a[1].outcome, "done");
    assert!(!a[0].session_id.is_empty());
    assert_eq!(a[0].session_id, a[1].session_id);
    assert!(!a[0].fingerprint.is_empty());

    let reqs = w.env.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].session_id.as_deref(), Some(a[0].session_id.as_str()), "the follow-up is the same session");
    assert!(reqs[1].prompt.contains("1.txt does not contain \"right\""), "{}", reqs[1].prompt);
    assert!(reqs[1].prompt.contains("checks failed"), "{}", reqs[1].prompt);
    // The follow-up's server is told the real session id.
    let entry = &reqs[1].mcp_servers[0].1;
    assert!(entry["args"].as_array().unwrap().iter().any(|x| x.as_str() == Some(a[0].session_id.as_str())));
    let back = events(&w, "sent_back");
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].data["session_id"], json!(a[0].session_id));
    assert_eq!(events(&w, "check_failed").len(), 1);
}

#[test]
fn a_blocked_step_is_set_aside_and_the_next_independent_step_still_runs() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let s3 = add_step(&w, "3", &["1"], "done");
    agent(&w, |step, _, root, t| {
        if step.number == "1" {
            t.run_tool("step_blocked", &json!({"kind": "secret", "need": "the mail server password"})).unwrap();
            return;
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(t);
    });
    let report = run(&w);

    assert_eq!(report.status, "waiting");
    assert_eq!(report.done, vec!["2"]);
    assert_eq!(report.set_aside.len(), 1);
    assert_eq!(report.set_aside[0].0, "1");
    assert!(report.set_aside[0].1.contains("the mail server password"));
    assert_eq!(report.waiting, vec![("3".to_string(), "needs step 1, which is not done yet".to_string())]);
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::SetAside);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s3.id).unwrap().status, Status::Open);
    assert_eq!(db::attempts(&w.db, s1.id).unwrap()[0].outcome, "blocked");
    // The blocked step was not checked: no check ran for it.
    assert!(events(&w, "check_failed").is_empty());
    assert_eq!(events(&w, "step_set_aside").len(), 1);
    assert_eq!(w.env.requests().len(), 2, "step 3 never started");
}

#[test]
fn a_secret_in_the_diff_fails_the_step_at_stage_c() {
    let w = world();
    let s = add_step(&w, "1", &[], "done");
    agent(&w, |step, call, root, t| {
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        let settings = if call.turn == 1 { "region = north\naws_key = AKIAQWERTYUIOPASDFGH\n" } else { "region = north\n" };
        std::fs::write(root.join("settings.txt"), settings).unwrap();
        ready(t);
    });
    let report = run(&w);

    let found = events(&w, "secret_found");
    assert_eq!(found.len(), 1);
    assert!(found[0].reason.contains("settings.txt:2"), "{}", found[0].reason);
    assert!(!found[0].reason.contains("QWERTYUIOPASDFGH"), "the value is never shown");
    let not_yet = events(&w, "not_yet");
    assert_eq!(not_yet[0].data["stage"], "secrets");
    // Stage c failed, so the whole-project compare (stage d) did not run for that attempt.
    let first_secret = found[0].id;
    assert!(events(&w, "whole_project_passed").iter().all(|e| e.id > first_secret));
    let reqs = w.env.requests();
    assert!(reqs[1].prompt.contains("settings.txt:2 (AWS access key)"), "{}", reqs[1].prompt);
    assert!(!reqs[1].prompt.contains("QWERTYUIOPASDFGH"));
    // Taken out in the same session: done.
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
}

#[test]
fn a_fix_round_that_changes_nothing_and_fails_the_same_way_sets_the_step_aside() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "right");
    let s2 = add_step(&w, "2", &[], "done");
    agent(&w, |step, call, root, t| {
        if step.number == "1" {
            if call.turn == 1 {
                std::fs::write(root.join("1.txt"), "wrong\n").unwrap();
            }
        } else {
            std::fs::write(root.join("2.txt"), "done\n").unwrap();
        }
        ready(t);
    });
    let report = run(&w);

    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::SetAside);
    assert_eq!(db::attempts(&w.db, s1.id).unwrap().len(), 2);
    assert!(report.set_aside[0].1.contains("changed nothing"));
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
}

#[test]
fn the_setting_is_off_by_default() {
    assert!(!on(&Map::new()));
    let mut m = Map::new();
    m.insert(SETTING.into(), json!(true));
    assert!(on(&m));
}
