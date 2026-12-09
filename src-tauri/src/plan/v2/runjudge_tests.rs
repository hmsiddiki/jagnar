//! The plan's judge (step 47): verdicts, one session across steps and runs, notes, rebuilds and the log file.

use super::*;

#[test]
fn verdicts_are_read_and_a_send_back_without_evidence_is_only_a_report_line() {
    let d = parse_verdict(
        r#"{"verdict": "decided", "answer": "WNMP", "why": "the plan says so", "rests_on": "design line"}"#,
    );
    assert!(matches!(d, Some(Verdict::Decided { ref answer, .. }) if answer == "WNMP"));
    let s = parse_verdict(
        r#"{"verdict": "send_back", "what": "fix a.txt", "rests_on": "check 3 failed"}"#,
    );
    assert!(matches!(s, Some(Verdict::SendBack { .. })));
    let r = parse_verdict(r#"{"verdict": "send_back", "what": "names are long"}"#);
    assert_eq!(
        r,
        Some(Verdict::Report {
            line: "names are long".into()
        })
    );
    let a = parse_verdict(
        r#"{"verdict": "ask_owner", "problem": "which fruit", "options": ["mango", "apple"], "recommended": 3}"#,
    );
    assert!(
        matches!(a, Some(Verdict::AskOwner { recommended: 0, ref options, .. }) if options.len() == 2)
    );
    assert_eq!(parse_verdict("looks fine"), None);
}

use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::v2::import;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const PLAN: &str = "# Fruit plan\n\nGoal: small files the owner's answers fill.\n\n## Work\n\n\
- [ ] **1. Two files**\n  - Write `a.txt` holding one.\n  - Validate: file `a.txt` contains \"one\"\n\n\
- [ ] **2. The owner's fruit**\n  - Write `fruit.txt` holding the owner's fruit.\n";

const DECIDED: &str = r#"{"verdict": "decided", "answer": "go on", "why": "the check passed", "rests_on": "check 1"}"#;

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    env: FakeEnv,
    setup: TurnSetup,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = import::import_v1(&db, "p1", "PLAN.md", PLAN, None)
        .unwrap()
        .id;
    let env = FakeEnv::new();
    env.set_agent(|_| AgentReply {
        result: Some(DECIDED.into()),
        ..Default::default()
    });
    World {
        _dir: dir,
        root,
        db,
        plan,
        env,
        setup: TurnSetup {
            provider: "codex".into(),
            ..Default::default()
        },
    }
}

fn judge<'a>(w: &'a World, model: &str) -> Judge<'a> {
    Judge {
        db: &w.db,
        env: &w.env,
        setup: &w.setup,
        plan_id: w.plan,
        model: model.into(),
        root: w.root.clone(),
        log_file: Some(w.root.join(".jagnar/judge-log.txt")),
    }
}

fn step(w: &World, n: &str) -> Step {
    db::steps(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .find(|s| s.number == n)
        .unwrap()
}

#[test]
fn one_session_serves_the_plan_across_steps_and_runs_and_each_case_is_read_once() {
    let w = world();
    let (one, two) = (step(&w, "1"), step(&w, "2"));
    let j = judge(&w, "m-big");
    let a = j
        .ask(
            Some("run-1"),
            Some(&one),
            "step_done",
            "is step 1 done?",
            "check 1 passed",
        )
        .unwrap();
    assert_eq!(a.verdict.kind(), "decided");
    assert_eq!(a.by, "m-big");
    assert!(
        (a.cost - 0.01).abs() < 1e-9,
        "the first turn's cost: {}",
        a.cost
    );
    j.ask(Some("run-1"), Some(&two), "blocked", "which fruit?", "")
        .unwrap();
    // A later run, the same plan: the judge's session goes on.
    let b = j
        .ask(
            Some("run-2"),
            Some(&one),
            "step_done",
            "is step 1 still done?",
            "",
        )
        .unwrap();
    assert!(
        (b.cost - 0.01).abs() < 1e-9,
        "a turn costs its own share: {}",
        b.cost
    );
    let reqs = w.env.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].session_id, None);
    let sid = reqs[1]
        .session_id
        .clone()
        .expect("the second question resumes");
    assert_eq!(reqs[2].session_id.as_deref(), Some(sid.as_str()));
    assert!(reqs[0].prompt.contains("You are the judge of this plan"));
    assert!(reqs[0].prompt.contains("YOUR RECORD"));
    assert!(
        !reqs[1].prompt.contains("YOUR RECORD"),
        "a resumed session is not given the record again"
    );
    assert!(reqs[1].prompt.contains("about step 2"));
    assert!(
        reqs[0].prompt.contains("\nThis step:\n1 Two files"),
        "step 1's case: {}",
        reqs[0].prompt
    );
    assert!(
        reqs[1].prompt.contains("\nThis step:\n2 "),
        "step 2's case: {}",
        reqs[1].prompt
    );
    assert!(
        !reqs[2].prompt.contains("\nThis step:"),
        "step 1's case is not sent twice: {}",
        reqs[2].prompt
    );
    assert!(reqs.iter().all(|r| r.mode == "plan" && r.index_tools));
    assert!(
        w.env.stopped().contains(&sid),
        "the session is let go after each turn"
    );
    let rec = record(&w.db, w.plan).unwrap();
    assert_eq!(rec.session_id, sid);
    assert_eq!(rec.cases, vec![one.id, two.id]);
    let log = log(&w.db, w.plan).unwrap();
    assert_eq!(log.len(), 3);
    assert!(
        log.iter()
            .all(|e| e.kind == "question" && e.verdict == "decided")
    );
    assert_eq!(log[2].run_id.as_deref(), Some("run-2"));
}

#[test]
fn a_note_is_passed_once_under_since_your_last_answer() {
    let w = world();
    let two = step(&w, "2");
    let j = judge(&w, "m-big");
    j.ask(Some("run-1"), Some(&two), "blocked", "which fruit?", "")
        .unwrap();
    note(
        &w.db,
        w.plan,
        Some("run-1"),
        Some(two.id),
        "owner",
        "mango, always mango",
    )
    .unwrap();
    j.ask(
        Some("run-1"),
        Some(&two),
        "step_done",
        "is step 2 done?",
        "",
    )
    .unwrap();
    j.ask(Some("run-1"), Some(&two), "step_done", "and now?", "")
        .unwrap();
    let reqs = w.env.requests();
    assert!(reqs[1].prompt.contains("Since your last answer:"));
    assert!(
        reqs[1]
            .prompt
            .contains("mango, always mango (FINAL, the owner's own words)")
    );
    assert!(
        !reqs[2].prompt.contains("mango"),
        "told once: {}",
        reqs[2].prompt
    );
}

#[test]
fn a_lost_session_is_rebuilt_from_the_record_and_the_log_file() {
    let w = world();
    let one = step(&w, "1");
    let lost = Arc::new(AtomicBool::new(false));
    let l = lost.clone();
    w.env.set_agent(move |call| {
        if l.load(Ordering::SeqCst) && call.turn > 1 {
            return AgentReply {
                is_error: true,
                result: Some("No conversation found".into()),
                ..Default::default()
            };
        }
        AgentReply {
            result: Some(DECIDED.into()),
            ..Default::default()
        }
    });
    let j = judge(&w, "m-big");
    j.ask(
        Some("run-1"),
        Some(&one),
        "step_done",
        "is step 1 done?",
        "",
    )
    .unwrap();
    lost.store(true, Ordering::SeqCst);
    let a = j
        .ask(Some("run-2"), Some(&one), "step_done", "still done?", "")
        .unwrap();
    assert_eq!(a.verdict.kind(), "decided");
    let reqs = w.env.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[1].session_id.is_some());
    assert_eq!(reqs[2].session_id, None, "a new session");
    let p = &reqs[2].prompt;
    assert!(p.contains("YOUR RECORD"));
    assert!(
        p.contains("1 Two files"),
        "part 1, the plan as understood: {p}"
    );
    assert!(p.contains("judge-log.txt"), "pointed at the log file: {p}");
    assert!(p.contains("is step 1 done?"), "the newest entries: {p}");
    assert!(
        p.contains("\nThis step:\n1 Two files"),
        "a new session reads the case again: {p}"
    );
    let log = log(&w.db, w.plan).unwrap();
    assert!(
        log.iter()
            .any(|e| e.kind == "session" && e.text.contains("No conversation found"))
    );
    let rec = record(&w.db, w.plan).unwrap();
    assert_ne!(rec.session_id, reqs[1].session_id.clone().unwrap());
    let file = std::fs::read_to_string(w.root.join(".jagnar/judge-log.txt")).unwrap();
    assert_eq!(
        file.lines().count(),
        log.len(),
        "the log file holds every entry: {file}"
    );
    assert!(file.contains("still done?"));
}

#[test]
fn a_model_switch_starts_a_fresh_session() {
    let w = world();
    let one = step(&w, "1");
    judge(&w, "m-big")
        .ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap();
    let a = judge(&w, "m-other")
        .ask(Some("run-1"), Some(&one), "step_done", "done now?", "")
        .unwrap();
    assert_eq!(a.by, "m-other");
    let reqs = w.env.requests();
    assert_eq!(reqs[1].session_id, None);
    assert_eq!(reqs[1].model, "m-other");
    assert!(reqs[1].prompt.contains("YOUR RECORD"));
    assert!(reqs[1].prompt.contains("changed from m-big to m-other"));
    let log = log(&w.db, w.plan).unwrap();
    assert!(log.iter().any(|e| e.kind == "model_switch"));
    assert_eq!(record(&w.db, w.plan).unwrap().model, "m-other");
}

#[test]
fn no_answer_is_an_error_so_the_caller_falls_back() {
    let w = world();
    let one = step(&w, "1");
    w.env.set_agent(|_| AgentReply {
        is_error: true,
        ..Default::default()
    });
    let e = judge(&w, "m-big")
        .ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap_err();
    assert!(e.starts_with("no judge answered"), "{e}");
    w.env.set_agent(|_| AgentReply {
        result: Some("I think it is fine".into()),
        ..Default::default()
    });
    let e = judge(&w, "m-big")
        .ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap_err();
    assert!(e.contains("could not be read"), "{e}");
    assert!(
        log(&w.db, w.plan)
            .unwrap()
            .iter()
            .all(|e| e.kind != "question")
    );
}

#[test]
fn a_confirmed_plan_change_is_told_to_the_judge_and_the_changed_step_is_read_again() {
    use crate::plan::v2::change;
    let w = world();
    let (one, two) = (step(&w, "1"), step(&w, "2"));
    let j = judge(&w, "m-big");
    j.ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap();
    j.ask(Some("run-1"), Some(&two), "blocked", "which fruit?", "")
        .unwrap();
    let edits: Vec<change::Edit> = serde_json::from_value(json!([
        {"op": "change_step", "step": "2", "title": "The owner's two fruits"}
    ]))
    .unwrap();
    let c =
        change::propose_edits(&w.db, w.plan, Some("run-1"), "owner", "two fruits", edits).unwrap();
    change::apply(&w.db, c.id, Some("run-1")).unwrap();
    let e = log(&w.db, w.plan).unwrap();
    assert!(
        e.iter()
            .any(|e| e.kind == "plan_change" && e.text.contains("plan change"))
    );
    assert_eq!(
        record(&w.db, w.plan).unwrap().cases,
        vec![one.id],
        "step 2's case is read again"
    );
    let two = step(&w, "2");
    j.ask(Some("run-1"), Some(&two), "step_done", "done?", "")
        .unwrap();
    let p = &w.env.requests()[2].prompt;
    assert!(
        p.contains("Since your last answer:") && p.contains("[plan_change]"),
        "{p}"
    );
    assert!(p.contains("\nThis step:\n2 The owner's two fruits"), "{p}");
}

// -------------------------------------------------------------------------------------------------------------------
// Step 47a: the judge's model, and its last verdict on the plan (the finishing pass folded in).
// -------------------------------------------------------------------------------------------------------------------

#[test]
fn the_judges_model_is_the_owners_pick_else_the_strongest_of_the_run_agent() {
    use crate::plan::routing::AgentModel;
    let models = vec![
        AgentModel {
            id: "big".into(),
            label: "Big".into(),
            price: None,
        },
        AgentModel {
            id: "small".into(),
            label: "Small".into(),
            price: None,
        },
    ];
    assert_eq!(pick_model(Some("small"), &models, "small", "run"), "small");
    assert_eq!(pick_model(Some(" "), &models, "small", "run"), "big");
    assert_eq!(pick_model(None, &[], "dflt", "run"), "dflt");
    assert_eq!(pick_model(None, &[], "", "run"), "run");
    let paid = TurnSetup {
        provider: "codex".into(),
        ..Default::default()
    };
    let free = TurnSetup {
        provider: "jagnar".into(),
        ..Default::default()
    };
    assert!(!on_free(&paid, "big"));
    assert!(on_free(&paid, "jagnar:auto"));
    assert!(on_free(&free, "qwen"));
}

#[test]
fn a_judge_on_a_free_model_is_told_to_ask_the_owner_on_borderline_questions() {
    let w = world();
    let one = step(&w, "1");
    judge(&w, "jagnar:auto")
        .ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap();
    assert!(
        w.env.requests()[0]
            .prompt
            .contains("You run on a free model")
    );
    let w = world();
    judge(&w, "m-big")
        .ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap();
    assert!(!w.env.requests()[0].prompt.contains("free model"));
}

#[test]
fn the_still_open_list_is_read_from_any_answer() {
    assert_eq!(
        still_open_in(
            r#"{"verdict": "decided", "answer": "done", "still_open": ["docs", " ", "a test"]}"#
        ),
        vec!["docs".to_string(), "a test".to_string()]
    );
    assert!(still_open_in(DECIDED).is_empty());
}

mod plan_end {
    use super::*;
    use crate::plan::turn::Controls;
    use crate::plan::v2::db::{NewStep, Status};
    use crate::plan::v2::run::{END_FIX_EVENT, PLAN_VERDICT_EVENT, RunConfig, RunReport, run_plan};
    use crate::plan::v2::tools::RunTools;
    use std::path::Path;

    const RUN: &str = "run-end-1";

    struct W {
        _dir: tempfile::TempDir,
        root: PathBuf,
        db: Db,
        plan: i64,
        env: FakeEnv,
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
            env: FakeEnv::new(),
        }
    }

    /// The step's agent writes 1.txt and says ready; the fix session (no step at work) writes fix.txt; read-only
    /// sessions are the judge, answered by `judge` from its prompt (other read-only questions get no answer).
    fn script(w: &W, judge: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
        let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
        w.env.set_agent(move |call| {
            if call.mode == "plan" {
                return AgentReply {
                    cost: Some(0.02),
                    result: judge(call.prompt),
                    ..Default::default()
                };
            }
            let working = db::steps(&db, plan)
                .unwrap()
                .into_iter()
                .find(|s| s.status == Status::Working);
            match working {
                Some(step) => {
                    std::fs::write(root.join("1.txt"), "one\n").unwrap();
                    let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
                    t.run_tool(
                        "step_ready",
                        &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}),
                    )
                    .unwrap();
                }
                None => {
                    std::fs::write(root.join("fix.txt"), "fixed\n").unwrap();
                    return AgentReply {
                        result: Some("removed the debug line".into()),
                        cost: Some(0.05),
                        ..Default::default()
                    };
                }
            }
            AgentReply::default()
        });
    }

    fn run(w: &W, judge_model: &str) -> RunReport {
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = judge_model.into();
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

    fn events(w: &W, name: &str) -> Vec<db::Event> {
        db::timeline_of_run(&w.db, RUN)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == name)
            .collect()
    }

    fn end_prompts(w: &W) -> Vec<crate::plan::env::TurnRequest> {
        w.env
            .requests()
            .into_iter()
            .filter(|r| r.prompt.contains("QUESTION (plan_end)"))
            .collect()
    }

    #[test]
    fn the_judge_sends_fixes_to_a_worker_then_ends_the_plan_with_a_still_open_list() {
        let w = w();
        script(&w, |p| {
            if !p.contains("QUESTION (plan_end)") {
                return None;
            }
            Some(
                if p.contains("fix.txt") || p.contains("worker session for your fixes ended") {
                    r#"{"verdict": "decided", "answer": "the plan is done", "why": "the fix is in", "rests_on": "fix.txt in the diff", "still_open": ["write the docs"]}"#.into()
                } else {
                    r#"{"verdict": "send_back", "what": "remove the debug line", "rests_on": "1.txt in the diff", "still_open": []}"#.into()
                },
            )
        });
        let r = run(&w, "judge-big");
        assert_eq!(r.status, "finished");
        assert_eq!(r.judge_model, "judge-big");
        assert!(!r.judge_free);
        assert!(
            r.last_verdict.starts_with("decided: the plan is done"),
            "{}",
            r.last_verdict
        );
        assert_eq!(r.still_open, vec!["write the docs".to_string()]);
        let asks = end_prompts(&w);
        assert_eq!(asks.len(), 2, "asked, fixed, asked again");
        assert!(asks.iter().all(|r| r.model == "judge-big"));
        let first = &asks[0].prompt;
        assert!(first.contains("The project's full checks now"), "{first}");
        assert!(
            first.contains("The run's whole diff:") && first.contains("--- 1.txt (added)"),
            "{first}"
        );
        assert!(asks[1].session_id.is_some(), "the judge's session goes on");
        assert!(
            asks[1].prompt.contains("--- fix.txt (added)"),
            "{}",
            asks[1].prompt
        );
        let fix = w
            .env
            .requests()
            .into_iter()
            .find(|r| r.prompt.contains("its judge looked at the whole run"))
            .expect("a worker session");
        assert!(
            fix.prompt.contains("Fix: remove the debug line")
                && fix.prompt.contains("It rests on: 1.txt")
        );
        assert_eq!(fix.model, "test-model");
        assert_eq!(events(&w, END_FIX_EVENT).len(), 1);
        let v = events(&w, PLAN_VERDICT_EVENT);
        assert_eq!(v.len(), 2);
        assert!(v[1].reason.contains("the judge's last verdict: decided"));
        assert!(
            r.cost_usd >= 0.05 + 0.02 * 2.0 - 1e-9,
            "the end's cost counts: {}",
            r.cost_usd
        );
        assert!(
            w.root.join(".data/judge").read_dir().unwrap().count() == 1,
            "the log file"
        );
    }

    #[test]
    fn a_report_or_an_owner_question_goes_on_the_still_open_list_and_silence_leaves_the_end_standing()
     {
        let w = w();
        script(&w, |p| {
            p.contains("QUESTION (plan_end)").then(|| {
                r#"{"verdict": "ask_owner", "problem": "keep the old export?", "options": ["keep", "drop"], "recommended": 1}"#.into()
            })
        });
        let r = run(&w, "");
        assert_eq!(r.judge_model, "test-model", "no pick: the run's model");
        assert_eq!(
            r.still_open,
            vec!["for you to decide: keep the old export? (keep / drop)".to_string()]
        );
        assert!(r.last_verdict.starts_with("ask the owner"));

        let w2 = super::plan_end::w();
        script(&w2, |_| None);
        let r = run(&w2, "judge-big");
        assert_eq!(r.status, "finished");
        assert!(r.last_verdict.is_empty());
        let v = events(&w2, PLAN_VERDICT_EVENT);
        assert_eq!(v.len(), 1);
        assert!(
            v[0].reason.starts_with("the judge gave no last verdict"),
            "{}",
            v[0].reason
        );
    }

    #[test]
    fn a_run_that_is_not_finished_asks_no_last_verdict() {
        let w = w();
        db::step_add(
            &w.db,
            w.plan,
            &NewStep {
                number: "2".into(),
                title: "Waits".into(),
                needs: vec!["9".into()],
                ..Default::default()
            },
        )
        .unwrap();
        script(&w, |p| {
            p.contains("QUESTION (plan_end)")
                .then(|| DECIDED.to_string())
        });
        let r = run(&w, "judge-big");
        assert_eq!(r.status, "waiting");
        assert!(end_prompts(&w).is_empty());
        assert!(events(&w, PLAN_VERDICT_EVENT).is_empty());
    }
}
