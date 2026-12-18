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
    world_in(dir, root)
}

/// A world that works in `root` (a copy, say); `dir` keeps the temp folders alive.
fn world_in(dir: tempfile::TempDir, root: PathBuf) -> World {
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    World {
        _dir: dir,
        root,
        db,
        plan,
        env: FakeEnv::new(),
    }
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
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": format!("{number}.txt"), "contains": want}),
    )
    .unwrap();
    s
}

/// The step the runner works on now.
fn working(db: &Db, plan: i64) -> Step {
    db::steps(db, plan)
        .unwrap()
        .into_iter()
        .find(|s| s.status == Status::Working)
        .expect("a step at work")
}

fn tools(db: &Db, root: &Path, step: &Step, call: &AgentCall) -> RunTools {
    RunTools::new(db.clone(), root, RUN, step.id, call.session_id).unwrap()
}

fn ready(t: &RunTools) {
    t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}))
        .unwrap();
}

/// The agent: what it does in each turn, given the step at work and the turn's number in its session. The claims
/// audit's small model (a read-only "plan" session) gives no answer here, so the agent's own claims are the list.
fn agent(w: &World, f: impl Fn(&Step, &AgentCall, &Path, &RunTools) + Send + Sync + 'static) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = working(&db, plan);
        let t = tools(&db, &root, &step, call);
        f(&step, call, &root, &t);
        AgentReply::default()
    });
}

fn run(w: &World) -> RunReport {
    let controls = Controls::default();
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "test-model",
    );
    run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap()
}

/// The step sessions' requests (the claims audit's read-only questions left out).
fn step_requests(w: &World) -> Vec<crate::plan::env::TurnRequest> {
    w.env
        .requests()
        .into_iter()
        .filter(|r| r.mode != "plan")
        .collect()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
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
    assert_eq!(
        report.done,
        vec!["1", "3", "2"],
        "step 2 waits for step 3, which it needs"
    );
    let done: Vec<String> = events(&w, "step_done")
        .iter()
        .map(|e| number_of(&w, e.step_id))
        .collect();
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
    let reqs = step_requests(&w);
    assert_eq!(reqs.len(), 3);
    for (r, s) in reqs.iter().zip([&s1, &s3, &s2]) {
        assert_eq!(r.session_id, None);
        let (name, entry) = r
            .mcp_servers
            .iter()
            .find(|(n, _)| n == tools::SERVER_NAME)
            .expect("runner tools");
        assert_eq!(name, "jagnar-run");
        let args: Vec<String> = entry["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_string())
            .collect();
        assert!(
            args.windows(2)
                .any(|p| p[0] == "--step" && p[1] == s.id.to_string())
        );
        assert!(
            args.windows(2)
                .any(|p| p[0] == "--session" && p[1] == crate::agent::SESSION_ARG)
        );
        assert!(r.prompt.contains("step_get") && r.prompt.contains("step_ready"));
    }
    // The plan's view shows them done.
    let view = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
    assert!(view.contains("- [x] **2. Test step 2**"), "{view}");
    assert_eq!(
        db::run_status(&w.db, RUN).unwrap().as_deref(),
        Some("finished")
    );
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

    let reqs = step_requests(&w);
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[1].session_id.as_deref(),
        Some(a[0].session_id.as_str()),
        "the follow-up is the same session"
    );
    assert!(
        reqs[1].prompt.contains("1.txt does not contain \"right\""),
        "{}",
        reqs[1].prompt
    );
    assert!(
        reqs[1].prompt.contains("checks failed"),
        "{}",
        reqs[1].prompt
    );
    // The follow-up's server is told the real session id.
    let entry = &reqs[1].mcp_servers[0].1;
    assert!(
        entry["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x.as_str() == Some(a[0].session_id.as_str()))
    );
    let back = events(&w, "sent_back");
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].data["session_id"], json!(a[0].session_id));
    assert_eq!(events(&w, "check_failed").len(), 1);
}

/// Linux pass retro (step 40): a check ran before the agent said the file was written. A turn that ends without
/// step_ready is not checked; the session is told once to go on, and is checked after it calls step_ready.
#[test]
fn v2_a_turn_without_step_ready_is_not_checked() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    agent(&w, |step, call, root, t| {
        if call.turn == 1 {
            std::fs::write(root.join(format!("{}.txt", step.number)), "half\n").unwrap();
            return;
        }
        assert!(
            call.prompt.contains("ended without step_ready"),
            "{}",
            call.prompt
        );
        std::fs::write(root.join(format!("{}.txt", step.number)), "right\n").unwrap();
        ready(t);
    });
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    let a: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(a, vec!["not_ready", "done"]);
    let reqs = step_requests(&w);
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].session_id, None);
    assert!(reqs[1].session_id.is_some(), "the same session goes on");
    assert_eq!(events(&w, "ready_asked").len(), 1);
    assert!(
        events(&w, "check_failed").is_empty(),
        "the half-written file was never checked"
    );
    assert!(events(&w, "not_yet").is_empty());
}

/// An agent that never calls step_ready cannot hold the run: the second such turn in a row is checked.
#[test]
fn v2_an_agent_that_never_calls_step_ready_is_checked_on_its_second_turn() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    agent(&w, |step, _, root, _| {
        std::fs::write(root.join(format!("{}.txt", step.number)), "right\n").unwrap();
    });
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    let a: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(a, vec!["not_ready", "done"]);
}

#[test]
fn a_blocked_step_is_set_aside_and_the_next_independent_step_still_runs() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let s3 = add_step(&w, "3", &["1"], "done");
    agent(&w, |step, _, root, t| {
        if step.number == "1" {
            t.run_tool(
                "step_blocked",
                &json!({"kind": "secret", "need": "the mail server password"}),
            )
            .unwrap();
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
    assert_eq!(
        report.waiting,
        vec![(
            "3".to_string(),
            "needs step 1, which is not done yet".to_string()
        )]
    );
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::SetAside);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s3.id).unwrap().status, Status::Open);
    assert_eq!(db::attempts(&w.db, s1.id).unwrap()[0].outcome, "blocked");
    // The blocked step was not checked: no check ran for it.
    assert!(events(&w, "check_failed").is_empty());
    assert_eq!(events(&w, "step_set_aside").len(), 1);
    assert_eq!(step_requests(&w).len(), 2, "step 3 never started");
}

#[test]
fn a_secret_in_the_diff_fails_the_step_at_stage_c() {
    let w = world();
    let s = add_step(&w, "1", &[], "done");
    agent(&w, |step, call, root, t| {
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        let settings = if call.turn == 1 {
            "region = north\naws_key = AKIAQWERTYUIOPASDFGH\n"
        } else {
            "region = north\n"
        };
        std::fs::write(root.join("settings.txt"), settings).unwrap();
        ready(t);
    });
    let report = run(&w);

    let found = events(&w, "secret_found");
    assert_eq!(found.len(), 1);
    assert!(
        found[0].reason.contains("settings.txt:2"),
        "{}",
        found[0].reason
    );
    assert!(
        !found[0].reason.contains("QWERTYUIOPASDFGH"),
        "the value is never shown"
    );
    let not_yet = events(&w, "not_yet");
    assert_eq!(not_yet[0].data["stage"], "secrets");
    // Stage c failed, so the whole-project compare (stage d) did not run for that attempt.
    let first_secret = found[0].id;
    assert!(
        events(&w, "whole_project_passed")
            .iter()
            .all(|e| e.id > first_secret)
    );
    let reqs = step_requests(&w);
    assert!(
        reqs[1].prompt.contains("settings.txt:2 (AWS access key)"),
        "{}",
        reqs[1].prompt
    );
    assert!(!reqs[1].prompt.contains("QWERTYUIOPASDFGH"));
    // Taken out in the same session: done.
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
}

#[test]
fn the_setting_is_on_by_default() {
    assert!(on(&Map::new()), "on by default since step 33");
    let mut m = Map::new();
    m.insert(SETTING.into(), json!(false));
    assert!(!on(&m), "false sends runs to v1");
    m.insert(SETTING.into(), json!(true));
    assert!(on(&m));
}

// ---------------------------------------------------------------------------------------------------------------
// Step 13a: the kept parts of v1 in the v2 run loop. Twins of the BASELINE-RUNNER.md rows for usage-limit and outage
// waits, the waiting run that holds no agent, pause after each step, the return point, copy-first and costs.
// ---------------------------------------------------------------------------------------------------------------

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The agent as `agent()` has it, except that `early` may end a turn first with its own reply (an error end).
fn agent_or(
    w: &World,
    early: impl Fn(&Step, &AgentCall) -> Option<AgentReply> + Send + Sync + 'static,
    f: impl Fn(&Step, &AgentCall, &Path, &RunTools) + Send + Sync + 'static,
) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = working(&db, plan);
        if let Some(r) = early(&step, call) {
            return r;
        }
        let t = tools(&db, &root, &step, call);
        f(&step, call, &root, &t);
        AgentReply::default()
    });
}

fn work_file(step: &Step, _: &AgentCall, root: &Path, t: &RunTools) {
    std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
    ready(t);
}

fn overloaded() -> AgentReply {
    AgentReply {
        result: Some(r#"API Error: 529 {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#.into()),
        is_error: true,
        ..Default::default()
    }
}

fn run_as(
    w: &World,
    run_id: &str,
    controls: &Controls,
    tune: impl FnOnce(&mut RunConfig),
) -> RunReport {
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        run_id,
        "test-model",
    );
    tune(&mut cfg);
    run_plan(&w.db, w.plan, cfg, &w.env, controls, &mut |_| {}).unwrap()
}

fn outcomes(w: &World, step: &Step) -> Vec<String> {
    db::attempts(&w.db, step.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect()
}

#[test]
fn v2_a_usage_limit_waits_for_the_reset_and_the_step_is_tried_again() {
    let w = world();
    let s = add_step(&w, "1", &[], "done");
    let started = w.env.now_ms();
    let closed_while_waiting = Arc::new(AtomicBool::new(false));
    let seen = closed_while_waiting.clone();
    agent_or(
        &w,
        |_, c| {
            (c.turn == 1).then(|| AgentReply {
                result: Some("You've hit your usage limit · resets 11pm (UTC)".into()),
                is_error: true,
                cost: Some(0.1),
                ..Default::default()
            })
        },
        move |step, call, root, t| {
            // The first turn's session was closed while the run waited, and the clock stands at the reset.
            seen.store(
                call.env.stopped().iter().any(|id| id == call.session_id),
                Ordering::SeqCst,
            );
            work_file(step, call, root, t);
        },
    );
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    let reqs = step_requests(&w);
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].prompt, reqs[1].prompt, "the same prompt goes again");
    assert!(
        w.env.now_ms() - started >= 14 * 3_600_000,
        "waited {} ms",
        w.env.now_ms() - started
    );
    // The limit is no failed try: it is a wait, then the step is done.
    assert_eq!(outcomes(&w, &s), vec!["waited", "done"]);
    assert_eq!(events(&w, "limit_wait").len(), 1);
    assert_eq!(events(&w, "limit_over").len(), 1);
    assert!(events(&w, "step_set_aside").is_empty());
    assert!(
        closed_while_waiting.load(Ordering::SeqCst),
        "no agent stays open while the run waits"
    );
    // Costs: the wait's cost counts, the sums are right (0.1 for the limit turn, 0.01 for the next).
    let attempts = db::attempts(&w.db, s.id).unwrap();
    assert!(
        (attempts[0].cost - 0.1).abs() < 1e-9,
        "{:?}",
        attempts[0].cost
    );
    assert!(
        (attempts[1].cost - 0.01).abs() < 1e-9,
        "{:?}",
        attempts[1].cost
    );
    assert!((report.cost_usd - 0.11).abs() < 1e-9, "{}", report.cost_usd);
}

#[test]
fn v2_a_provider_outage_is_no_failure_the_run_waits_says_so_once_and_goes_on() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let started = w.env.now_ms();
    // Step 1's first two tries meet the provider down.
    agent_or(
        &w,
        |step, c| (step.number == "1" && c.env.prompts().len() <= 2).then(overloaded),
        work_file,
    );
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(report.done, vec!["1", "2"]);
    // The outages are not tries: step 1 was done by its first counted try.
    assert_eq!(outcomes(&w, &s1), vec!["waited", "waited", "done"]);
    assert_eq!(outcomes(&w, &s2), vec!["done"]);
    let said = events(&w, "outage_wait");
    assert_eq!(said.len(), 1, "said once");
    assert_eq!(
        said[0].reason,
        "The model provider is not answering: the run waits and goes on by itself when it is back."
    );
    let waits = events(&w, "outage_waited");
    assert_eq!(waits.len(), 2, "{waits:?}");
    assert!(
        waits[0].reason.starts_with(
            "waited, then went on: the model provider is not answering (API Error: 529"
        ),
        "{}",
        waits[0].reason
    );
    // 1 minute, then 2 (it waits longer the more outages in a row).
    assert!(w.env.now_ms() - started >= 3 * 60_000);
    assert!(events(&w, "step_set_aside").is_empty());
}

#[test]
fn v2_a_proxy_that_does_not_answer_holds_the_try_until_it_is_back() {
    let w = world();
    let s = add_step(&w, "1", &[], "done");
    *w.env.proxy.lock().unwrap() = Some("http://127.0.0.1:8787".into());
    // Down when the outage is read and at the first look, then back.
    *w.env.up.lock().unwrap() = vec![false, false, true];
    agent_or(
        &w,
        |_, c| (c.env.prompts().len() == 1).then(overloaded),
        work_file,
    );
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(outcomes(&w, &s), vec!["waited", "done"]);
    let said = events(&w, "outage_wait");
    assert_eq!(said.len(), 1);
    assert!(
        said[0]
            .reason
            .starts_with("The proxy at 127.0.0.1:8787 is not answering"),
        "{}",
        said[0].reason
    );
    assert!(
        w.env
            .calls()
            .iter()
            .filter(|c| *c == "health_probe")
            .count()
            >= 3
    );
}

// The agent's session ended in an error with nothing in its lines (its process ended) while the network was down:
// the run waits for the provider instead of setting the step aside, then the step goes on. With the provider up, the
// same error is the step's failure as before.
#[test]
fn v2_a_failed_turn_while_the_network_is_down_waits_instead_of_setting_the_step_aside() {
    let w = world();
    let s = add_step(&w, "1", &[], "done");
    // Unreachable when the failure is read, then back.
    *w.env.up.lock().unwrap() = vec![false, true];
    agent_or(
        &w,
        |_, c| {
            (c.env.prompts().len() == 1).then(|| AgentReply {
                status: Some("error"),
                ..Default::default()
            })
        },
        work_file,
    );
    let report = run(&w);
    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(outcomes(&w, &s), vec!["waited", "done"]);
    assert!(events(&w, "step_set_aside").is_empty());
    let said = events(&w, "outage_wait");
    assert_eq!(said.len(), 1);
    assert!(
        said[0]
            .reason
            .starts_with("The model provider is not answering"),
        "{}",
        said[0].reason
    );

    let w = world();
    let s = add_step(&w, "1", &[], "done");
    agent_or(
        &w,
        |_, _| {
            Some(AgentReply {
                status: Some("error"),
                ..Default::default()
            })
        },
        work_file,
    );
    run(&w);
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    assert_eq!(outcomes(&w, &s), vec!["error"]);
}

#[test]
fn v2_an_outage_that_never_goes_away_sets_the_step_aside_and_the_run_goes_on() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    agent_or(
        &w,
        |step, _| (step.number == "1").then(overloaded),
        work_file,
    );
    let report = run(&w);

    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::SetAside);
    assert!(
        report.set_aside[0].1.contains("kept failing for 3 hours"),
        "{:?}",
        report.set_aside
    );
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert!(outcomes(&w, &s1).iter().all(|o| o == "waited"));
}

#[test]
fn v2_a_run_that_only_waits_for_the_owner_keeps_no_agent_open() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    agent(&w, |step, _, root, t| {
        if step.number == "1" {
            t.run_tool(
                "step_blocked",
                &json!({"kind": "secret", "need": "the mail server password"}),
            )
            .unwrap();
        } else {
            std::fs::write(root.join("2.txt"), "done\n").unwrap();
            ready(t);
        }
    });
    let report = run(&w);

    assert_eq!(report.done, vec!["2"]);
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::SetAside);
    let stopped = w.env.stopped();
    let open: Vec<String> = [&s1, &s2]
        .iter()
        .flat_map(|s| db::attempts(&w.db, s.id).unwrap())
        .map(|a| a.session_id)
        .filter(|id| !id.is_empty() && !stopped.contains(id))
        .collect();
    assert!(
        open.is_empty(),
        "sessions left open while the run waited: {open:?}"
    );
    assert!(!stopped.is_empty());
}

#[test]
fn v2_pause_after_each_step_stops_after_a_whole_step_and_the_next_run_goes_on_from_the_next_one() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    agent(&w, work_file_ref);
    let first = run_as(&w, "run-pause-1", &Controls::default(), |c| {
        c.pause = Some(PauseMode::Step)
    });

    assert_eq!(first.status, "stopped");
    assert_eq!(first.done, vec!["1"]);
    assert!(
        first.message.contains("Paused after step 1"),
        "{}",
        first.message
    );
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Open);
    assert!(!w.root.join("2.txt").exists());

    let second = run_as(&w, "run-pause-2", &Controls::default(), |_| {});
    assert_eq!(second.status, "finished", "{second:?}");
    assert_eq!(
        second.done,
        vec!["2"],
        "goes on from the next step; step 1 is not done again"
    );
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert_eq!(db::attempts(&w.db, s1.id).unwrap().len(), 1);
}

fn work_file_ref(step: &Step, call: &AgentCall, root: &Path, t: &RunTools) {
    work_file(step, call, root, t)
}

#[test]
fn v2_the_last_step_does_not_pause_the_run_and_an_owner_pause_stops_after_a_whole_step() {
    let w = world();
    add_step(&w, "1", &[], "done");
    agent(&w, work_file_ref);
    // Set to pause after every step, the one step left is the last: the run ends finished.
    let r = run_as(&w, "run-pause-last", &Controls::default(), |c| {
        c.pause = Some(PauseMode::Step)
    });
    assert_eq!(r.status, "finished");

    // The owner's Pause (set before the step ends) is honoured after the whole step, and cleared.
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let controls = Controls::default();
    let c2 = Arc::new(controls);
    let during = c2.clone();
    agent(&w, move |step, call, root, t| {
        work_file(step, call, root, t);
        if step.number == "1" {
            // Pressed after the agent's last move: the turn has already ended when the runner reads it.
            during.pause();
        }
    });
    let report = run_as(&w, "run-pause-owner", &c2, |_| {});
    assert_eq!(report.status, "paused", "{report:?}");
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Open);
    assert!(!c2.pausing(), "the pause is done with");
}

/// STABLE-FLOWS 0.1.86 (Mac): Pause pressed while a step worked did nothing to that step. Runner v2 has no step log,
/// so the agent was never asked to stop, and the step went on through its checks and another fix round; only the next
/// step waited (with the last step, the pause did nothing at all).
#[test]
fn v2_an_owner_pause_in_the_middle_of_a_step_stops_that_step_and_resume_goes_on_from_its_handover()
{
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let c = Arc::new(Controls::default());
    let during = c.clone();
    agent(&w, move |step, call, root, t| {
        if step.number == "1" && call.turn == 1 {
            // Half-way: the owner presses Pause; the agent has not called step_ready.
            std::fs::write(root.join("1.txt"), "do").unwrap();
            during.pause();
            return;
        }
        work_file(step, call, root, t);
    });
    let report = run_as(&w, "run-pause-mid", &c, |_| {});
    assert_eq!(report.status, "paused", "{report:?}");
    assert!(
        w.env.sent().iter().any(
            |(_, t)| t.contains("the owner pauses the run now") && t.contains("handover_write")
        ),
        "the step's agent is asked to stop and write its handover"
    );
    let tries = db::attempts(&w.db, s1.id).unwrap();
    assert_eq!(tries.len(), 1, "no fix round after the pause");
    assert_eq!(tries[0].outcome, "paused");
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Open);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Open);
    assert!(!w.root.join("2.txt").exists());
    assert!(!c.pausing(), "the pause is done with");

    let again = run_as(&w, "run-pause-mid-2", &Controls::default(), |_| {});
    assert_eq!(again.status, "finished", "{again:?}");
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
}

/// The same, pressed in a turn whose agent called the step ready but whose checks fail: the step is not sent back for
/// another round; it waits.
#[test]
fn v2_an_owner_pause_holds_a_step_before_it_goes_back_for_another_round() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let c = Arc::new(Controls::default());
    let during = c.clone();
    agent(&w, move |step, call, root, t| {
        if call.turn == 1 {
            std::fs::write(root.join("1.txt"), "not yet\n").unwrap();
            ready(t);
            during.pause();
            return;
        }
        work_file(step, call, root, t);
    });
    let report = run_as(&w, "run-pause-round", &c, |_| {});
    assert_eq!(report.status, "paused", "{report:?}");
    assert_eq!(db::attempts(&w.db, s1.id).unwrap().len(), 1);
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Open);
}

/// STABLE-FLOWS 0.1.86 (Mac): Stop pressed while the runner checked a step: the step was still sent back for another
/// round (a "sent back" line and a new turn asked) before the run stopped.
#[test]
fn v2_an_owner_stop_while_a_step_is_checked_sends_it_back_for_no_next_round() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    db::check_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "command",
        &json!({"command": "sleep 1; false"}),
    )
    .unwrap();
    let c = Arc::new(Controls::default());
    let during = c.clone();
    agent(&w, move |step, call, root, t| {
        work_file(step, call, root, t);
        let c = during.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            c.stop();
        });
    });
    let report = run_as(&w, "run-stop-checking", &c, |_| {});
    assert_eq!(report.status, "stopped", "{report:?}");
    assert_eq!(
        db::attempts(&w.db, s1.id).unwrap().len(),
        1,
        "no next round"
    );
    let events: Vec<String> = db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .map(|e| e.event)
        .collect();
    assert!(!events.iter().any(|x| x == "sent_back"), "{events:?}");
    assert!(events.iter().any(|x| x == "step_stopped"), "{events:?}");
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Open);
}

#[test]
fn v2_waits_end_when_the_owner_stops_or_pauses_and_a_wait_without_either_runs_to_its_moment() {
    let w = world();
    let setup = TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    let now = w.env.now_ms();
    let stop = Controls::default();
    stop.stop();
    assert_eq!(
        kept::wait_until(&w.env, &stop, now + 3_600_000),
        Waited::Stopped
    );
    let pause = Controls::default();
    pause.pause();
    assert_eq!(
        kept::wait_until(&w.env, &pause, now + 3_600_000),
        Waited::Paused
    );
    let down = crate::plan::health::Down::Provider("API Error: 529".into());
    assert_eq!(
        kept::wait_healthy(&w.env, &pause, &setup, &down, 1).0,
        Waited::Paused
    );
    assert_eq!(
        kept::wait_healthy(&w.env, &stop, &setup, &down, 1).0,
        Waited::Stopped
    );
    let free = Controls::default();
    assert_eq!(
        kept::wait_until(&w.env, &free, w.env.now_ms() + 60_000),
        Waited::Back
    );
    let (how, minutes) = kept::wait_healthy(&w.env, &free, &setup, &down, 2);
    assert_eq!((how, minutes), (Waited::Back, 2));
}

#[test]
fn v2_every_run_keeps_a_return_point_before_its_first_step_and_closes_it_at_the_end() {
    let w = world();
    add_step(&w, "1", &[], "done");
    agent(&w, work_file_ref);
    let report = run(&w);

    assert_eq!(report.status, "finished");
    let calls = w.env.calls();
    let saved = calls
        .iter()
        .position(|c| c.starts_with("return_point_save "))
        .unwrap_or_else(|| panic!("{calls:?}"));
    let first_turn = calls
        .iter()
        .position(|c| c == "agent_start")
        .unwrap_or(usize::MAX);
    assert!(
        saved < first_turn,
        "saved before any agent works: {calls:?}"
    );
    let closed = calls
        .iter()
        .rposition(|c| c == "return_point_close")
        .expect("closed when the run ends");
    assert!(closed > saved);
    let line = &events(&w, "return_point")[0];
    assert!(
        line.reason.contains("Rewind to before this run"),
        "{}",
        line.reason
    );
    assert_eq!(line.data["saved"], true);
    assert!(
        line.id < events(&w, "clean_start")[0].id,
        "before the clean start and the first step"
    );
}

#[test]
fn v2_a_copy_first_run_works_on_the_copy_and_applies_it_when_every_step_is_done() {
    let holder = tempfile::tempdir().unwrap();
    let real = holder.path().join("shop");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("README.txt"), "A test project.\n").unwrap();
    let copy_id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &copy_id, &[]).unwrap();
    let w = world_in(holder, PathBuf::from(&st.copy));
    add_step(&w, "1", &[], "done");
    agent(&w, work_file_ref);
    let report = run_as(&w, "run-copy-1", &Controls::default(), |c| {
        c.copy_id = Some(copy_id.clone())
    });

    assert_eq!(report.status, "finished", "{report:?}");
    // The step worked in the copy; the real project is untouched until the end.
    assert!(w.root.join("1.txt").exists());
    assert!(!real.join("1.txt").exists());
    assert_eq!(
        events(&w, "copy_first").len(),
        0,
        "the run id differs: events are by run"
    );
    let said: Vec<_> = db::timeline_of_run(&w.db, "run-copy-1")
        .unwrap()
        .into_iter()
        .filter(|e| e.event == "copy_first")
        .collect();
    assert_eq!(said.len(), 1);
    assert!(
        db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.text.contains("copy")),
        "every step is told about the copy"
    );
    // The caller ends it: every step done, so the copy is applied and removed.
    assert!(kept::every_step_done(&w.db, w.plan).unwrap());
    let said = kept::copy_first_end(&copy_id, &real, "run-copy-1", true).unwrap();
    assert!(said.starts_with("Applied"), "{said}");
    assert!(real.join("1.txt").exists());
    assert!(
        !std::path::Path::new(&st.copy).exists(),
        "the copy is removed"
    );
}

#[test]
fn v2_a_copy_first_run_with_steps_left_goes_on_in_the_same_copy() {
    let holder = tempfile::tempdir().unwrap();
    let real = holder.path().join("shop");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("README.txt"), "A test project.\n").unwrap();
    let copy_id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &copy_id, &[]).unwrap();
    let w = world_in(holder, PathBuf::from(&st.copy));
    add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    agent(&w, |step, call, root, t| {
        if step.number == "2" {
            t.run_tool(
                "step_blocked",
                &json!({"kind": "secret", "need": "the mail server password"}),
            )
            .unwrap();
        } else {
            work_file(step, call, root, t);
        }
    });
    let report = run_as(&w, "run-copy-a", &Controls::default(), |c| {
        c.copy_id = Some(copy_id.clone())
    });
    assert_eq!(report.status, "waiting", "{report:?}");
    // A blocked step is left: the copy is kept, the project is not changed.
    assert!(!kept::every_step_done(&w.db, w.plan).unwrap());
    let said = kept::copy_first_end(&copy_id, &real, "run-copy-a", false).unwrap();
    assert!(said.starts_with("Not every step is done"), "{said}");
    assert!(!real.join("1.txt").exists());

    // The next run goes on in that same copy (never a new one, never the real project), where step 1 is already done.
    let going_on =
        kept::copy_going_on(&copy_id, &real).expect("the unfinished copy is taken again");
    assert_eq!(going_on.copy, st.copy);
    assert_eq!(PathBuf::from(&going_on.copy), w.root);
    db::step_set_status(&w.db, s2.id, Status::Open).unwrap();
    agent(&w, work_file_ref);
    let again = run_as(&w, "run-copy-b", &Controls::default(), |c| {
        c.copy_id = Some(copy_id.clone())
    });
    assert_eq!(again.status, "finished", "{again:?}");
    assert_eq!(again.done, vec!["2"]);
    // The copy's note is in the facts once, not once per run.
    let notes = db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .filter(|f| f.text.contains("copy"))
        .count();
    assert_eq!(notes, 1);
    let said = kept::copy_first_end(
        &copy_id,
        &real,
        "run-copy-b",
        kept::every_step_done(&w.db, w.plan).unwrap(),
    )
    .unwrap();
    assert!(said.starts_with("Applied"), "{said}");
    assert!(real.join("1.txt").exists() && real.join("2.txt").exists());
}

#[test]
fn v2_costs_of_every_try_add_up_in_the_report() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    agent_or(
        &w,
        |_, _| None,
        |step, call, root, t| {
            let text = if call.turn == 1 { "wrong\n" } else { "right\n" };
            std::fs::write(root.join(format!("{}.txt", step.number)), text).unwrap();
            ready(t);
        },
    );
    let report = run(&w);

    assert_eq!(report.status, "finished");
    let a = db::attempts(&w.db, s.id).unwrap();
    assert_eq!(a.len(), 2);
    // The session's cost is a running total (0.01 a turn here); each attempt keeps its own share.
    assert!(
        (a[0].cost - 0.01).abs() < 1e-9 && (a[1].cost - 0.01).abs() < 1e-9,
        "{a:?}"
    );
    assert!((report.cost_usd - 0.02).abs() < 1e-9, "{}", report.cost_usd);
    let ended = &events(&w, "run_ended")[0];
    assert!((ended.data["cost_usd"].as_f64().unwrap() - 0.02).abs() < 1e-9);
}

// --- step 29a: the plan's own checks and the retro at the end of a run ----------------------------------------------

struct NoForge;
impl super::super::report::Forge for NoForge {
    fn github(&self, _root: &Path) -> Result<String, String> {
        Err("this test project has no GitHub remote".into())
    }
    fn open_pr(
        &self,
        _root: &Path,
        _pr: &super::super::report::PullRequest,
    ) -> Result<String, String> {
        Err("no PR in tests".into())
    }
}

#[test]
fn v2_the_plans_own_checks_run_again_at_the_end_with_their_results_in_the_timeline_and_the_report()
{
    let w = world();
    add_step(&w, "1", &[], "done");
    db::check_add(
        &w.db,
        w.plan,
        None,
        "file",
        &json!({"text": "file `1.txt` exists", "path": "1.txt", "exists": true}),
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        None,
        "file",
        &json!({"text": "file `missing.txt` exists", "path": "missing.txt", "exists": true}),
    )
    .unwrap();
    agent(&w, work_file_ref);
    let report = run(&w);

    assert_eq!(report.status, "finished");
    assert_eq!(
        report.plan_checks,
        Some(false),
        "one of the plan's own checks fails"
    );
    let line = &events(&w, PLAN_CHECKS_EVENT)[0];
    assert_eq!(line.data["ok"], false);
    assert!(line.reason.contains("missing.txt"), "{}", line.reason);
    let plan_level: Vec<String> = db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .filter(|e| e.step_id.is_none() && (e.event == "check_passed" || e.event == "check_failed"))
        .map(|e| e.event)
        .collect();
    assert_eq!(plan_level, vec!["check_passed", "check_failed"]);
    assert!(
        line.id < events(&w, "run_ended")[0].id,
        "run before the run's end line"
    );
    assert_eq!(events(&w, "run_ended")[0].data["plan_checks"], false);

    let r = super::super::report::report(&w.db, w.plan, Some(RUN), &w.root, &NoForge)
        .unwrap()
        .unwrap();
    let results: Vec<&str> = r.plan_checks.iter().map(|c| c.result.as_str()).collect();
    assert_eq!(results, vec!["passed", "failed"]);
    assert_eq!(r.risk.level, "high", "{:?}", r.risk.reasons);
}

#[test]
fn v2_a_plan_with_no_checks_of_its_own_or_a_stopped_run_runs_none_at_the_end() {
    let w = world();
    add_step(&w, "1", &[], "done");
    agent(&w, work_file_ref);
    let report = run(&w);
    assert_eq!(report.plan_checks, None);
    assert!(events(&w, PLAN_CHECKS_EVENT).is_empty());

    let w = world();
    add_step(&w, "1", &[], "done");
    db::check_add(&w.db, w.plan, None, "file", &json!({"path": "1.txt"})).unwrap();
    agent(&w, work_file_ref);
    let stop = Controls::default();
    stop.stop();
    let report = run_as(&w, RUN, &stop, |_| {});
    assert_eq!(report.status, "stopped");
    assert_eq!(
        report.plan_checks, None,
        "the owner stopped it: nothing more is run"
    );
    assert!(events(&w, PLAN_CHECKS_EVENT).is_empty());
}

#[test]
fn v2_the_retro_starts_when_the_run_ends_and_the_report_window_then_asks_no_model() {
    let w = world();
    add_step(&w, "1", &[], "done");
    agent(&w, work_file_ref);
    let report = run(&w);
    assert_eq!(report.status, "finished");

    let retro = super::super::retro::load(&w.db, RUN)
        .unwrap()
        .expect("the run had its retro");
    assert_eq!(events(&w, super::super::retro::RETRO_EVENT).len(), 1);
    let asked = w
        .env
        .requests()
        .into_iter()
        .filter(|r| r.title.as_deref() == Some(super::super::retro::TITLE))
        .count();
    assert_eq!(asked, 1, "the small model was asked once, by the run");
    // The window's retro finds it done: no prompt, and running it again writes nothing.
    assert_eq!(
        super::super::retro::window_prompt(&w.db, w.plan, RUN, &w.root).unwrap(),
        None
    );
    let again = super::super::retro::run(
        &w.db,
        &w.db,
        w.plan,
        RUN,
        &w.root,
        &w.root.join("T.md"),
        None,
        "the window",
    )
    .unwrap();
    assert_eq!(again.event_id, retro.event_id);
    assert_eq!(events(&w, super::super::retro::RETRO_EVENT).len(), 1);
}

/// STABLE-FLOWS 0.1.86 (Mac, flow 16): a step's "eyes:" check never reached the Inbox, so nobody was asked to look.
/// A done step's eyes checks go on the plan's one review list, which an open list from before keeps its entries in.
#[test]
fn v2_a_done_steps_eyes_checks_go_on_the_plans_review_list_in_the_inbox() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let (kind, spec) = crate::plan::v2::import::check_from_words("eyes: the logo looks right");
    db::check_add(&w.db, w.plan, Some(s1.id), &kind, &spec).unwrap();
    let key = crate::plan::review::key("p1", "PLAN.md");
    let earlier = crate::plan::review::inbox_item(
        "p1",
        "",
        "PLAN.md",
        "run-before",
        "",
        &[crate::plan::runner::LookItem {
            number: Some("0".into()),
            title: "Earlier".into(),
            what: "the old header".into(),
        }],
    );
    w.env.inbox_add(&earlier).unwrap();
    agent(&w, work_file_ref);
    let report = run(&w);
    assert_eq!(
        db::step_get(&w.db, s1.id).unwrap().status,
        Status::Done,
        "{report:?}"
    );
    let lists: Vec<_> = w
        .env
        .inbox()
        .into_iter()
        .filter(|i| i.key.as_deref() == Some(&key))
        .collect();
    assert_eq!(lists.len(), 1);
    assert!(
        lists[0].title.ends_with("2 things to look at from PLAN.md"),
        "{}",
        lists[0].title
    );
    assert!(
        lists[0]
            .text
            .contains("Step 1: Test step 1: the logo looks right"),
        "{}",
        lists[0].text
    );
    assert!(
        lists[0].text.contains("the old header"),
        "{}",
        lists[0].text
    );
}

/// Step 64 (owner on Windows 2026-12-10: a second PHP server was left behind): a server a step starts and leaves
/// running is stopped when the step ends, with a timeline line; one that listened before the run is left alone.
#[test]
fn a_server_a_step_left_running_is_stopped_when_the_step_ends() {
    let w = world();
    add_step(&w, "1", &[], "done");
    add_step(&w, "2", &["1"], "done");
    w.env.listen(10, 80);
    agent(&w, |step, call, root, t| {
        if step.number == "1" {
            call.env.listen(4242, 8765);
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(t);
    });
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(
        w.env.servers_stopped(),
        vec![4242],
        "only the step's own server"
    );
    let stopped = events(&w, SERVER_STOPPED_EVENT);
    assert_eq!(stopped.len(), 1);
    assert_eq!(number_of(&w, stopped[0].step_id), "1");
    assert!(
        stopped[0]
            .reason
            .contains("stopped the test server it left running on port 8765"),
        "{}",
        stopped[0].reason
    );
}

/// Step 67 (owner on Windows 2026-12-10): the model picked at the bottom of the chat while a step runs is the step's
/// model from its next turn, with a timeline line; the plan's judge keeps the model picked on the start form.
#[test]
fn the_chats_model_pick_during_a_step_goes_to_its_next_turn_and_the_judge_keeps_its_own() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    let controls = std::sync::Arc::new(Controls::default());
    let c = controls.clone();
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = working(&db, plan);
        let t = tools(&db, &root, &step, call);
        if call.turn == 1 {
            c.switch_model("claude-opus-5-5");
        }
        let text = if call.turn == 1 { "wrong\n" } else { "right\n" };
        std::fs::write(root.join(format!("{}.txt", step.number)), text).unwrap();
        ready(&t);
        AgentReply {
            ticks: 2,
            ..Default::default()
        }
    });
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "claude-sonnet-5-5",
    );
    cfg.judge_model = "claude-fable-5-2".into();
    let report = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let models: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.model)
        .collect();
    assert_eq!(models, vec!["claude-sonnet-5-5", "claude-opus-5-5"]);
    let picked = events(&w, OWNER_MODEL_EVENT);
    assert_eq!(picked.len(), 1);
    assert!(
        picked[0].reason.contains("you picked claude-opus-5-5"),
        "{}",
        picked[0].reason
    );
    assert_eq!(
        report.judge_model, "claude-fable-5-2",
        "the judge keeps its model"
    );
}

use std::sync::Mutex;

/// A static site and its run copy beside it, both with the original menu page (the copy is made from the project).
fn bakery() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let holder = tempfile::tempdir().unwrap();
    let parent = holder.path().canonicalize().unwrap();
    let real = parent.join("bakery");
    let copy = parent.join("bakery-jagnar-copy");
    for d in [&real, &copy] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("index.html"), "<h1>Bakery</h1>\n").unwrap();
        std::fs::write(d.join("menu.html"), "<p>Menu coming soon</p>\n").unwrap();
    }
    (holder, real, copy)
}

/// One step whose only check is a url check; its agent writes the menu table in the folder it works in and keeps
/// what step_get gave it.
fn menu_step(w: &World, url: &str) -> Arc<Mutex<String>> {
    menu_step_checked(w, "url", json!({"url": url, "contains": "Croissant"}))
}

/// `menu_step` with its one check of the given kind and spec.
fn menu_step_checked(w: &World, kind: &str, spec: serde_json::Value) -> Arc<Mutex<String>> {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "1".into(),
            title: "Menu table".into(),
            goal: "menu.html shows the table of breads".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(&w.db, w.plan, Some(s.id), kind, &spec).unwrap();
    let packet = Arc::new(Mutex::new(String::new()));
    let kept = packet.clone();
    agent(w, move |_, _, root, t| {
        *kept.lock().unwrap() = t.run_tool("step_get", &json!({})).unwrap();
        std::fs::write(
            root.join("menu.html"),
            "<table><tr><td>Croissant</td></tr></table>\n",
        )
        .unwrap();
        ready(t);
    });
    packet
}

fn answers(url: &str) -> bool {
    ureq::get(url).call().is_ok()
}

/// Zorin 2026-12-10, plan "Bakery site": the owner keeps `python3 -m http.server 4300` running in the project, the run
/// worked on its copy, and the url check on that port could never see the copy's work (step set aside). The runner
/// now serves the copy itself on a free port, checks there, says so in the timeline and the step's brief, and stops
/// that server when the run ends. The owner's folder and server are untouched.
#[test]
fn v2_a_copy_runs_url_check_on_the_owners_server_for_the_project_goes_to_a_server_the_runner_starts_on_the_copy()
 {
    let (holder, real, copy) = bakery();
    let owner = crate::static_server::StaticServer::start(&real).unwrap();
    let port = owner.port();
    let w = world_in(holder, copy.clone());
    w.env.serve_folder(
        port,
        crate::step_servers::ServedBy {
            pid: 4300,
            cwd: Some(real.clone()),
            command: vec![
                "python3".into(),
                "-m".into(),
                "http.server".into(),
                port.to_string(),
            ],
        },
    );
    let url = format!("http://127.0.0.1:{port}/menu.html");
    let packet = menu_step(&w, &url);
    let report = run_as(&w, "run-bakery", &Controls::default(), |c| {
        c.real_root = Some(real.clone())
    });

    assert_eq!(report.status, "finished", "{report:?}");
    assert!(
        std::fs::read_to_string(real.join("menu.html"))
            .unwrap()
            .contains("coming soon"),
        "the owner's folder is untouched"
    );
    let ev = |name: &str| -> Vec<db::Event> {
        db::timeline_of_run(&w.db, "run-bakery")
            .unwrap()
            .into_iter()
            .filter(|e| e.event == name)
            .collect()
    };
    let rewrites = ev(copysite::EVENT);
    assert_eq!(rewrites.len(), 1, "{rewrites:?}");
    let to = rewrites[0].data["to"].as_str().unwrap().to_string();
    assert_eq!(rewrites[0].data["from"], format!("http://127.0.0.1:{port}"));
    assert!(
        to.starts_with("http://127.0.0.1:") && to != format!("http://127.0.0.1:{port}"),
        "{to}"
    );
    assert!(
        rewrites[0].reason.contains("serves the original folder"),
        "{}",
        rewrites[0].reason
    );
    // The check passed at the copy's address.
    let passed = ev("check_passed");
    assert!(
        passed
            .iter()
            .any(|e| e.data["url_for_copy"].as_str().unwrap_or("") == format!("{to}/menu.html")),
        "{passed:?}"
    );
    // The step was told where the copy is served.
    let p = packet.lock().unwrap().clone();
    assert!(
        p.contains(&format!("served from the copy at {to}/"))
            && p.contains(&format!("http://127.0.0.1:{port}/")),
        "{p}"
    );
    // The runner's server was started and stopped with the run; the owner's still answers.
    assert_eq!(ev(copysite::SERVER_STARTED_EVENT).len(), 1);
    assert_eq!(ev(copysite::SERVER_STOPPED_EVENT).len(), 1);
    assert!(
        !answers(&format!("{to}/menu.html")),
        "stopped at the run's end"
    );
    assert!(answers(&url), "the owner's server is left alone");
    drop(owner);
}

/// F49, Zorin b4 2026-12-13: the plan's checks were commands (`p=$(curl -fsS http://127.0.0.1:4300/) && ... grep`),
/// not url checks, so the address in them was never moved and they fetched the owner's server on the original folder
/// (step set aside as an owner blocker). The address inside a command check now goes to the copy's server too.
#[test]
fn f49_a_copy_runs_command_check_that_fetches_the_owners_server_goes_to_the_copy() {
    let (holder, real, copy) = bakery();
    let owner = crate::static_server::StaticServer::start(&real).unwrap();
    let port = owner.port();
    let w = world_in(holder, copy.clone());
    w.env.serve_folder(
        port,
        crate::step_servers::ServedBy {
            pid: 4300,
            cwd: Some(real.clone()),
            command: vec![
                "python3".into(),
                "-m".into(),
                "http.server".into(),
                port.to_string(),
            ],
        },
    );
    let command = format!("curl -fsS http://127.0.0.1:{port}/menu.html | grep -q Croissant");
    let packet = menu_step_checked(&w, "command", json!({ "command": command }));
    let report = run_as(&w, "run-curl", &Controls::default(), |c| {
        c.real_root = Some(real.clone())
    });

    assert_eq!(report.status, "finished", "{report:?}");
    let all = db::timeline_of_run(&w.db, "run-curl").unwrap();
    let rewrites: Vec<_> = all.iter().filter(|e| e.event == copysite::EVENT).collect();
    assert_eq!(rewrites.len(), 1, "{rewrites:?}");
    let to = rewrites[0].data["to"].as_str().unwrap().to_string();
    assert_ne!(to, format!("http://127.0.0.1:{port}"));
    assert!(all.iter().any(|e| e.event == "step_done"), "{all:?}");
    assert!(
        packet
            .lock()
            .unwrap()
            .contains(&format!("served from the copy at {to}/")),
        "the step is told the copy's address"
    );
    assert!(
        std::fs::read_to_string(real.join("menu.html"))
            .unwrap()
            .contains("coming soon"),
        "the owner's folder is untouched"
    );
    drop(owner);
}

/// Windows, WNMP (the owner's qp-auth run): nginx serves its www folder, the project at /bank-guestbook/ and the run's
/// copy beside it at /bank-guestbook-jagnar-copy/. A url check under the project's path is checked at the copy's path
/// on the same server, once one GET proved the copy answers there; no server is started.
#[test]
fn v2_a_copy_runs_url_check_under_a_shared_web_root_goes_to_the_copys_sibling_path() {
    let (holder, real, copy) = bakery();
    let parent = real.parent().unwrap().to_path_buf();
    // The web root holds both folders (what nginx is to www); nothing tells which folder the process runs in.
    let web = crate::static_server::StaticServer::start(&parent).unwrap();
    let port = web.port();
    let w = world_in(holder, copy.clone());
    let url = format!("http://localhost:{port}/bakery/menu.html");
    let packet = menu_step(&w, &url);
    let report = run_as(&w, "run-www", &Controls::default(), |c| {
        c.real_root = Some(real.clone())
    });

    assert_eq!(report.status, "finished", "{report:?}");
    let all = db::timeline_of_run(&w.db, "run-www").unwrap();
    let rewrites: Vec<_> = all.iter().filter(|e| e.event == copysite::EVENT).collect();
    assert_eq!(rewrites.len(), 1, "{rewrites:?}");
    assert_eq!(
        rewrites[0].data["from"],
        format!("http://localhost:{port}/bakery")
    );
    assert_eq!(
        rewrites[0].data["to"],
        format!("http://localhost:{port}/bakery-jagnar-copy")
    );
    assert!(
        all.iter()
            .all(|e| e.event != copysite::SERVER_STARTED_EVENT),
        "the web server serves the copy already"
    );
    assert!(
        packet
            .lock()
            .unwrap()
            .contains(&format!("http://localhost:{port}/bakery-jagnar-copy/")),
    );
    // The probe the runner used to prove the copy answers is gone from the copy.
    assert!(
        std::fs::read_dir(&copy)
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().contains("probe")),
    );
    drop(web);
}

/// A run not on a copy keeps its url checks as written: nothing is moved and no server is started.
#[test]
fn v2_a_run_not_on_a_copy_keeps_its_url_checks_as_written() {
    let (holder, real, _copy) = bakery();
    let site = crate::static_server::StaticServer::start(&real).unwrap();
    let port = site.port();
    let w = world_in(holder, real.clone());
    w.env.serve_folder(
        port,
        crate::step_servers::ServedBy {
            pid: 4300,
            cwd: Some(real.clone()),
            command: vec!["python3".into(), "-m".into(), "http.server".into()],
        },
    );
    let packet = menu_step(&w, &format!("http://127.0.0.1:{port}/menu.html"));
    let report = run_as(&w, "run-plain", &Controls::default(), |_| {});

    assert_eq!(report.status, "finished", "{report:?}");
    let all = db::timeline_of_run(&w.db, "run-plain").unwrap();
    assert!(
        all.iter().all(|e| e.event != copysite::EVENT
            && e.event != copysite::SERVER_STARTED_EVENT
            && e.data.get("url_for_copy").is_none()),
        "{all:?}"
    );
    assert!(!packet.lock().unwrap().contains("served from the copy"));
    drop(site);
}

#[test]
fn v2_a_run_limited_to_steps_1_2_works_on_those_only_and_says_what_is_left() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let s3 = add_step(&w, "3", &[], "done");
    agent(&w, work_file_ref);
    let report = run_as(&w, "run-range", &Controls::default(), |c| {
        c.ranges = vec![(1, 2)]
    });

    assert_eq!(report.done, vec!["1", "2"], "{report:?}");
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s3.id).unwrap().status, Status::Open);
    assert!(!w.root.join("3.txt").exists());
    assert!(report.waiting.is_empty(), "{:?}", report.waiting);
    assert_eq!(report.status, "stopped");
    assert!(
        report.message.contains("Left for a later run: step 3"),
        "{}",
        report.message
    );
}

#[test]
fn v2_only_one_step_works_on_that_step_and_its_sub_steps() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let sub = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "2x".into(),
            title: "Test sub-step".into(),
            goal: "write 2x.txt".into(),
            parent_id: Some(s2.id),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(sub.id),
        "file",
        &json!({"path": "2x.txt", "contains": "done"}),
    )
    .unwrap();
    let s3 = add_step(&w, "3", &[], "done");
    agent(&w, work_file_ref);
    let report = run_as(&w, "run-one", &Controls::default(), |c| {
        c.only_step = Some("2".into())
    });

    assert_eq!(
        db::step_get(&w.db, s1.id).unwrap().status,
        Status::Open,
        "{report:?}"
    );
    assert_eq!(
        db::step_get(&w.db, sub.id).unwrap().status,
        Status::Done,
        "{report:?}"
    );
    assert_eq!(
        db::step_get(&w.db, s2.id).unwrap().status,
        Status::Done,
        "{report:?}"
    );
    assert_eq!(db::step_get(&w.db, s3.id).unwrap().status, Status::Open);
    assert!(!w.root.join("1.txt").exists() && !w.root.join("3.txt").exists());
}

#[test]
fn v2_a_chosen_step_that_is_not_in_the_plan_runs_nothing() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    agent(&w, work_file_ref);
    let report = run_as(&w, "run-none", &Controls::default(), |c| {
        c.only_step = Some(String::new())
    });
    assert_eq!(
        db::step_get(&w.db, s1.id).unwrap().status,
        Status::Open,
        "{report:?}"
    );
    assert!(step_requests(&w).is_empty());
}

#[test]
fn v2_the_run_stops_at_its_budget_before_the_next_step_and_says_so() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "done");
    let s2 = add_step(&w, "2", &[], "done");
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = working(&db, plan);
        work_file(&step, call, &root, &tools(&db, &root, &step, call));
        AgentReply {
            cost: Some(1.5),
            ..Default::default()
        }
    });
    let report = run_as(&w, RUN, &Controls::default(), |c| c.budget_usd = 1.0);

    assert_eq!(report.status, "stopped", "{report:?}");
    assert_eq!(report.budget_reached, Some(1.0));
    assert!(
        report.message.contains("budget of $1.00"),
        "{}",
        report.message
    );
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Done);
    assert_eq!(
        db::step_get(&w.db, s2.id).unwrap().status,
        Status::Open,
        "step 2 is not started"
    );
    assert_eq!(events(&w, "budget_reached").len(), 1);
}

/// Lanes plan step 1: each turn keeps its tokens, its seconds and, for a fresh session, its start-up size.
#[test]
fn each_turn_keeps_its_tokens_seconds_and_start_up_size() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = working(&db, plan);
        let t = tools(&db, &root, &step, call);
        let text = if call.turn == 1 { "wrong\n" } else { "right\n" };
        std::fs::write(root.join("1.txt"), text).unwrap();
        ready(&t);
        // The session's first model call reads 23k tokens; the next one more.
        let size = if call.turn == 1 { 20_000 } else { 40_000 };
        AgentReply {
            lines: vec![json!({"type": "assistant", "message": {"usage": {
                "input_tokens": 10, "cache_read_input_tokens": size, "cache_creation_input_tokens": 3000}}})
            .to_string()],
            ..Default::default()
        }
    });
    let report = run(&w);

    assert_eq!(report.done, vec!["1"]);
    let a = db::attempts(&w.db, s.id).unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!(a[0].session_id, a[1].session_id);
    // Each turn of the stand-in agent adds 1000 input, 100 output and 5000 cache-read tokens and 2 seconds.
    for tried in &a {
        assert_eq!(tried.usage.input_tokens, 1000);
        assert_eq!(tried.usage.output_tokens, 100);
        assert_eq!(tried.usage.cache_read_tokens, 5000);
        assert!((tried.usage.seconds - 2.0).abs() < 1e-9);
    }
    // The start-up size is the fresh session's first call; the turn that went on in it has none.
    assert_eq!(a[0].usage.start_tokens, 23_010);
    assert_eq!(a[1].usage.start_tokens, 0);

    let steps = db::steps(&w.db, w.plan).unwrap();
    let (spend, _, _) = crate::plan::v2::screen::spend(&w.db, &steps, Some(RUN), false).unwrap();
    assert_eq!(spend[0].run_tokens, 2 * 6100);
    assert!((spend[0].run_secs - 4.0).abs() < 1e-9);
}

/// PLAN-SLIM step 9: the meter keeps, per step, the sessions started, the tokens by kind with cache writes apart, the
/// start-up size, index calls against whole reads (and outline answers) and compressed results fetched back.
#[test]
fn the_meter_shows_sessions_cache_writes_index_reads_and_fetched_back_cuts_per_step() {
    let w = world();
    let s = add_step(&w, "1", &[], "right");
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = working(&db, plan);
        let t = tools(&db, &root, &step, call);
        let text = if call.turn == 1 { "wrong\n" } else { "right\n" };
        std::fs::write(root.join("1.txt"), text).unwrap();
        ready(&t);
        let n = call.turn;
        let tool = |id: String, name: &str, input: serde_json::Value| {
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": id, "name": name, "input": input}]}})
            .to_string()
        };
        AgentReply {
            lines: vec![
                json!({"type": "assistant", "message": {"usage": {
                    "input_tokens": 10, "cache_read_input_tokens": 20_000, "cache_creation_input_tokens": 300}}})
                .to_string(),
                tool(format!("a{n}"), "mcp__jagnar__find_symbol", json!({"name": "run"})),
                tool(format!("b{n}"), "Read", json!({"file_path": "/p/src/big.rs"})),
                json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": format!("b{n}"),
                    "is_error": true, "content": format!("src/big.rs is 30000 characters, {} instead.",
                    crate::plan::v2::meter::OUTLINED_MARK)}]}})
                .to_string(),
                tool(format!("c{n}"), "mcp__jagnar__jagnar_retrieve", json!({"id": "x"})),
                json!({"type": "result", "usage": {"input_tokens": 10, "cache_creation_input_tokens": 300}})
                    .to_string(),
            ],
            ..Default::default()
        }
    });
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);

    let steps = db::steps(&w.db, w.plan).unwrap();
    let (spend, _, _) = crate::plan::v2::screen::spend(&w.db, &steps, Some(RUN), false).unwrap();
    let m = spend[0].meter;
    let step_meter = crate::plan::v2::meter::of_run(&w.db, RUN).unwrap()[&Some(s.id)];
    assert_eq!(m, step_meter);
    // One step session for both turns; its first call read 20,310 tokens.
    let step_rows: i64 =
        w.db.conn()
            .query_row(
                "SELECT SUM(fresh) FROM v2_meter WHERE run_id = ?1 AND kind = 'step'",
                [RUN],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(step_rows, 1);
    // The step session, its checker session and the judge's, which began while the step was verified.
    assert_eq!(m.sessions, 3, "{m:?}");
    assert_eq!(m.start_max, 20_310);
    // Each turn wrote 300 tokens to the cache; the stand-in agent's 1,000 input tokens a turn count them.
    assert_eq!(m.cache_write, 600);
    assert!(m.input >= 2 * 1000 - 600, "{m:?}");
    assert!(m.cache_read >= 2 * 5000 && m.output >= 2 * 100, "{m:?}");
    assert_eq!(
        (m.index_calls, m.whole_reads, m.outlined, m.fetched_back),
        (2, 2, 2, 2)
    );
    assert!(m.usd > 0.0, "{m:?}");

    let rep = crate::plan::v2::report::assemble(
        &w.db,
        w.plan,
        RUN,
        Default::default(),
        None,
        Err("no remote".into()),
    )
    .unwrap();
    assert_eq!(rep.spend[0].meter, m);
    assert!(rep.meter.sessions >= m.sessions && rep.meter.cache_write >= 600);
}

/// Lanes plan step 4: every step's first message carries the size rule (split only a big step, what a piece session
/// costs to start, the model suggestion), and a step whose agent keeps it whole, or writes one piece, runs as before.
#[test]
fn the_first_message_has_the_size_rule_and_a_one_piece_step_runs_as_before() {
    let w = world();
    add_step(&w, "1", &[], "done");
    add_step(&w, "2", &[], "done");
    agent(&w, |step, _, root, t| {
        if step.number == "2" {
            let one = t
                .run_tool(
                    "pieces_plan",
                    &json!({"pieces": [{"number": 1, "title": "All of it", "files": ["2.txt"]}]}),
                )
                .unwrap();
            assert!(one.starts_with("One piece: the step stays whole"), "{one}");
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(t);
    });
    let report = run(&w);
    assert_eq!(report.status, "finished");
    assert_eq!(report.done, vec!["1", "2"]);
    let reqs = step_requests(&w);
    assert_eq!(reqs.len(), 2, "one session each, no piece sessions");
    for r in &reqs {
        assert!(
            r.prompt.contains(&crate::plan::v2::pieces::size_rule()),
            "{}",
            r.prompt
        );
        assert!(
            r.prompt.contains(crate::plan::v2::pieces::MODEL_RULE),
            "{}",
            r.prompt
        );
        assert!(
            r.prompt.contains(crate::plan::v2::pieces::TEXT_FIRST_RULE),
            "{}",
            r.prompt
        );
        // Dirova run: test scripts deleted shared records; every step session is told to keep to its own.
        assert!(
            r.prompt.contains(crate::plan::v2::tools::TEST_DATA_RULE),
            "{}",
            r.prompt
        );
    }
    assert_eq!(events(&w, crate::plan::v2::pieces::PLANNED_EVENT).len(), 1);
}

/// Runnable checks (a check in words only gives no pass or fail and is asked for a proof once).
const LETTERED: &str = "# Lettered\n\n- [ ] **1. One**\n  - Check: `cat 1.txt` contains \"done\"\n- [ ] **2. Two**\n  - Check: `cat 2.txt` contains \"done\"\n- [ ] **3. Three**\n  - Goal: write 3.txt\n  - Check: `cat 3.txt` contains \"done\"\n- [ ] **3a. Three a**\n  - Needs: 2, 3\n  - Check: `cat 3a.txt` contains \"done\"\n- [ ] **3b. Three b**\n  - Needs: 3a\n  - Check: `cat 3b.txt` contains \"done\"\n- [ ] **4. Four**\n  - Needs: 3, 3b\n  - Check: `cat 4.txt` contains \"done\"\n";

fn lettered_run(w: &World) {
    agent(w, |step, _, root, t| {
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(t);
    });
    let report = run(w);
    assert_eq!(report.status, "finished");
    assert_eq!(report.done, vec!["1", "2", "3", "3a", "3b", "4"]);
    assert_eq!(
        step_requests(w).len(),
        6,
        "every step got its own agent session"
    );
}

/// Adds the six steps of LETTERED to the world; `nested` hangs 3a and 3b under 3 (what an old import made).
fn lettered_steps(w: &World, nested: bool) {
    let mut three = None;
    for (n, needs) in [
        ("1", vec![]),
        ("2", vec![]),
        ("3", vec![]),
        ("3a", vec!["2", "3"]),
        ("3b", vec!["3a"]),
        ("4", vec!["3", "3b"]),
    ] {
        let s = db::step_add(
            &w.db,
            w.plan,
            &NewStep {
                number: n.into(),
                title: format!("Test step {n}"),
                goal: format!("write {n}.txt"),
                needs: needs.iter().map(|x| x.to_string()).collect(),
                parent_id: if nested && n.starts_with("3") && n != "3" {
                    three
                } else {
                    None
                },
                ..Default::default()
            },
        )
        .unwrap();
        if n == "3" {
            three = Some(s.id);
        }
        db::check_add(
            &w.db,
            w.plan,
            Some(s.id),
            "file",
            &json!({"path": format!("{n}.txt"), "contains": "done"}),
        )
        .unwrap();
    }
}

#[test]
fn v2_lettered_steps_of_an_imported_file_are_worked_in_plan_order_without_a_deadlock() {
    let w = world();
    let p = crate::plan::v2::import::import_v1(&w.db, "proj", "OTHER.md", LETTERED, None).unwrap();
    assert!(
        db::steps(&w.db, p.id)
            .unwrap()
            .iter()
            .all(|s| s.parent_id.is_none())
    );
    // Run the imported plan itself: a world whose plan is the imported one.
    let w2 = World { plan: p.id, ..w };
    lettered_run(&w2);
    assert!(events(&w2, "step_skipped").is_empty());
}

#[test]
fn v2_a_parent_that_its_sub_steps_need_is_worked_first_instead_of_deadlocking() {
    // An old import: 3a and 3b hang under step 3, and 3a needs 3.
    let w = world();
    lettered_steps(&w, true);
    lettered_run(&w);
}

#[test]
fn v2_lettered_steps_without_parent_links_are_worked_in_order() {
    let w = world();
    lettered_steps(&w, false);
    lettered_run(&w);
}

#[test]
fn the_judges_same_cause_answer_names_the_blocker_by_its_number() {
    assert_eq!(super::numbers_in("blocker 8"), vec![8]);
    assert_eq!(super::numbers_in("8"), vec![8]);
    assert!(super::numbers_in("none").is_empty());
}
