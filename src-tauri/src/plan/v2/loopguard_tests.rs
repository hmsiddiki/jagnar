//! The loop guard: fingerprints, progress, the tried list and its code comparison, and the run loop that brings fresh
//! eyes when a step stops moving (V-9, first half), with a scripted agent in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{NewStep, Status};
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::{Path, PathBuf};

const RUN: &str = "run-loopguard-1";
const MODEL: &str = "claude-opus-5-5";

fn verdict(stage: &'static str, failures: &[&str]) -> Verdict {
    Verdict {
        ok: false,
        stage: Some(stage),
        failures: failures.iter().map(|f| f.to_string()).collect(),
        evidence: vec![],
    }
}

fn changed(paths: &[&str]) -> Vec<Changed> {
    paths
        .iter()
        .map(|p| Changed {
            path: p.to_string(),
            kind: "modified".into(),
            diff: String::new(),
        })
        .collect()
}

fn seen_of(f: &Failure, try_no: i64, passing: i64) -> Seen {
    Seen {
        attempt_id: try_no,
        try_no,
        fingerprint: f.fingerprint(),
        key: f.key(),
        stage: f.stage.clone(),
        first_error: f.first_error.clone(),
        passing,
    }
}

#[test]
fn the_first_error_line_is_normalised() {
    assert_eq!(
        normalise(
            "thread 'main' panicked at src/lib.rs:42:9:   took 0.52s at 0x7ffee1c0 in /var/folders/xy/T/.tmpAb12/a.rs"
        ),
        "thread 'main' panicked at src/lib.rs:_: took <time> at <hex> in <temp>"
    );
    assert_eq!(
        normalise("error[E0308]: mismatched types"),
        "error[E0308]: mismatched types"
    );
    assert_eq!(
        normalise("ran 12 tests in 340ms, 2 failed"),
        "ran 12 tests in <time>, 2 failed"
    );
}

#[test]
fn a_failure_is_its_checks_its_first_error_and_the_files_touched() {
    let v = verdict(
        "checks",
        &[
            "check 4 (cargo test) failed, 12 tests ran, 2 failed:\nrunning 12 tests\ntest a ... ok\nthread 'a' panicked at src/a.rs:3:5\nmore",
            "check 5 (1.txt contains \"done\") failed:\n1.txt does not contain \"done\"",
        ],
    );
    let f = Failure::of(&v, &changed(&["src/b.rs", "src/a.rs", "src/a.rs"]));
    assert_eq!(
        f.checks,
        vec![
            "check 4 (cargo test) failed",
            "check 5 (1.txt contains \"done\") failed"
        ]
    );
    assert_eq!(f.first_error, "thread 'a' panicked at src/a.rs:_");
    assert_eq!(f.files, vec!["src/a.rs", "src/b.rs"]);
    // The test counts and the line numbers do not change the fingerprint; the files touched do.
    let again = Failure::of(
        &verdict(
            "checks",
            &[
                "check 4 (cargo test) failed, 13 tests ran, 1 failed:\nrunning 13 tests\nthread 'a' panicked at src/a.rs:9:1",
                "check 5 (1.txt contains \"done\") failed:\n1.txt does not contain \"done\"",
            ],
        ),
        &changed(&["src/a.rs", "src/b.rs"]),
    );
    assert_eq!(again.fingerprint(), f.fingerprint());
    let other_files = Failure::of(&v, &changed(&["src/c.rs"]));
    assert_ne!(other_files.fingerprint(), f.fingerprint());
    assert_eq!(other_files.key(), f.key());
    // Another stage: the stage is the name, its first line the error.
    let s = Failure::of(
        &verdict(
            "static",
            &[
                "static check: src/a.rs: unused variable `x`",
                "static check: more",
            ],
        ),
        &[],
    );
    assert_eq!(s.checks, vec!["static"]);
    assert_eq!(s.first_error, "static check: src/a.rs: unused variable `x`");
    // A check with no output: its own line.
    let bare = Failure::of(
        &verdict("checks", &["check 1 (page /shop shows Cart) failed:\n"]),
        &[],
    );
    assert_eq!(bare.first_error, "check 1 (page /shop shows Cart) failed");
}

#[test]
fn progress_is_measured_by_checks_passing_and_failures_by_fingerprint() {
    let a = Failure {
        stage: "checks".into(),
        checks: vec!["check 1".into()],
        first_error: "x is 1".into(),
        files: vec!["a.rs".into()],
    };
    // The first failed try goes back to the same session.
    assert!(compare(&a, 1, 3, &[]).0);
    let earlier = vec![seen_of(&a, 1, 1)];
    // 1/3 → 2/3 is progress, whatever the failure.
    let (moving, why) = compare(&a, 2, 3, &earlier);
    assert!(moving && why.contains("1/3 → 2/3"), "{why}");
    // The same fingerprint again: going in circles.
    let (moving, why) = compare(&a, 1, 3, &earlier);
    assert!(!moving && why.contains("same failure as try 1"), "{why}");
    // Fewer checks pass: no progress.
    let b = Failure {
        first_error: "y is 2".into(),
        ..a.clone()
    };
    let (moving, why) = compare(&b, 0, 3, &earlier);
    assert!(
        !moving && why.contains("fewer checks pass: 1/3 → 0/3"),
        "{why}"
    );
    // The same count and the same failures (other files touched, or none): no progress.
    let c = Failure {
        files: vec![],
        ..a.clone()
    };
    let (moving, why) = compare(&c, 1, 3, &earlier);
    assert!(!moving && why.starts_with("no progress"), "{why}");
    // The failure changed: it moves.
    let (moving, why) = compare(&b, 1, 3, &earlier);
    assert!(
        moving && why.contains("the failure changed (y is 2)"),
        "{why}"
    );
    // A fingerprint seen any time before counts, not only the last one.
    let earlier = vec![seen_of(&a, 1, 1), seen_of(&b, 2, 1)];
    assert!(compare(&a, 1, 3, &earlier).1.contains("try 1"));
}

#[test]
fn no_count_stops_a_step_that_keeps_moving() {
    let mut earlier = Vec::new();
    for n in 0..200 {
        let f = Failure {
            stage: "checks".into(),
            checks: vec!["check 1".into()],
            first_error: format!("case {n} wrong"),
            files: vec![],
        };
        let (moving, why) = compare(&f, 0, 1, &earlier);
        assert!(moving, "try {n}: {why}");
        earlier.push(seen_of(&f, n + 1, 0));
    }
}

#[test]
fn a_repeated_approach_is_found_by_code() {
    let tried = "write 1.txt by hand: the editor kept a typo";
    assert!(same_approach("write 1.txt by hand again", tried));
    assert!(same_approach("Write 1.TXT by hand, a different way", tried));
    assert!(same_approach(
        "writing 1.txt by hand",
        "write 1.txt by hand"
    ));
    assert!(same_approach(
        "retry the migration with the fixed column types",
        "the migration with fixed column types - it failed on the index"
    ));
    assert!(!same_approach(
        "generate 1.txt with a script from the check's expected text",
        tried
    ));
    assert!(!same_approach(
        "read the check's code first, then fix the parser",
        "patch the test to pass"
    ));
    assert!(!same_approach("", tried));
    assert_eq!(
        approach_part("bump the timeout because CI is slow"),
        "bump the timeout"
    );
    assert_eq!(approach_part(": only a reason"), ": only a reason");
}

#[test]
fn fresh_eyes_take_one_model_up_when_the_agent_has_one() {
    let cc = TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    assert_eq!(stronger_model(&cc, "claude-opus-5-5"), "claude-fable-5-2");
    assert_eq!(stronger_model(&cc, "claude-haiku-5-5"), "claude-sonnet-5-5");
    assert_eq!(stronger_model(&cc, "claude-fable-5-2"), "claude-fable-5-2");
    assert_eq!(stronger_model(&cc, "test-model"), "test-model");
    let other = TurnSetup {
        provider: "codex".into(),
        ..Default::default()
    };
    assert_eq!(stronger_model(&other, "claude-opus-5-5"), "claude-opus-5-5");
}

// ---------------------------------------------------------------------------------------------------------------
// The tool and the tried list.
// ---------------------------------------------------------------------------------------------------------------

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
    db::plan_set_brief(
        &db,
        plan,
        &db::Brief {
            goal: "Files that say done".into(),
            ..Default::default()
        },
    )
    .unwrap();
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
            title: format!("Write {number}.txt"),
            goal: format!("{number}.txt says done"),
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

fn fail_once(w: &World, s: &Step, approach: &str, error: &str) {
    let a = db::attempt_start(&w.db, s.id, RUN, MODEL, "s0", approach, 0).unwrap();
    let v = verdict(
        "checks",
        &[&format!(
            "check 1 (1.txt contains \"done\") failed:\n{error}"
        )],
    );
    let j = judge(&w.db, RUN, s, &a, &v, &changed(&["1.txt"]), 0).unwrap();
    db::attempt_finish(&w.db, a.id, "not_yet", 0, &j.fingerprint, 0.0).unwrap();
}

#[test]
fn the_tried_list_holds_named_approaches_and_the_handovers_lines() {
    let w = world();
    let s = add_step(&w, "1");
    fail_once(&w, &s, "", "1.txt does not contain \"done\"");
    fail_once(
        &w,
        &s,
        "copy it from README.txt",
        "1.txt does not contain \"done\" (it says A test project)",
    );
    db::handover_add(&w.db, s.id, "s0", &json!({"goal_check": "g", "next_action": "n", "tried_and_failed": "- write it by hand: typo\n\n* sed in place: wrong file"}))
        .unwrap();
    let t = tried(&w.db, &s).unwrap();
    assert_eq!(t.len(), 2);
    assert!(
        t[0].line()
            .starts_with("checks failed: 1.txt does not contain \"done\" [fingerprint "),
        "{}",
        t[0].line()
    );
    assert!(
        t[1].line()
            .starts_with("approach \"copy it from README.txt\": checks failed:"),
        "{}",
        t[1].line()
    );
    let a = approaches(&w.db, &s).unwrap();
    let names: Vec<&str> = a.iter().map(|(x, _)| x.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "copy it from README.txt",
            "write it by hand: typo",
            "sed in place: wrong file"
        ]
    );
    assert!(a[0].1.contains("it says A test project"), "{:?}", a[0]);
    assert_eq!(
        refusal(&w.db, &s, "copy 1.txt from README.txt again")
            .unwrap()
            .unwrap()
            .0,
        "copy it from README.txt"
    );
    assert_eq!(
        refusal(&w.db, &s, "write it by hand, carefully")
            .unwrap()
            .unwrap()
            .0,
        "write it by hand: typo"
    );
    assert_eq!(
        refusal(&w.db, &s, "generate it with a script").unwrap(),
        None
    );
}

#[test]
fn approach_name_refuses_a_tried_approach_and_step_ready_waits_for_one() {
    let w = world();
    let s = add_step(&w, "1");
    fail_once(
        &w,
        &s,
        "copy it from README.txt",
        "1.txt does not contain \"done\"",
    );
    let t = RunTools::new(w.db.clone(), &w.root, RUN, s.id, "fresh").unwrap();
    // Fresh eyes took over in this run: step_ready waits for an accepted approach.
    db::timeline_add(
        &w.db,
        w.plan,
        Some(RUN),
        Some(s.id),
        "runner",
        FRESH_EYES_EVENT,
        "fresh eyes",
        &json!({}),
    )
    .unwrap();
    assert!(naming_due(&w.db, RUN, s.id).unwrap());
    assert!(
        !naming_due(&w.db, "another-run", s.id).unwrap(),
        "only this run's fresh eyes"
    );
    let ready =
        json!({"summary": "done", "claims": [{"claim": "1.txt says done", "proof": "check 1"}]});
    let e = t.run_tool("step_ready", &ready).unwrap_err();
    assert!(e.contains("approach_name"), "{e}");
    let e = t
        .run_tool(
            "approach_name",
            &json!({"approach": "copy 1.txt from README.txt instead"}),
        )
        .unwrap_err();
    assert!(
        e.contains("Refused")
            && e.contains("copy it from README.txt")
            && e.contains("It failed: checks failed"),
        "{e}"
    );
    assert!(naming_due(&w.db, RUN, s.id).unwrap());
    assert!(t.run_tool("approach_name", &json!({})).is_err());
    let ok = t
        .run_tool(
            "approach_name",
            &json!({"approach": "generate it with a script", "why_new": "no copying"}),
        )
        .unwrap();
    assert!(ok.contains("accepted"), "{ok}");
    assert!(!naming_due(&w.db, RUN, s.id).unwrap());
    t.run_tool("step_ready", &ready).unwrap();
    let ev = db::timeline_of_run(&w.db, RUN).unwrap();
    let r = refusals(&ev);
    assert_eq!(
        r,
        vec![(
            "copy 1.txt from README.txt instead".to_string(),
            "copy it from README.txt".to_string()
        )]
    );
    assert_eq!(named(&ev).as_deref(), Some("generate it with a script"));
}

// ---------------------------------------------------------------------------------------------------------------
// V-9, first half: the run loop.
// ---------------------------------------------------------------------------------------------------------------

/// The scripted world: handover checks (plan mode) pass; `work` is the step's agent.
fn script(
    w: &World,
    work: impl Fn(&Step, &AgentCall, &Path, &RunTools) -> AgentReply + Send + Sync + 'static,
) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                result: Some(r#"{"ok": true}"#.into()),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        work(&step, call, &root, &t)
    });
}

fn run(w: &World) -> RunReport {
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        MODEL,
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

fn ready(t: &RunTools) -> Result<String, String> {
    t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "the file says done", "proof": "check"}]}))
}

fn is_fresh(call: &AgentCall) -> bool {
    call.prompt.contains("with fresh eyes, in a new session")
}

fn in_order(text: &str, parts: &[&str]) {
    let mut at = 0;
    for p in parts {
        let i = text[at..]
            .find(p)
            .unwrap_or_else(|| panic!("{p:?} missing or out of order in:\n{text}"));
        at += i + p.len();
    }
}

/// V-9: the same failure fingerprint again brings fresh eyes (a new session, one model up, from the handover), which
/// must name a new approach; an approach already tried is refused by code.
#[test]
fn v9_the_same_fingerprint_again_brings_fresh_eyes_which_must_name_a_new_approach() {
    let w = world();
    let s = add_step(&w, "1");
    script(&w, |_, call, root, t| {
        if is_fresh(call) {
            // A repeat of the tried approach is refused by the code; a new one is accepted, then the work.
            let e = t
                .run_tool(
                    "approach_name",
                    &json!({"approach": "write 1.txt by hand again"}),
                )
                .unwrap_err();
            assert!(e.contains("Refused"), "{e}");
            t.run_tool(
                "approach_name",
                &json!({"approach": "generate 1.txt from the check's expected text with a script"}),
            )
            .unwrap();
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t).unwrap();
            return AgentReply::default();
        }
        match call.turn {
            1 => std::fs::write(root.join("1.txt"), "wrong\n").unwrap(),
            // The same file, the same failure: the same fingerprint.
            2 => std::fs::write(root.join("1.txt"), "wrong again\n").unwrap(),
            _ => {
                assert!(
                    call.prompt
                        .contains("not moving: the same failure as try 1")
                        && call.prompt.contains("fresh eyes"),
                    "{}",
                    call.prompt
                );
                t.run_tool(
                    "handover_write",
                    &json!({
                        "goal_check": "1.txt says done",
                        "done_so_far": "1.txt exists",
                        "tried_and_failed": "write 1.txt by hand: the text never says done",
                        "next_action": "find what the check wants",
                    }),
                )
                .unwrap();
                return AgentReply::default();
            }
        }
        ready(t).unwrap();
        AgentReply::default()
    });
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    let a = db::attempts(&w.db, s.id).unwrap();
    let outcomes: Vec<&str> = a.iter().map(|x| x.outcome.as_str()).collect();
    assert_eq!(outcomes, vec!["not_yet", "not_yet", "handed_over", "done"]);
    assert_eq!(
        a[0].fingerprint, a[1].fingerprint,
        "the same failure, the same files"
    );
    assert_eq!(
        a[3].approach,
        "generate 1.txt from the check's expected text with a script"
    );
    assert_eq!(
        a[3].model, "claude-fable-5-2",
        "fresh eyes take one model up"
    );
    assert_ne!(a[3].session_id, a[0].session_id);

    let judged = events(&w, PROGRESS_EVENT);
    assert_eq!(judged.len(), 2);
    assert_eq!(judged[0].data["moving"], json!(true));
    assert_eq!(judged[1].data["moving"], json!(false));
    assert!(
        judged[1].reason.contains("same failure as try 1"),
        "{}",
        judged[1].reason
    );
    assert_eq!(events(&w, FRESH_EYES_EVENT).len(), 1);
    assert_eq!(events(&w, REFUSED_EVENT).len(), 1);
    assert_eq!(events(&w, NAMED_EVENT).len(), 1);
    assert!(events(&w, crate::plan::v2::doctor::CALLED_EVENT).is_empty());

    // The stuck session was closed; the new one started with the packet and the tried list, and the rule.
    let reqs: Vec<_> = w
        .env
        .requests()
        .into_iter()
        .filter(|r| r.mode != "plan")
        .collect();
    assert_eq!(reqs.len(), 4);
    assert!(w.env.stopped().contains(&a[0].session_id));
    assert_eq!(reqs[3].session_id, None);
    assert_eq!(reqs[3].model, "claude-fable-5-2");
    in_order(
        &reqs[3].prompt,
        &[
            "stopped moving (the same failure as try 1",
            "## Brief: goal\nFiles that say done",
            "## This step\nStep 1: Write 1.txt",
            "Tried and failed: write 1.txt by hand: the text never says done",
            "Tried and failed (the runner's record):\n- checks failed: 1.txt does not contain \"done\" [fingerprint",
            "Next action: find what the check wants",
            "## Done when",
            "## Approaches already tried, and why each failed\n- write 1.txt by hand: the text never says done",
            "- (failed try) checks failed:",
            "name the approach you will take with approach_name",
            "refuses one the list already holds",
        ],
    );
}

/// No progress (the same count and the same failures after a fix round that changed nothing) brings fresh eyes too.
/// Fresh eyes that never name an approach are told once; nothing is checked meanwhile; then the step is not moving and
/// the doctor takes over (its diagnosis with evidence, then its approach finishes the step).
#[test]
fn v9_no_progress_brings_fresh_eyes_and_nothing_is_checked_before_an_approach_is_named() {
    let w = world();
    let s1 = add_step(&w, "1");
    let s2 = add_step(&w, "2");
    script(&w, |step, call, root, t| {
        if step.number == "2" {
            std::fs::write(root.join("2.txt"), "done\n").unwrap();
            ready(t).unwrap();
            return AgentReply::default();
        }
        if call.prompt.contains(crate::plan::v2::doctor::PROMPT_MARK) {
            let d = json!({
                "reproduce": "grep -q 'an approach' README.txt", "narrowed": "the fresh eyes' turns",
                "hypothesis": "fresh eyes never named an approach, so nothing was checked", "test": "cat README.txt",
                "expect": "test project", "decision": "approach", "approach": "name the approach first, then write the file",
            });
            t.run_tool("diagnosis_write", &d).unwrap();
            ready(t).unwrap();
            return AgentReply::default();
        }
        if is_fresh(call) || call.prompt.contains("name your approach") {
            if call.turn == 1 {
                // Works without naming an approach: step_ready is refused and the runner checks nothing.
                std::fs::write(root.join("1.txt"), "done\n").unwrap();
                assert!(ready(t).unwrap_err().contains("approach_name"));
            } else {
                assert!(
                    call.prompt
                        .contains("name your approach with approach_name"),
                    "{}",
                    call.prompt
                );
            }
            return AgentReply::default();
        }
        match call.turn {
            1 => {
                std::fs::write(root.join("1.txt"), "wrong\n").unwrap();
                ready(t).unwrap();
            }
            // The fix round changes nothing.
            2 => {
                ready(t).unwrap();
            }
            // Asked for its handover: writes none (it is sent back once, then taken with the gap).
            _ => {}
        }
        AgentReply::default()
    });
    let report = run(&w);

    let judged = events(&w, PROGRESS_EVENT);
    assert_eq!(judged.len(), 2, "{judged:?}");
    assert!(
        judged[1]
            .reason
            .contains("no progress: 0/1 checks pass as before"),
        "{}",
        judged[1].reason
    );
    assert_eq!(events(&w, FRESH_EYES_EVENT).len(), 1);
    assert_eq!(events(&w, "handover_sent_back").len(), 1);
    // Fresh eyes wrote the right file but named no approach: never checked.
    let fresh_at = events(&w, FRESH_EYES_EVENT)[0].id;
    let of_step_1 = |name: &str| {
        events(&w, name)
            .into_iter()
            .filter(|e| e.step_id == Some(s1.id))
            .collect::<Vec<_>>()
    };
    let doctor_at = events(&w, crate::plan::v2::doctor::CALLED_EVENT)[0].id;
    assert!(
        of_step_1("verified").iter().all(|e| e.id > doctor_at)
            && of_step_1("not_yet").iter().all(|e| e.id < fresh_at)
    );
    assert_eq!(events(&w, "approach_asked").len(), 1);
    let due = events(&w, crate::plan::v2::doctor::CALLED_EVENT);
    assert_eq!(due.len(), 1);
    assert!(
        due[0].reason.contains("named no approach"),
        "{}",
        due[0].reason
    );
    let outcomes: Vec<String> = db::attempts(&w.db, s1.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(
        outcomes,
        vec![
            "not_yet",
            "not_yet",
            "handed_over",
            "handed_over",
            "no_approach",
            "no_approach",
            "done"
        ]
    );
    assert_eq!(
        db::attempts(&w.db, s1.id).unwrap().last().unwrap().approach,
        "name the approach first, then write the file"
    );
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::Done);
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert_eq!(report.done, vec!["1", "2"]);
}

/// Fresh eyes that stop moving too (their failure is one seen before) bring the doctor; here it finds the step cannot be
/// done in this plan, so the step is set aside with its diagnosis.
#[test]
fn fresh_eyes_that_stop_moving_bring_the_doctor() {
    let w = world();
    let s = add_step(&w, "1");
    script(&w, |_, call, root, t| {
        if call.prompt.contains(crate::plan::v2::doctor::PROMPT_MARK) {
            let d = json!({
                "reproduce": "grep -q done 1.txt", "narrowed": "1.txt", "hypothesis": "every session writes wrong",
                "test": "cat 1.txt", "expect": "wrong", "decision": "cannot", "reasons": "the word is not known to the plan",
            });
            t.run_tool("diagnosis_write", &d).unwrap();
            return AgentReply::default();
        }
        if is_fresh(call) {
            t.run_tool(
                "approach_name",
                &json!({"approach": "rewrite the file from the step's goal"}),
            )
            .unwrap();
        } else if call.turn > 2 {
            t.run_tool(
                "handover_write",
                &json!({"goal_check": "1.txt says done", "next_action": "look at the check"}),
            )
            .unwrap();
            return AgentReply::default();
        }
        // Every session writes the same wrong text into the same file.
        std::fs::write(root.join("1.txt"), format!("wrong {}\n", call.turn)).unwrap();
        ready(t).unwrap();
        AgentReply::default()
    });
    let report = run(&w);

    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    let due = events(&w, crate::plan::v2::doctor::CALLED_EVENT);
    assert_eq!(due.len(), 1);
    assert!(
        due[0]
            .reason
            .contains("fresh eyes also stopped moving: the same failure as try 1"),
        "{}",
        due[0].reason
    );
    assert!(
        report.set_aside[0]
            .1
            .contains("cannot be done in this plan: the word is not known"),
        "{:?}",
        report.set_aside
    );
    let a = db::attempts(&w.db, s.id).unwrap();
    let fresh = &a[a.len() - 2];
    assert_eq!(fresh.approach, "rewrite the file from the step's goal");
    assert_eq!(fresh.outcome, "not_yet");
    assert_eq!(a.last().unwrap().outcome, "diagnosed");
    // The fresh eyes' session was closed when the doctor took over, the doctor's when the step was set aside.
    assert!(w.env.stopped().contains(&fresh.session_id));
    assert!(w.env.stopped().contains(&a.last().unwrap().session_id));
}

/// A step is never stopped by a count: while each try moves (a new failure), it goes back to the same session.
#[test]
fn v9_a_step_that_keeps_moving_is_never_stopped_by_a_count() {
    let w = world();
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "1".into(),
            title: "Make it pass".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"command": "grep -q done 1.txt || { cat 1.txt; exit 1; }"}),
    )
    .unwrap();
    script(&w, |_, call, root, t| {
        let text = if call.turn >= 12 {
            "done\n".to_string()
        } else {
            format!("error: case {} is wrong\n", call.turn)
        };
        std::fs::write(root.join("1.txt"), text).unwrap();
        ready(t).unwrap();
        AgentReply::default()
    });
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    let a = db::attempts(&w.db, s.id).unwrap();
    assert_eq!(a.len(), 12);
    assert!(
        a.iter().all(|x| x.session_id == a[0].session_id),
        "one session throughout"
    );
    assert!(events(&w, FRESH_EYES_EVENT).is_empty());
    assert!(
        events(&w, PROGRESS_EVENT)
            .iter()
            .all(|e| e.data["moving"] == json!(true))
    );
}
