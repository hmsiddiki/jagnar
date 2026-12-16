//! The judge reads a gate before it fails a step (`gate.rs`), with a scripted agent and judge in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{NewStep, Status, Step};
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const RUN: &str = "run-gate-1";

/// One of the lines that failed four steps of the Windows run on 2026-12-16 (a provider's token address), and a
/// password a step really wrote.
const ADDRESS_LINE: &str =
    "'token_url' => 'https://oauth2.googleapis.com/token?v=2',\n'password' => 'Hx7#kd92LmQ',\n";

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

fn add_step(w: &World) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "1".into(),
            title: "Sign-in settings".into(),
            goal: "The sign-in settings file is written".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": "1.txt", "contains": "done"}),
    )
    .unwrap();
    s
}

/// The agent writes `content` into settings.php (`second` on later turns) and says it is ready; the judge answers the
/// gate question with `gate` and every step verdict with done. Answers the gate questions the judge was asked.
fn script(
    w: &World,
    content: &'static str,
    second: &'static str,
    gate: serde_json::Value,
) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            let p = call.prompt;
            let result = if p.contains("Decide from the evidence whether the step is done") {
                json!({"verdict": "decided", "answer": "done", "why": "the work is there"})
                    .to_string()
            } else if p.contains("the failure is in the evidence") {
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
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        let body = if call.turn > 1 { second } else { content };
        std::fs::write(root.join("settings.php"), body).unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        t.run_tool("step_ready", &json!({"summary": "settings written"}))
            .unwrap();
        AgentReply {
            result: Some("The settings file is written.".into()),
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

#[test]
fn a_scan_alarm_the_judge_calls_false_clears_and_the_step_is_done() {
    let w = world();
    let s = add_step(&w);
    let asked = script(
        &w,
        ADDRESS_LINE,
        ADDRESS_LINE,
        json!({"verdict": "decided", "answer": "false alarm",
               "why": "an address and a test fixture's password, no live secret"}),
    );
    let report = run(&w);

    assert_eq!(report.done, vec!["1"], "{report:?}");
    // One try: the judge read the scan's failure (with the lines) and cleared it.
    let tries = db::attempts(&w.db, s.id).unwrap();
    let all: Vec<String> = db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .map(|e| format!("{}: {} {}", e.event, e.reason, e.data))
        .collect();
    assert_eq!(tries.len(), 1, "{all:#?}");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("settings.php:2 reads: 'password' => '"),
        "{}",
        asked[0]
    );
    let ruled = events(&w, RULED_EVENT);
    assert_eq!(ruled.len(), 1);
    assert_eq!(ruled[0].data["cleared"], json!(true));
    assert_eq!(ruled[0].data["stage"], json!("secrets"));
    assert!(
        ruled[0].reason.contains("no live secret"),
        "{}",
        ruled[0].reason
    );
    let note = db::step_get(&w.db, s.id).unwrap().done_note;
    assert!(note.contains("the judge ruled it a false alarm"), "{note}");
}

#[test]
fn a_scan_alarm_the_judge_finds_real_goes_back_with_its_words() {
    let w = world();
    let s = add_step(&w);
    let asked = script(
        &w,
        ADDRESS_LINE,
        "'token_url' => 'https://oauth2.googleapis.com/token?v=2',\n",
        json!({"verdict": "send_back", "what": "read the password from the project's secrets",
               "rests_on": "settings.php:2 holds a real password"}),
    );
    let report = run(&w);

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let outcomes: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    assert!(!asked.lock().unwrap().is_empty());
    assert_eq!(
        events(&w, RULED_EVENT).len(),
        1,
        "one ruling: the second try has no secret"
    );
    let not_yet = events(&w, "not_yet");
    assert_eq!(not_yet[0].data["stage"], json!("secrets"));
    let failures = not_yet[0].data["failures"].to_string();
    assert!(
        failures.contains(
            "the judge read this and finds it real: read the password from the project's secrets"
        ),
        "{failures}"
    );
    assert_eq!(events(&w, RULED_EVENT)[0].data["cleared"], json!(false));
}

#[test]
fn a_real_key_fails_without_the_judge() {
    let w = world();
    let s = add_step(&w);
    let asked = script(
        &w,
        "$aws = 'AKIAIOSFODNN7REALKEY';\n",
        "$aws = getenv('AWS_KEY');\n",
        json!({"verdict": "decided", "answer": "false alarm", "why": "never asked"}),
    );
    let report = run(&w);

    assert_eq!(report.done, vec!["1"], "{report:?}");
    assert_eq!(db::attempts(&w.db, s.id).unwrap().len(), 2);
    assert!(asked.lock().unwrap().is_empty());
    assert!(events(&w, RULED_EVENT).is_empty());
    assert_eq!(events(&w, "not_yet")[0].data["stage"], json!("secrets"));
}
