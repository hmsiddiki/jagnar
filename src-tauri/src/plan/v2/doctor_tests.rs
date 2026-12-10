//! The doctor (V-9, second half): a diagnosis without evidence is rejected, an approach already tried or diagnosed is
//! refused by code, and the run loop brings the doctor when fresh eyes stop moving, calls it again when its approach
//! stops moving (with every earlier diagnosis), and acts on decisions a-e. A scripted agent works in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{NewStep, Status};
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::PathBuf;

const RUN: &str = "run-doctor-1";
/// The run's model: fresh eyes take one up (opus), the doctor the strongest (fable).
const MODEL: &str = "claude-sonnet-5-5";
const FRESH: &str = "claude-opus-5-5";
const DOCTOR: &str = "claude-fable-5-2";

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

/// A step whose check is "<number>.txt contains `want`".
fn add_step(w: &World, number: &str, want: &str) -> Step {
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
        &json!({"path": format!("{number}.txt"), "contains": want}),
    )
    .unwrap();
    s
}

fn ready(t: &RunTools) -> Result<String, String> {
    t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "the file says done", "proof": "check"}]}))
}

/// The first session and fresh eyes, both stuck: every try writes a wrong text into the same file (the same
/// fingerprint), so the doctor is called. Step 2 is always done at once.
fn stuck(step: &Step, call: &AgentCall, root: &Path, t: &RunTools) {
    let file = root.join(format!("{}.txt", step.number));
    if step.number == "2" {
        std::fs::write(&file, "done\n").unwrap();
        ready(t).unwrap();
        return;
    }
    if call.model == FRESH {
        t.run_tool(
            "approach_name",
            &json!({"approach": "rewrite the file from the step's goal"}),
        )
        .unwrap();
        std::fs::write(&file, "wrong fresh\n").unwrap();
        ready(t).unwrap();
        return;
    }
    if call.turn > 2 {
        t.run_tool(
            "handover_write",
            &json!({"goal_check": "the file says done", "tried_and_failed": "type the file by hand: it never says done", "next_action": "look at the check"}),
        )
        .unwrap();
        return;
    }
    std::fs::write(&file, format!("wrong {}\n", call.turn)).unwrap();
    ready(t).unwrap();
}

/// The scripted agent: handover checks (plan mode) pass; the doctor's sessions (the strongest model) run `doctor`.
fn script(
    w: &World,
    run_id: &'static str,
    doctor: impl Fn(&Step, &AgentCall, &Path, &RunTools) + Send + Sync + 'static,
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
        let t = RunTools::new(db.clone(), &root, run_id, step.id, call.session_id).unwrap();
        if call.model == DOCTOR {
            doctor(&step, call, &root, &t);
        } else {
            stuck(&step, call, &root, &t);
        }
        AgentReply::default()
    });
}

fn run(w: &World, run_id: &str) -> RunReport {
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        run_id,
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

fn events(w: &World, run_id: &str, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, run_id)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn outcomes(w: &World, s: &Step) -> Vec<String> {
    db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect()
}

/// A diagnosis with evidence for a step whose file says "wrong …": `grep` reproduces it, `cat` confirms it.
fn evidenced(number: &str, decision: &str) -> Value {
    json!({
        "reproduce": format!("grep -q done {number}.txt"),
        "narrowed": format!("{number}.txt, its only line"),
        "hypothesis": format!("every session writes the word wrong into {number}.txt, never done"),
        "test": format!("cat {number}.txt"),
        "expect": "wrong",
        "decision": decision,
    })
}

fn with(mut v: Value, more: Value) -> Value {
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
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

// ---------------------------------------------------------------------------------------------------------------
// The tool: evidence or rejection.
// ---------------------------------------------------------------------------------------------------------------

fn called(w: &World, s: &Step) {
    db::timeline_add(
        &w.db,
        w.plan,
        Some(RUN),
        Some(s.id),
        "runner",
        CALLED_EVENT,
        "the doctor",
        &json!({}),
    )
    .unwrap();
}

#[test]
fn v9_a_diagnosis_without_evidence_is_rejected() {
    let w = world();
    let s = add_step(&w, "1", "done");
    std::fs::write(w.root.join("1.txt"), "wrong\n").unwrap();
    let t = RunTools::new(w.db.clone(), &w.root, RUN, s.id, "doc").unwrap();
    // Only the doctor writes a diagnosis.
    let e = t
        .run_tool("diagnosis_write", &evidenced("1", "cannot"))
        .unwrap_err();
    assert!(e.contains("doctor's tool"), "{e}");
    called(&w, &s);
    // Nothing is checked before a diagnosis is taken.
    assert!(diagnosis_due(&w.db, RUN, s.id).unwrap());
    assert!(ready(&t).unwrap_err().contains("diagnosis_write"));

    // No evidence at all.
    let e = t.run_tool("diagnosis_write", &json!({"hypothesis": "the file is wrong", "decision": "approach", "approach": "fix it"})).unwrap_err();
    assert!(
        e.starts_with("Rejected")
            && e.contains("reproduce:")
            && e.contains("narrowed:")
            && e.contains("test and expect"),
        "{e}"
    );
    // A reproduce command that passes does not show the failure.
    let e = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "cannot"),
                json!({"reproduce": "grep -q wrong 1.txt", "reasons": "x"}),
            ),
        )
        .unwrap_err();
    assert!(e.contains("does not show the failure"), "{e}");
    // A test whose output does not show what was expected: the hypothesis is not confirmed.
    let e = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "approach"),
                json!({"expect": "a missing newline", "approach": "write it with printf"}),
            ),
        )
        .unwrap_err();
    assert!(
        e.contains("not confirmed") && e.contains("a missing newline"),
        "{e}"
    );
    // A command outside the grants is not run.
    let e = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "approach"),
                json!({"reproduce": "ssh basevm999 rm -rf /srv/site", "approach": "x y z"}),
            ),
        )
        .unwrap_err();
    assert!(
        e.contains("cannot run") && e.contains("ssh basevm999"),
        "{e}"
    );
    // Every rejection is in the timeline; still nothing taken.
    assert_eq!(events(&w, RUN, REJECTED_EVENT).len(), 4);
    assert!(diagnosis_due(&w.db, RUN, s.id).unwrap());

    // With the evidence: taken, the outputs kept.
    let ok = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "approach"),
                json!({"approach": "write the exact word the check wants"}),
            ),
        )
        .unwrap();
    assert!(ok.contains("Diagnosis taken"), "{ok}");
    assert!(!diagnosis_due(&w.db, RUN, s.id).unwrap());
    let (_, d) = newest(&w.db, RUN, s.id).unwrap().unwrap();
    assert!(
        d.confirmed && d.test_output.contains("wrong") && d.session_id == "doc",
        "{d:?}"
    );
    let taken = events(&w, RUN, DIAGNOSIS_EVENT);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].actor, "doctor");
    ready(&t).unwrap();
}

#[test]
fn only_cannot_may_stand_on_an_unconfirmed_hypothesis() {
    let w = world();
    let s = add_step(&w, "1", "done");
    std::fs::write(w.root.join("1.txt"), "wrong\n").unwrap();
    called(&w, &s);
    let t = RunTools::new(w.db.clone(), &w.root, RUN, s.id, "doc").unwrap();
    let unconfirmed =
        json!({"expect": "something else", "reasons": "the check wants a word the brief forbids"});
    let e = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "owner"),
                with(unconfirmed.clone(), json!({"question": "Which word?"})),
            ),
        )
        .unwrap_err();
    assert!(e.contains("not confirmed"), "{e}");
    t.run_tool(
        "diagnosis_write",
        &with(evidenced("1", "cannot"), unconfirmed),
    )
    .unwrap();
    let (_, d) = newest(&w.db, RUN, s.id).unwrap().unwrap();
    assert!(!d.confirmed && d.decision == "cannot");
    assert!(d.summary().contains("not confirmed"), "{}", d.summary());
}

#[test]
fn an_approach_already_tried_or_diagnosed_is_refused_by_code() {
    let w = world();
    let s = add_step(&w, "1", "done");
    std::fs::write(w.root.join("1.txt"), "wrong\n").unwrap();
    let a = db::attempt_start(&w.db, s.id, RUN, MODEL, "s0", "copy it from README.txt", 0).unwrap();
    let v = super::super::run::Verdict {
        ok: false,
        stage: Some("checks"),
        failures: vec![
            "check 1 (1.txt contains \"done\") failed:\n1.txt does not contain \"done\"".into(),
        ],
        evidence: vec![],
    };
    let j = loopguard::judge(&w.db, RUN, &s, &a, &v, &[], 0).unwrap();
    db::attempt_finish(&w.db, a.id, "not_yet", 0, &j.fingerprint, 0.0).unwrap();
    called(&w, &s);
    let t = RunTools::new(w.db.clone(), &w.root, RUN, s.id, "doc").unwrap();
    let e = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "approach"),
                json!({"approach": "copy 1.txt from README.txt again"}),
            ),
        )
        .unwrap_err();
    assert!(
        e.contains("already in the tried list") && e.contains("copy it from README.txt"),
        "{e}"
    );
    t.run_tool(
        "diagnosis_write",
        &with(
            evidenced("1", "approach"),
            json!({"approach": "generate the file with a script"}),
        ),
    )
    .unwrap();
    // A later doctor sees that diagnosis: the same idea is not handed out twice.
    called(&w, &s);
    let e = t
        .run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "approach"),
                json!({"approach": "generate the file with a small script"}),
            ),
        )
        .unwrap_err();
    assert!(e.contains("an earlier diagnosis already gave"), "{e}");
}

#[test]
fn decisions_are_checked_for_what_they_need() {
    let (_, m) = parse(&with(
        evidenced("1", "split"),
        json!({"sub_steps": [{"title": "only one", "checks": [{"kind": "file", "spec": {"path": "a"}}]}]}),
    ));
    assert!(
        m.iter().any(|p| p.contains("two or more sub-steps")),
        "{m:?}"
    );
    let (_, m) = parse(&with(
        evidenced("1", "split"),
        json!({"sub_steps": [{"title": "a"}, {"title": "b", "checks": [{"kind": "words", "spec": {}}]}, {"title": "c", "checks": [{"kind": "command", "spec": {}}]}]}),
    ));
    assert!(
        m.iter().any(|p| p.contains("sub_steps[0]: its own checks")),
        "{m:?}"
    );
    assert!(
        m.iter().any(|p| p.contains("sub_steps[1]: a check's kind")),
        "{m:?}"
    );
    assert!(
        m.iter()
            .any(|p| p.contains("sub_steps[2]: a command check needs its command")),
        "{m:?}"
    );
    let (_, m) = parse(&evidenced("1", "check_wrong"));
    assert!(
        m.iter().any(|p| p.contains("check_id")) && m.iter().any(|p| p.contains("check_why")),
        "{m:?}"
    );
    let (_, m) = parse(&evidenced("1", "owner"));
    assert!(
        m.iter().any(|p| p.contains("question and reasons")),
        "{m:?}"
    );
    let (_, m) = parse(&evidenced("1", "guess"));
    assert!(
        m.iter()
            .any(|p| p.contains("decision: one of approach, split, check_wrong, owner, cannot")),
        "{m:?}"
    );
    let (_, m) = parse(&with(evidenced("1", "approach"), json!({"approach": "x"})));
    assert!(m.is_empty(), "{m:?}");
}

#[test]
fn the_doctor_takes_the_strongest_model() {
    let cc = crate::plan::turn::TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    assert_eq!(strongest_model(&cc, "claude-haiku-5-5"), DOCTOR);
    let other = crate::plan::turn::TurnSetup {
        provider: "codex".into(),
        ..Default::default()
    };
    assert_eq!(strongest_model(&other, "gpt-x"), "gpt-x");
}

// ---------------------------------------------------------------------------------------------------------------
// The run loop.
// ---------------------------------------------------------------------------------------------------------------

/// V-9: fresh eyes stop moving, so the doctor (the strongest model, a new session) takes over. Its first diagnosis has
/// no evidence and is rejected; nothing is checked until one is taken; its evidenced approach then finishes the step.
#[test]
fn v9_fresh_eyes_that_stop_moving_bring_the_doctor_whose_evidenced_approach_finishes_the_step() {
    let w = world();
    let s = add_step(&w, "1", "done");
    script(&w, RUN, |_, call, root, t| match call.turn {
        1 => {
            assert!(call.prompt.contains(PROMPT_MARK), "{}", call.prompt);
            assert!(ready(t).unwrap_err().contains("diagnosis_write"));
            t.run_tool("diagnosis_write", &json!({"hypothesis": "the file is wrong", "decision": "approach", "approach": "fix it"})).unwrap_err();
        }
        _ => {
            assert!(
                call.prompt.contains("rejected your diagnosis")
                    && call.prompt.contains("reproduce:"),
                "{}",
                call.prompt
            );
            let d = with(
                evidenced("1", "approach"),
                json!({"approach": "write the exact word the check wants"}),
            );
            t.run_tool("diagnosis_write", &d).unwrap();
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t).unwrap();
        }
    });
    let report = run(&w, RUN);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(
        outcomes(&w, &s),
        vec![
            "not_yet",
            "not_yet",
            "handed_over",
            "not_yet",
            "no_diagnosis",
            "done"
        ]
    );
    let a = db::attempts(&w.db, s.id).unwrap();
    assert_eq!(a[3].model, FRESH);
    assert_eq!(a[5].model, DOCTOR, "the doctor is the strongest model");
    assert_eq!(a[4].session_id, a[5].session_id);
    assert_ne!(a[4].session_id, a[3].session_id, "a new session");
    assert_eq!(a[5].approach, "write the exact word the check wants");
    assert!(
        w.env.stopped().contains(&a[3].session_id),
        "the stuck session was closed"
    );

    let called = events(&w, RUN, CALLED_EVENT);
    assert_eq!(called.len(), 1);
    assert!(
        called[0]
            .reason
            .contains("fresh eyes also stopped moving: the same failure as try 1"),
        "{}",
        called[0].reason
    );
    assert_eq!(events(&w, RUN, REJECTED_EVENT).len(), 1);
    assert_eq!(events(&w, RUN, "diagnosis_asked").len(), 1);
    let taken = events(&w, RUN, DIAGNOSIS_EVENT);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].data["confirmed"], json!(true));
    // Nothing was checked between the doctor's call and its diagnosis.
    let (from, to) = (called[0].id, taken[0].id);
    assert!(
        events(&w, RUN, "not_yet")
            .iter()
            .all(|e| e.id < from || e.id > to)
    );

    // The doctor read the timeline, every attempt, the last failures, the diff, the earlier diagnoses and the tried list.
    let doc = w
        .env
        .requests()
        .into_iter()
        .find(|r| r.model == DOCTOR)
        .unwrap();
    assert_eq!(doc.session_id, None);
    in_order(
        &doc.prompt,
        &[
            "You are the doctor for step 1",
            "## Brief: goal\nFiles that say done",
            "## The step's timeline (every run)",
            "fresh_eyes",
            "## Every attempt\n- try 1 (run run-doctor-1, claude-sonnet-5-5",
            "approach \"rewrite the file from the step's goal\": not_yet",
            "## The last failures\n- check",
            "1.txt does not contain \"done\"",
            "## The diff since the step started\n- ",
            "1.txt",
            "## Earlier diagnoses (do not give the same idea again)\n(none: this is the first diagnosis)",
            "## Approaches already tried, and why each failed\n- rewrite the file from the step's goal",
            "type the file by hand",
            "1. Reproduce",
            "A diagnosis without evidence is rejected",
        ],
    );
}

/// Live on Windows 2026-12-10: the owner's run went sonnet → opus → fable on one stuck step although the run window's
/// "A step that keeps failing moves to a stronger model" was off (runner v2 never read it). Off: fresh eyes and the
/// doctor are new sessions on the step's own model; nothing climbs.
#[test]
fn with_stronger_models_off_fresh_eyes_and_the_doctor_keep_the_steps_model() {
    let w = world();
    let s = add_step(&w, "1", "done");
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
        let file = root.join("1.txt");
        if call.prompt.contains(PROMPT_MARK) {
            t.run_tool(
                "diagnosis_write",
                &with(
                    evidenced("1", "approach"),
                    json!({"approach": "write the exact word the check wants"}),
                ),
            )
            .unwrap();
            std::fs::write(&file, "done\n").unwrap();
        } else if call.turn > 2 {
            t.run_tool(
                "handover_write",
                &json!({"goal_check": "the file says done", "tried_and_failed": "type the file by hand: it never says done", "next_action": "look at the check"}),
            )
            .unwrap();
            return AgentReply::default();
        } else {
            let _ = t.run_tool(
                "approach_name",
                &json!({"approach": "rewrite the file from the step's goal"}),
            );
            std::fs::write(&file, format!("wrong {}\n", call.turn)).unwrap();
            // Fresh eyes whose approach is refused are told so; the runner brings the doctor then.
            let _ = ready(&t);
            return AgentReply::default();
        }
        ready(&t).unwrap();
        AgentReply::default()
    });
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        MODEL,
    );
    cfg.stronger_on_fail = false;
    let report = run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(report.status, "finished", "{report:?}");
    let called = events(&w, RUN, CALLED_EVENT);
    assert_eq!(called.len(), 1, "the doctor was still called");
    assert_eq!(called[0].data["model"], json!(MODEL));
    let a = db::attempts(&w.db, s.id).unwrap();
    assert!(a.len() > 3, "{a:?}");
    assert!(
        a.iter().all(|x| x.model == MODEL),
        "{:?}",
        a.iter().map(|x| x.model.as_str()).collect::<Vec<_>>()
    );
    assert!(
        w.env
            .requests()
            .iter()
            .filter(|r| r.model != "")
            .all(|r| r.model == MODEL || r.model.contains("haiku")),
        "no session climbed: {:?}",
        w.env
            .requests()
            .iter()
            .map(|r| r.model.clone())
            .collect::<Vec<_>>()
    );
}

/// The doctor is called again when its approach stops moving, in a new session that sees every earlier diagnosis and
/// cannot hand out the same idea twice; deciding "cannot be done" sets the step aside with the diagnosis while the run
/// goes on. Nothing counted.
#[test]
fn v9_the_doctor_is_called_again_and_sees_every_earlier_diagnosis() {
    let w = world();
    let s1 = add_step(&w, "1", "done");
    let s2 = add_step(&w, "2", "done");
    script(&w, RUN, |_, call, root, t| {
        if call.prompt.contains("(none: this is the first diagnosis)") {
            t.run_tool(
                "diagnosis_write",
                &with(
                    evidenced("1", "approach"),
                    json!({"approach": "write the exact word the check wants"}),
                ),
            )
            .unwrap();
            // The approach does not work: the same failure again.
            std::fs::write(root.join("1.txt"), "wrong doctor\n").unwrap();
            ready(t).unwrap();
            return;
        }
        assert!(
            call.prompt.contains("the doctor's approach stopped moving"),
            "{}",
            call.prompt
        );
        in_order(
            call.prompt,
            &[
                "## Earlier diagnoses",
                "- Hypothesis: every session writes the word wrong into 1.txt",
                "Decided: a new approach: write the exact word the check wants",
            ],
        );
        let e = t
            .run_tool(
                "diagnosis_write",
                &with(
                    evidenced("1", "approach"),
                    json!({"approach": "write the exact word the check wants, again"}),
                ),
            )
            .unwrap_err();
        assert!(
            e.contains("Rejected") && e.contains("write the exact word the check wants"),
            "{e}"
        );
        t.run_tool(
            "diagnosis_write",
            &with(
                evidenced("1", "cannot"),
                json!({"reasons": "the file is rewritten by a tool outside the plan"}),
            ),
        )
        .unwrap();
    });
    let report = run(&w, RUN);

    let called = events(&w, RUN, CALLED_EVENT);
    assert_eq!(called.len(), 2);
    assert_eq!(called[1].data["earlier"], json!(1));
    assert!(
        called[1].reason.contains("with every earlier diagnosis"),
        "{}",
        called[1].reason
    );
    let doctor_sessions: Vec<String> = db::attempts(&w.db, s1.id)
        .unwrap()
        .into_iter()
        .filter(|a| a.model == DOCTOR)
        .map(|a| a.session_id)
        .collect();
    assert_eq!(doctor_sessions.len(), 2);
    assert_ne!(
        doctor_sessions[0], doctor_sessions[1],
        "the doctor again is a new session"
    );
    assert_eq!(db::step_get(&w.db, s1.id).unwrap().status, Status::SetAside);
    let why = &report.set_aside[0].1;
    assert!(
        why.contains(
            "cannot be done in this plan: the file is rewritten by a tool outside the plan"
        ),
        "{why}"
    );
    assert!(
        why.contains("The doctor's diagnosis: every session writes the word wrong"),
        "{why}"
    );
    assert_eq!(events(&w, RUN, "doctor_decided").len(), 1);
    // The run went on.
    assert_eq!(db::step_get(&w.db, s2.id).unwrap().status, Status::Done);
    assert_eq!(report.done, vec!["2"]);
}

/// (b) A split goes through a plan change: proposed with its card, the step set aside, nothing in the plan changed
/// until the owner confirms; then the sub-steps run with their own checks and the parent is done when they are.
#[test]
fn v9_the_doctors_split_is_a_plan_change_that_waits_for_the_owners_confirm() {
    let w = world();
    let s = add_step(&w, "1", "done");
    script(&w, RUN, |_, _, _, t| {
        let split = json!({"sub_steps": [
            {"title": "Write the first half", "goal": "1a.txt says done", "checks": [{"kind": "file", "spec": {"path": "1a.txt", "contains": "done"}}]},
            {"title": "Write the second half", "checks": [{"kind": "command", "spec": {"command": "grep -q done 1b.txt"}}]},
        ]});
        t.run_tool("diagnosis_write", &with(evidenced("1", "split"), split))
            .unwrap();
    });
    let report = run(&w, RUN);

    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    assert_eq!(
        db::steps(&w.db, w.plan).unwrap().len(),
        1,
        "no sub-step before the owner confirms"
    );
    let pending = change::pending(&w.db, w.plan).unwrap();
    assert_eq!(pending.len(), 1);
    let c = &pending[0];
    assert_eq!(
        (c.proposed_by.as_str(), c.step_id, c.status.as_str()),
        ("doctor", Some(s.id), "proposed")
    );
    in_order(
        &c.card,
        &[
            "Split step 1 (Write 1.txt) into 2 sub-steps",
            "- 1a Write the first half: 1a.txt says done (done when 1a.txt contains \"done\")",
            "- 1b Write the second half (done when `grep -q done 1b.txt` passes)",
        ],
    );
    assert!(
        c.why.contains("every session writes the word wrong"),
        "{}",
        c.why
    );
    assert!(
        report.set_aside[0].1.contains("waits for your confirm")
            && report.set_aside[0].1.contains("Split step 1"),
        "{:?}",
        report.set_aside
    );
    assert_eq!(events(&w, RUN, "plan_change_proposed").len(), 1);
    assert_eq!(outcomes(&w, &s).last().unwrap(), "diagnosed");
    // The same path as a change asked in chat (step 21): the step waits for it and its card is one Inbox item.
    assert!(
        events(&w, RUN, change::PAUSED_EVENT)[0]
            .reason
            .contains("pauses step 1")
    );
    let items: Vec<_> = w
        .env
        .inbox()
        .into_iter()
        .filter(|i| i.key.as_deref() == Some(change::key(c.id).as_str()))
        .collect();
    assert_eq!(items.len(), 1);
    assert!(
        items[0].title.contains("the doctor's") && items[0].text.contains("Split step 1"),
        "{:?}",
        items[0]
    );

    // The owner confirms (step 21 puts the card in front of the owner; the apply path is this).
    let done = change::apply(&w.db, c.id, None).unwrap();
    assert_eq!(
        done,
        vec![
            "added sub-step 1a Write the first half",
            "added sub-step 1b Write the second half",
            "step 1 reopened"
        ]
    );
    assert!(
        change::apply(&w.db, c.id, None).unwrap().is_empty(),
        "applied once"
    );
    let all = db::steps(&w.db, w.plan).unwrap();
    let numbers: Vec<&str> = all.iter().map(|s| s.number.as_str()).collect();
    assert_eq!(numbers, vec!["1", "1a", "1b"]);
    assert!(all[1..].iter().all(|x| x.parent_id == Some(s.id)));
    assert_eq!(
        db::checks(&w.db, w.plan, Some(all[2].id)).unwrap()[0].spec["command"],
        "grep -q done 1b.txt"
    );
    assert_eq!(all[0].status, Status::Open);

    // The next run works the sub-steps, then the parent's own check decides.
    const RUN2: &str = "run-doctor-2";
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        // The run's read-only questions (the claims audit, the retro at its end) get no answer here.
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = RunTools::new(db.clone(), &root, RUN2, step.id, call.session_id).unwrap();
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        if step.number == "1b" {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
        }
        ready(&t).unwrap();
        AgentReply::default()
    });
    let report = run(&w, RUN2);
    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(report.done, vec!["1a", "1b", "1"]);
}

/// (c) The check itself is wrong: a plan change replaces it on the owner's confirm.
#[test]
fn v9_a_wrong_check_is_a_plan_change_too() {
    let w = world();
    let s = add_step(&w, "1", "donne");
    let wrong = db::checks(&w.db, w.plan, Some(s.id)).unwrap()[0].id;
    script(&w, RUN, move |_, _, _, t| {
        let d = json!({
            "reproduce": "grep -q donne 1.txt",
            "narrowed": "the step's check, its contains text",
            "hypothesis": "the check looks for the misspelt word donne while the goal says done",
            "test": "echo goal: done",
            "expect": "done",
            "decision": "check_wrong",
            "check_id": wrong,
            "check_why": "it looks for donne; the step's goal says done",
            "replace": {"kind": "file", "spec": {"path": "1.txt", "contains": "done"}},
        });
        t.run_tool("diagnosis_write", &d).unwrap();
    });
    let report = run(&w, RUN);

    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    let c = change::pending_for(&w.db, s.id).unwrap().unwrap();
    assert!(
        c.card
            .starts_with("Step 1: replace the check \"file `1.txt`"),
        "{}",
        c.card
    );
    assert!(
        c.card.contains("with \"1.txt contains \"done\"\""),
        "{}",
        c.card
    );
    assert!(
        report.set_aside[0].1.contains("plan change"),
        "{:?}",
        report.set_aside
    );
    // The check is unchanged until the owner confirms.
    assert_eq!(db::checks(&w.db, w.plan, Some(s.id)).unwrap()[0].id, wrong);
    change::apply(&w.db, c.id, None).unwrap();
    let now = db::checks(&w.db, w.plan, Some(s.id)).unwrap();
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].spec["contains"], "done");
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
}

/// (d) Only the owner can unblock it: one typed `stuck` question with what was tried and the doctor's reasons.
#[test]
fn v9_only_the_owner_can_unblock_it_a_stuck_question() {
    let w = world();
    let s = add_step(&w, "1", "done");
    script(&w, RUN, |_, _, _, t| {
        let d = with(
            evidenced("1", "owner"),
            json!({"question": "May the run write 1.txt on the live site?", "reasons": "the file is served from the live site, outside the plan's world"}),
        );
        t.run_tool("diagnosis_write", &d).unwrap();
    });
    let report = run(&w, RUN);

    let open = db::blockers_open(&w.db, w.plan).unwrap();
    assert_eq!(open.len(), 1);
    let b = &open[0];
    assert_eq!((b.kind.as_str(), b.step_id), ("stuck", Some(s.id)));
    assert_eq!(b.need, "May the run write 1.txt on the live site?");
    assert!(
        b.tried.contains("rewrite the file from the step's goal")
            && b.tried
                .contains("The doctor's diagnosis: every session writes"),
        "{}",
        b.tried
    );
    assert!(b.tried.contains("outside the plan's world"), "{}", b.tried);
    assert_eq!(
        b.answers,
        STUCK_ANSWERS
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    assert!(
        report.set_aside[0].1.starts_with("needs you"),
        "{:?}",
        report.set_aside
    );
}

/// A doctor that gives no diagnosis it can back with evidence: told once, then a turn with no new rejection ends the
/// step there (with the reason), not a count.
#[test]
fn v9_a_doctor_with_no_evidenced_diagnosis_ends_the_step_there() {
    let w = world();
    let s = add_step(&w, "1", "done");
    script(&w, RUN, |_, call, _, t| {
        if call.turn == 1 {
            return;
        }
        // The same diagnosis that reproduces nothing, twice.
        let d = with(
            evidenced("1", "cannot"),
            json!({"reproduce": "cat README.txt", "reasons": "unclear"}),
        );
        assert!(
            t.run_tool("diagnosis_write", &d)
                .unwrap_err()
                .contains("does not show the failure")
        );
    });
    let report = run(&w, RUN);

    let o = outcomes(&w, &s);
    assert_eq!(
        &o[o.len() - 3..],
        &["no_diagnosis", "no_diagnosis", "no_diagnosis"]
    );
    assert_eq!(events(&w, RUN, "diagnosis_asked").len(), 2);
    let ended = events(&w, RUN, "doctor_ended");
    assert_eq!(ended.len(), 1);
    assert!(
        ended[0].reason.contains("does not show the failure"),
        "{}",
        ended[0].reason
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    assert!(
        report.set_aside[0]
            .1
            .contains("no diagnosis it could back with evidence"),
        "{:?}",
        report.set_aside
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The plan change record.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn sub_step_numbers_skip_the_taken_ones_and_a_declined_change_changes_nothing() {
    let w = world();
    let s = add_step(&w, "4", "done");
    db::step_add_after(
        &w.db,
        w.plan,
        s.id,
        &NewStep {
            number: "4a".into(),
            title: "old".into(),
            parent_id: Some(s.id),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(change::sub_numbers(&w.db, &s, 2).unwrap(), vec!["4b", "4c"]);
    let split = Change::Split {
        sub_steps: vec![
            SubStep {
                title: "x".into(),
                checks: vec![NewCheck {
                    kind: "file".into(),
                    spec: json!({"path": "x"}),
                }],
                ..Default::default()
            },
            SubStep {
                title: "y".into(),
                checks: vec![NewCheck {
                    kind: "file".into(),
                    spec: json!({"path": "y"}),
                }],
                ..Default::default()
            },
        ],
    };
    let c = change::propose(&w.db, &s, Some(RUN), "doctor", "why", split).unwrap();
    assert!(
        c.card.contains("- 4b x") && c.card.contains("- 4c y"),
        "{}",
        c.card
    );
    change::decline(&w.db, c.id, Some(RUN)).unwrap();
    assert_eq!(change::get(&w.db, c.id).unwrap().status, "declined");
    assert!(change::apply(&w.db, c.id, None).unwrap().is_empty());
    assert_eq!(db::steps(&w.db, w.plan).unwrap().len(), 2);
    assert!(change::pending(&w.db, w.plan).unwrap().is_empty());
}
