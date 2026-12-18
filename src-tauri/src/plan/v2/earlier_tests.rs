//! Done steps stay done (`earlier.rs`), with a scripted agent and judge in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::NewStep;
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const RUN: &str = "run-earlier-1";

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
    World {
        _dir: dir,
        root,
        db,
        plan,
        env: FakeEnv::new(),
    }
}

/// A step whose check is "<number>.txt contains done".
fn add_step(w: &World, number: &str) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: format!("Test step {number}"),
            goal: format!("write {number}.txt"),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": format!("{number}.txt"), "contains": "done"}),
    )
    .unwrap();
    s
}

/// The agent writes its step's file; step 2 also breaks 1.txt on its first turn (`break_one`) and puts it right on
/// the next. The judge answers a gate or a run-start question with `gate`, a step verdict and the last verdict with
/// done. Answers the questions the judge was asked about broken done steps.
fn script(w: &World, break_one: bool, gate: serde_json::Value) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            let p = call.prompt;
            let result = if p.contains("Decide from the evidence whether the step is done")
                || p.contains("Every step of the plan is done")
            {
                json!({"verdict": "decided", "answer": "done", "why": "the work is there"})
                    .to_string()
            } else if p.contains("the failure is in the evidence")
                || p.contains("is marked done, but one or more of its own checks fail now")
            {
                seen.lock().unwrap().push(p.to_string());
                gate.to_string()
            } else {
                json!({"claims": []}).to_string()
            };
            return AgentReply {
                result: Some(result),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        if break_one && step.number == "2" {
            let one = if call.turn == 1 { "broken\n" } else { "done\n" };
            std::fs::write(root.join("1.txt"), one).unwrap();
        }
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        t.run_tool("step_ready", &json!({"summary": "file written"}))
            .unwrap();
        AgentReply {
            result: Some("The file is written.".into()),
            ..Default::default()
        }
    });
    asked
}

fn run(w: &World) -> RunReport {
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "claude-opus-5-5",
    );
    run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn all(w: &World) -> Vec<String> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .map(|e| format!("{}: {}", e.event, e.reason))
        .collect()
}

/// A dirova run: a later step broke what an earlier one finished, and every step read done. Step 2 breaks step 1's
/// file: step 2 is not done, it goes back with step 1's failing check, puts it right, and only then is done.
#[test]
fn a_step_that_breaks_a_done_step_goes_back_until_it_is_right() {
    let w = world();
    let _one = add_step(&w, "1");
    let two = add_step(&w, "2");
    let asked = script(
        &w,
        true,
        json!({"verdict": "send_back", "what": "1.txt must say done again",
               "rests_on": "1.txt reads broken"}),
    );
    let report = run(&w);

    assert_eq!(report.done, vec!["1", "2"], "{:#?}", all(&w));
    let outcomes: Vec<String> = db::attempts(&w.db, two.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(outcomes, vec!["not_yet", "done"], "{:#?}", all(&w));
    let not_yet = events(&w, "not_yet");
    assert_eq!(not_yet[0].data["stage"], json!(STAGE));
    let failures = not_yet[0].data["failures"].to_string();
    assert!(
        failures.contains("step 1 (Test step 1)") && failures.contains("This step broke it"),
        "{failures}"
    );
    let broken = events(&w, BROKEN_EVENT);
    assert_eq!(broken.len(), 1);
    assert_eq!(number_of(&w, broken[0].step_id), "2");
    assert_eq!(
        asked.lock().unwrap().len(),
        1,
        "the judge read the failure once"
    );
    assert_eq!(
        std::fs::read_to_string(w.root.join("1.txt")).unwrap(),
        "done\n"
    );
}

/// A step marked done whose check fails when the next run starts (a chat or a hand edit changed it): the judge reads
/// it, and a step really broken is worked again in this run.
#[test]
fn a_done_step_broken_since_is_worked_again() {
    let w = world();
    let one = add_step(&w, "1");
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let mut env = checks::Env::new(&w.root);
    checks::run_all(&w.db, w.plan, Some(one.id), Some("old-run"), &mut env).unwrap();
    db::step_set_status(&w.db, one.id, Status::Done).unwrap();
    std::fs::write(w.root.join("1.txt"), "changed in a chat\n").unwrap();
    let asked = script(
        &w,
        false,
        json!({"verdict": "send_back", "what": "1.txt lost its content", "rests_on": "1.txt"}),
    );
    let report = run(&w);

    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(events(&w, REOPENED_EVENT).len(), 1, "{:#?}", all(&w));
    assert_eq!(report.done, vec!["1"], "{:#?}", all(&w));
    assert_eq!(db::attempts(&w.db, one.id).unwrap().len(), 1);
    assert_eq!(
        std::fs::read_to_string(w.root.join("1.txt")).unwrap(),
        "done\n"
    );
}

/// The judge finds the failure a false alarm (a server the check needs is not up, say): the step stays done, with the
/// judge's reason on the timeline, and nobody works it again.
#[test]
fn a_false_alarm_at_the_start_keeps_the_step_done() {
    let w = world();
    let one = add_step(&w, "1");
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let mut env = checks::Env::new(&w.root);
    checks::run_all(&w.db, w.plan, Some(one.id), Some("old-run"), &mut env).unwrap();
    db::step_set_status(&w.db, one.id, Status::Done).unwrap();
    std::fs::write(w.root.join("1.txt"), "moved\n").unwrap();
    let asked = script(
        &w,
        false,
        json!({"verdict": "decided", "answer": "false alarm", "why": "the plan moved the text on purpose"}),
    );
    run(&w);

    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(events(&w, REOPENED_EVENT).is_empty());
    assert_eq!(db::step_get(&w.db, one.id).unwrap().status, Status::Done);
    assert!(db::attempts(&w.db, one.id).unwrap().is_empty());
    let ruled = events(&w, super::super::gate::RULED_EVENT);
    assert!(
        ruled[0].reason.contains("on purpose"),
        "{}",
        ruled[0].reason
    );
}

fn number_of(w: &World, step_id: Option<i64>) -> String {
    db::step_get(&w.db, step_id.unwrap()).unwrap().number
}
