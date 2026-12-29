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

/// Lanes plan step 9: a restart reads the judge's index and the log since it was written; what was decided before
/// the restart is still known.
#[test]
fn a_restart_rebuilds_from_the_index_and_the_log_since_it() {
    let w = world();
    let one = step(&w, "1");
    let j = judge(&w, "m-big");
    j.ask(
        Some("run-1"),
        Some(&one),
        "step_done",
        "is step 1 done?",
        "",
    )
    .unwrap();
    note(
        &w.db,
        w.plan,
        Some("run-1"),
        None,
        "event",
        "the owner paused the run",
    )
    .unwrap();
    let index = std::fs::read_to_string(w.root.join(".jagnar/index.md")).unwrap();
    assert!(
        index.contains("is step 1 done?") && index.contains("the check passed"),
        "{index}"
    );
    let mut rec = record(&w.db, w.plan).unwrap();
    assert!(rec.index_upto > 0);
    rec.session_id.clear();
    save(&w.db, &rec).unwrap();
    j.ask(Some("run-2"), Some(&one), "step_done", "still done?", "")
        .unwrap();
    let reqs = w.env.requests();
    let p = &reqs[1].prompt;
    assert_eq!(reqs[1].session_id, None);
    assert!(p.contains("YOUR INDEX"), "{p}");
    assert!(
        p.contains("is step 1 done?") && p.contains("the check passed"),
        "decision known: {p}"
    );
    let since = p
        .split("Your log since the index was written")
        .nth(1)
        .unwrap();
    assert!(since.contains("the owner paused the run"), "{p}");
    assert!(
        !since
            .split("QUESTION")
            .next()
            .unwrap()
            .contains("is step 1 done?"),
        "entries the index covers are not repeated: {p}"
    );
    assert!(p.contains("index.md"), "{p}");
    assert!(
        std::fs::read_to_string(w.root.join(".jagnar/judge-log.txt"))
            .unwrap()
            .contains("still done?")
    );
}

/// Lanes plan step 9: over many steps the start of a fresh session stays flat.
#[test]
fn the_start_of_a_fresh_session_stays_flat_over_40_fake_steps() {
    let w = world();
    let one = step(&w, "1");
    let j = judge(&w, "m-big");
    let mut sizes = Vec::new();
    for i in 10..50 {
        let mut rec = record(&w.db, w.plan).unwrap();
        rec.session_id.clear();
        save(&w.db, &rec).unwrap();
        j.ask(
            Some("run-1"),
            Some(&one),
            "step_done",
            &format!("is step {i} done?"),
            "",
        )
        .unwrap();
        sizes.push(w.env.requests().last().unwrap().prompt.len());
    }
    let (early, late) = (sizes[30], sizes[39]);
    assert!(late.abs_diff(early) < 100, "{early} vs {late}");
    assert!(sizes[39] < sizes[0] * 3, "{sizes:?}");
}

/// Step 52b: an answer the judge's resumed session gives that cannot be read rebuilds the session at once: the same
/// judge (one record for the plan), a new session that reads the record and everything logged since, the same
/// question again.
#[test]
fn an_unreadable_answer_rebuilds_the_judges_session_at_once_and_it_stays_one_judge() {
    let w = world();
    *w.env.judge_silent.lock().unwrap() = true;
    let one = step(&w, "1");
    w.env.set_agent(|call| AgentReply {
        // A resumed session (its second turn) answers what cannot be read; a new one answers.
        result: Some(if call.turn > 1 {
            "the session lost its way".into()
        } else {
            json!({"verdict": "decided", "answer": "yes", "why": "the file is there"}).to_string()
        }),
        ..Default::default()
    });
    judge(&w, "m-big")
        .ask(Some("run-1"), Some(&one), "step_done", "done?", "")
        .unwrap();
    let a = judge(&w, "m-big")
        .ask(Some("run-1"), Some(&one), "step_done", "done again?", "")
        .unwrap();
    assert_eq!(a.verdict.kind(), "decided");
    let reqs = w.env.requests();
    assert_eq!(reqs.len(), 3, "asked, resumed (unreadable), rebuilt");
    assert!(reqs[1].session_id.is_some(), "the second question resumes");
    assert_eq!(reqs[2].session_id, None, "rebuilt at once in a new session");
    assert!(reqs[2].prompt.contains("YOUR RECORD"), "{}", reqs[2].prompt);
    assert!(reqs[2].prompt.contains("done again?"));
    let log = log(&w.db, w.plan).unwrap();
    assert!(
        log.iter()
            .any(|e| e.kind == "session" && e.text.contains("could not be read")),
        "{log:?}"
    );
    let judges: i64 =
        w.db.conn()
            .query_row(
                "SELECT COUNT(*) FROM v2_judge WHERE plan_id = ?1",
                [w.plan],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(judges, 1, "one judge for the plan");
}

/// Step 53 (found live): a plan that waited for the owner ends in one run and is finished in the next; the end report
/// lists what the judge settled alone in both, and not what an earlier finished stretch already reported.
#[test]
fn the_end_report_reads_every_run_since_the_plan_last_finished() {
    let w = world();
    for (r, status) in [("r1", "finished"), ("r2", "waiting"), ("r3", "finished")] {
        db::run_start(&w.db, w.plan, r).unwrap();
        db::run_end(&w.db, r, status).unwrap();
    }
    assert_eq!(
        db::runs_since_finished(&w.db, w.plan, "r3").unwrap(),
        vec!["r2", "r3"]
    );
    assert_eq!(
        db::runs_since_finished(&w.db, w.plan, "r2").unwrap(),
        vec!["r2"]
    );
    assert_eq!(
        db::runs_since_finished(&w.db, w.plan, "r1").unwrap(),
        vec!["r1"]
    );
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
    *w.env.judge_silent.lock().unwrap() = true;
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

    fn run_final(w: &W, judge_model: &str, final_model: &str) -> RunReport {
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = judge_model.into();
        cfg.final_model = final_model.into();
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

    const DECIDED: &str = r#"{"verdict": "decided", "answer": "done", "why": "all in", "rests_on": "1.txt", "still_open": []}"#;

    /// Lanes plan step 11c: the last verdict runs on the set model, else on Sonnet when the judge is a stronger model
    /// model; the judge's other questions keep its own model.
    #[test]
    fn the_final_verdict_runs_on_the_set_model_or_sonnet() {
        for (set, want) in [
            ("", "claude-sonnet-5-5"),
            ("claude-haiku-4-5", "claude-haiku-4-5"),
        ] {
            let w = w();
            script(&w, |p| {
                p.contains("QUESTION (plan_end)")
                    .then(|| DECIDED.to_string())
            });
            let r = run_final(&w, "claude-opus-5-5", set);
            assert_eq!(r.status, "finished");
            let asks = end_prompts(&w);
            assert_eq!(asks.len(), 1);
            assert_eq!(asks[0].model, want);
            assert!(r.last_verdict.starts_with("decided"), "{}", r.last_verdict);
            assert_eq!(
                r.judge_model, "claude-opus-5-5",
                "the judge's own model is kept for the rest"
            );
        }
        // A judge that is not a stronger model keeps its own for the end.
        let w2 = w();
        script(&w2, |p| {
            p.contains("QUESTION (plan_end)")
                .then(|| DECIDED.to_string())
        });
        run_final(&w2, "judge-big", "");
        assert_eq!(end_prompts(&w2)[0].model, "judge-big");
    }

    /// A cheaper "decided" is asked again of the judge's own model when the end evidence shows a failing check.
    #[test]
    fn failing_end_evidence_is_told_from_passing() {
        use crate::plan::v2::run::evidence_fails;
        assert!(evidence_fails(
            "`t` (tests): worse than at the clean start: 1 failing"
        ));
        assert!(evidence_fails(
            "The plan's own Done-when checks fail (see the timeline)"
        ));
        assert!(!evidence_fails(
            "`t` (tests): as good as at the clean start\n"
        ));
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
    fn a_report_or_an_owner_question_goes_on_the_still_open_list_and_a_silent_judge_pauses_the_end()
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

        // A judge that stays silent at the plan's end: the run waits for it, asking again, and never finishes without
        // its last verdict; the owner's Pause ends the wait there.
        let w2 = super::plan_end::w();
        *w2.env.judge_silent.lock().unwrap() = true;
        let controls = Arc::new(Controls::default());
        let (cc, asks) = (
            controls.clone(),
            Arc::new(std::sync::atomic::AtomicU32::new(0)),
        );
        let a2 = asks.clone();
        script(&w2, move |p| {
            if p.contains("QUESTION (plan_end)") {
                if a2.fetch_add(1, Ordering::SeqCst) == 3 {
                    cc.pause();
                }
                return None;
            }
            p.contains("QUESTION (").then(|| {
                json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string()
            })
        });
        let mut cfg = RunConfig::new(
            &w2.root,
            &w2.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(&w2.db, w2.plan, cfg, &w2.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(r.status, "paused", "{r:?}");
        assert!(
            asks.load(Ordering::SeqCst) >= 4,
            "asked again while it waited"
        );
        assert!(r.last_verdict.is_empty());
        let v = events(&w2, PLAN_VERDICT_EVENT);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].data["given"], false);
        assert_eq!(
            events(&w2, crate::plan::v2::run::JUDGE_WAIT_EVENT)
                .iter()
                .filter(|e| e.data["why"].is_string())
                .count(),
            1,
            "said once"
        );
        assert!(w2.env.inbox().is_empty(), "{:?}", w2.env.inbox());
        // Resumed with the judge back: the run asks for the last verdict again, and the plan is finished.
        *w2.env.judge_silent.lock().unwrap() = false;
        let mut cfg = RunConfig::new(
            &w2.root,
            &w2.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            "run-end-2",
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(
            &w2.db,
            w2.plan,
            cfg,
            &w2.env,
            &Controls::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(r.status, "finished", "{r:?}");
        assert!(!r.last_verdict.is_empty(), "{r:?}");
    }

    #[test]
    fn a_run_learns_the_owners_answers_and_brings_the_keep_question_in_the_third_plan() {
        use crate::plan::v2::ways;
        let w = w();
        // The owner decided the server the same way in two earlier plans of the project.
        let reading = ways::Reading {
            topic: "the local test server".into(),
            decision: "WNMP".into(),
            matches: 0,
            same: false,
        };
        let earlier = db::plan_open(&w.db, "p1", "OLD-PLAN.md", "Old plan")
            .unwrap()
            .id;
        ways::count(&w.db, "p1", earlier, &reading, ways::DEFAULT_AFTER).unwrap();
        let other = db::plan_open(&w.db, "p1", "OTHER-PLAN.md", "Other plan")
            .unwrap()
            .id;
        let same = ways::Reading {
            matches: 1,
            same: true,
            ..reading
        };
        ways::count(&w.db, "p1", other, &same, ways::DEFAULT_AFTER).unwrap();
        // ...and settled it again in this plan, between runs.
        owner_word(
            &w.db,
            w.plan,
            None,
            None,
            "which server do the tests use?",
            "WNMP",
        )
        .unwrap();
        script(&w, |p| {
            if p.contains("QUESTION (learn)") {
                assert!(
                    p.contains("W1: the local test server: WNMP (in 2 plan(s))"),
                    "{p}"
                );
                return Some(
                    json!({"verdict": "decided", "answer": "learned", "why": "the same server",
                        "rests_on": "owner", "way": {"topic": "the local test server", "decision": "WNMP",
                        "match": 1, "same": true}})
                    .to_string(),
                );
            }
            p.contains("QUESTION (plan_end)").then(|| DECIDED.into())
        });
        let r = run(&w, "judge-big");
        assert_eq!(r.status, "finished");
        let learned = events(&w, crate::plan::v2::run::LEARNED_EVENT);
        assert_eq!(learned.len(), 1, "{learned:?}");
        assert_eq!(learned[0].data["way"], 1);
        let items: Vec<_> = w
            .env
            .inbox()
            .into_iter()
            .filter(|i| i.key.as_deref() == Some("judge-way:1"))
            .collect();
        assert_eq!(items.len(), 1);
        assert!(items[0].text.contains("in 3 plans"), "{}", items[0].text);
        assert_eq!(ways::get(&w.db, 1).unwrap().status, "asked");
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

/// Step 48: the step's verdict comes from the plan's judge; what the audit and reviews found is its evidence.
mod step_verdict {
    use super::*;
    use crate::plan::turn::Controls;
    use crate::plan::v2::db::{NewStep, Status};
    use crate::plan::v2::run::{JUDGE_VERDICT_EVENT, RunConfig, RunReport, run_plan};
    use crate::plan::v2::tools::RunTools;
    use std::path::Path;

    const RUN: &str = "run-verdict-1";
    const ASKED: &str = "QUESTION (step_verdict)";

    struct W {
        _dir: tempfile::TempDir,
        root: PathBuf,
        db: Db,
        plan: i64,
        step: i64,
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
            step: s.id,
            env: FakeEnv::new(),
        }
    }

    /// Read-only turns go to `judge` (the judge and the reviewers, told apart by their prompts); the step's agent
    /// writes 1.txt and calls step_ready with what `ready` gives for its turn and prompt (summary, claims).
    fn script(
        w: &W,
        judge: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
        ready: impl Fn(u32, &str, &Path) -> (String, Value) + Send + Sync + 'static,
    ) {
        let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
        w.env.set_agent(move |call| {
            if call.mode == "plan" {
                return AgentReply {
                    cost: Some(0.01),
                    result: judge(call.prompt),
                    ..Default::default()
                };
            }
            let step = db::steps(&db, plan)
                .unwrap()
                .into_iter()
                .find(|s| s.status == Status::Working)
                .unwrap();
            std::fs::write(root.join("1.txt"), "one\n").unwrap();
            let (summary, claims) = ready(call.turn, call.prompt, &root);
            let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
            t.run_tool("step_ready", &json!({"summary": summary, "claims": claims}))
                .unwrap();
            AgentReply {
                result: Some("Done.".into()),
                ..Default::default()
            }
        });
    }

    fn run(w: &W) -> RunReport {
        run_as(w, RUN)
    }

    fn run_as(w: &W, id: &str) -> RunReport {
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            id,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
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

    fn outcomes(w: &W) -> Vec<String> {
        db::attempts(&w.db, w.step)
            .unwrap()
            .into_iter()
            .map(|a| a.outcome)
            .collect()
    }

    fn verdicts(w: &W) -> Vec<Value> {
        db::timeline_of_run(&w.db, RUN)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == JUDGE_VERDICT_EVENT)
            .map(|e| e.data)
            .collect()
    }

    fn findings(r: &RunReport) -> Vec<String> {
        r.review_findings.iter().map(|(_, f)| f.clone()).collect()
    }

    fn failing_proof() -> Value {
        json!([{"claim": "1.txt says one", "proof": "check"}, {"claim": "2.txt is there", "proof": "test -f 2.txt"}])
    }

    #[test]
    fn decided_lets_a_failing_proof_pass_to_the_report() {
        let w = w();
        script(
            &w,
            |p| {
                p.contains(ASKED).then(|| {
                    json!({"verdict": "decided", "answer": "done", "why": "2.txt belongs to step 2",
                           "rests_on": "the plan's steps"})
                    .to_string()
                })
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w), vec!["done"]);
        let v = verdicts(&w);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0]["verdict"], "decided");
        assert_eq!(v[0]["by"], "judge-big");
        assert!(
            v[0]["held"][0]
                .as_str()
                .unwrap()
                .starts_with("claim \"2.txt is there\": its proof"),
            "{v:?}"
        );
        // The judge read what would hold the step, with the proof's failure.
        let asked: Vec<String> = w
            .env
            .requests()
            .into_iter()
            .filter(|r| r.prompt.contains(ASKED))
            .map(|r| r.prompt)
            .collect();
        assert_eq!(asked.len(), 1);
        let q = &asked[0];
        let held_at = q.find("What would hold the step").unwrap();
        assert!(q[held_at..].contains("claim \"2.txt is there\""), "{q}");
        assert!(q.contains("wrote 1.txt"), "{q}");
        let f = findings(&r);
        assert!(
            f.iter().any(
                |x| x.starts_with("the judge let this pass: claim \"2.txt is there\"")
                    && x.ends_with("(2.txt belongs to step 2)")
            ),
            "{f:?}"
        );
    }

    #[test]
    fn a_send_back_names_its_evidence_and_a_justified_answer_withdraws_it() {
        let w = w();
        script(
            &w,
            |p| {
                if !p.contains(ASKED) {
                    return None;
                }
                Some(
                    if p.contains("No change: the docs are not part of this step") {
                        json!({"verdict": "decided", "answer": "done", "why": "the agent's reason holds: docs are step 3"})
                    } else {
                        json!({"verdict": "send_back", "what": "prove that the docs are updated",
                               "rests_on": "the claim has no proof"})
                    }
                    .to_string(),
                )
            },
            |turn, prompt, _| {
                if turn == 1 {
                    return (
                        "wrote 1.txt and the docs".into(),
                        json!([{"claim": "1.txt says one", "proof": "check"}, {"claim": "the docs are updated"}]),
                    );
                }
                assert!(
                    prompt.contains("the judge sends it back: prove that the docs are updated (rests on: the claim has no proof)"),
                    "{prompt}"
                );
                assert!(
                    prompt.contains("you may answer this once instead"),
                    "{prompt}"
                );
                (
                    "No change: the docs are not part of this step; step 3 writes them".into(),
                    json!([{"claim": "1.txt says one", "proof": "check"}]),
                )
            },
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w), vec!["not_yet", "done"]);
        let kinds: Vec<Value> = verdicts(&w)
            .into_iter()
            .map(|v| v["verdict"].clone())
            .collect();
        assert_eq!(kinds, vec![json!("send_back"), json!("decided")]);
        let not_yet: Vec<Value> = db::timeline_of_run(&w.db, RUN)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == "not_yet")
            .map(|e| e.data)
            .collect();
        assert_eq!(not_yet[0]["stage"], "judge");
    }

    #[test]
    fn an_opinion_only_unmet_requirement_goes_to_the_report_when_the_judge_says_so() {
        let w = w();
        script(
            &w,
            |p| {
                if p.contains("item by item") {
                    return Some(
                        json!({"requirements": [{"n": 1, "met": false, "missing": "no comment says what 1.txt is for"}]})
                            .to_string(),
                    );
                }
                p.contains(ASKED).then(|| {
                    assert!(
                        p.contains("may not be done: no comment says what 1.txt is for"),
                        "{p}"
                    );
                    json!({"verdict": "report", "line": "a comment on 1.txt can follow later"})
                        .to_string()
                })
            },
            |_, _, _| {
                (
                    "wrote 1.txt".into(),
                    json!([{"claim": "1.txt says one", "proof": "check"}]),
                )
            },
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w), vec!["done"]);
        let f = findings(&r);
        assert!(
            f.iter()
                .any(|x| x == "the judge: a comment on 1.txt can follow later"),
            "{f:?}"
        );
        assert!(
            f.iter()
                .any(|x| x.contains("may not be done: no comment says")),
            "{f:?}"
        );
    }

    /// An owner step the owner chose to leave open in the start form keeps its work but is never marked done: the
    /// judge says so with "leave_open", the step waits for the owner and the plan is not finished.
    #[test]
    fn a_step_the_owner_left_open_is_not_marked_done() {
        let w = w();
        script(
            &w,
            |p| {
                p.contains(ASKED).then(|| {
                    assert!(p.contains("leave_open"), "{p}");
                    json!({"verdict": "leave_open", "line": "Step 1 stays open for you: the live test itself has not been run"})
                        .to_string()
                })
            },
            |_, _, _| {
                (
                    "wrote 1.txt; the live testing is left open as the owner asked".into(),
                    json!([{"claim": "1.txt says one", "proof": "check"}]),
                )
            },
        );
        let r = run(&w);
        assert!(r.done.is_empty(), "{r:?}");
        assert_eq!(r.status, "waiting", "{r:?}");
        let s = db::steps(&w.db, w.plan).unwrap();
        assert_eq!(s[0].status, Status::SetAside);
        assert!(w.root.join("1.txt").exists());
        assert!(
            r.set_aside
                .iter()
                .any(|(n, why)| n == "1" && why.contains("stays open for you")),
            "{r:?}"
        );
        let file = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap_or_default();
        assert!(!file.contains("[x]"), "{file}");
    }

    /// A step 2 that needs step 1 (a live test the owner does, then the work after it).
    fn after(w: &W) {
        db::step_add(
            &w.db,
            w.plan,
            &NewStep {
                number: "2".into(),
                title: "Test step 2".into(),
                goal: "write 2.txt".into(),
                needs: vec!["1".into()],
                ..Default::default()
            },
        )
        .unwrap();
    }

    fn ready_one(_: u32, _: &str, _: &Path) -> (String, Value) {
        (
            "wrote 1.txt; LIVE-TEST.md is the checklist".into(),
            json!([{"claim": "1.txt says one", "proof": "check"}]),
        )
    }

    /// The live case (2026-12-12): the owner chose "leave step open" in the start form, the prep passed its checks and
    /// the judge answered "report". The structured choice wins: the step is never marked done, it waits for the owner,
    /// the plan file says so, the plan ends waiting and the step that needs it is skipped with that reason.
    #[test]
    fn a_left_open_owner_step_waits_for_the_owner_whatever_the_judge_says() {
        let w = w();
        after(&w);
        db::owner_step_set(&w.db, w.step, db::OwnerMode::LeaveOpen).unwrap();
        script(
            &w,
            |p| {
                p.contains(ASKED).then(|| {
                    json!({"verdict": "report", "line": "LIVE-TEST.md is written"}).to_string()
                })
            },
            ready_one,
        );
        let r = run(&w);
        assert!(r.done.is_empty(), "{r:?}");
        assert_eq!(r.status, "waiting", "{r:?}");
        let s = db::steps(&w.db, w.plan).unwrap();
        assert_eq!(s[0].status, Status::Waiting);
        assert_eq!(
            s[1].status,
            Status::Open,
            "the step after it is not started"
        );
        assert!(!w.root.join("2.txt").exists());
        assert!(w.root.join("1.txt").exists(), "the prep stays");
        let file = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
        assert!(file.contains("- [ ] **1. Test step 1**"), "{file}");
        assert!(
            file.contains("  - Waiting: owner (wrote 1.txt; LIVE-TEST.md is the checklist)"),
            "{file}"
        );
        assert!(!file.contains("[x]"), "{file}");
        assert!(
            r.waiting
                .iter()
                .any(|(n, why)| n == "1" && why.contains("waits for you")),
            "{r:?}"
        );
        assert!(
            r.waiting
                .iter()
                .any(|(n, why)| n == "2" && why.contains("needs step 1, which waits for the owner")),
            "{r:?}"
        );
        assert!(r.set_aside.is_empty(), "it is not set aside: {r:?}");
        // The run screen lists it as waiting for the owner.
        let screen = crate::plan::v2::screen::screen(&w.db, w.plan).unwrap();
        assert!(
            screen
                .waiting
                .iter()
                .any(|x| x.kind == "owner_step" && x.step == "1"),
            "{:?}",
            screen.waiting
        );
        assert_eq!(screen.for_owner, vec!["1".to_string()]);
        // The owner hears it: one Inbox item (desktop notification and phone push follow from it).
        let key = crate::plan::v2::ownerstep::alert_key(w.plan, w.step);
        let told: Vec<_> = w
            .env
            .inbox()
            .into_iter()
            .filter(|i| i.key.as_deref() == Some(key.as_str()))
            .collect();
        assert_eq!(told.len(), 1, "{:?}", w.env.inbox());
        assert_eq!(told[0].kind_of, "answer");
        assert!(
            told[0].title.contains("step 1 waits for you"),
            "{}",
            told[0].title
        );
        assert!(told[0].text.contains("I did it"), "{}", told[0].text);
        assert_eq!(told[0].form, Some(crate::plan::v2::ownerstep::alert_form()));
        // A second run never picks it up again.
        let again = run_as(&w, "run-verdict-2");
        assert!(again.done.is_empty(), "{again:?}");
        assert_eq!(db::steps(&w.db, w.plan).unwrap()[0].status, Status::Waiting);
        assert!(
            w.env.inbox_by_key(&key).unwrap().is_some(),
            "still waiting: the alert stays"
        );
        // The owner did it in the Plan view: the alert goes.
        crate::plan::v2::ownerstep::apply(
            &w.db,
            w.plan,
            "1",
            crate::plan::v2::ownerstep::Act::Done,
            &w.root.join("PLAN.md"),
        )
        .unwrap();
        let resolve = |k: &str| crate::plan::env::RunEnv::inbox_resolve(&w.env, k);
        assert_eq!(
            crate::plan::v2::ownerstep::clear_alerts(&w.db, w.plan, &resolve).unwrap(),
            1
        );
        assert!(w.env.inbox_by_key(&key).unwrap().is_none());
    }

    /// The owner chose to do the step: the run never starts it, the file says so, what needs it is skipped.
    #[test]
    fn a_skipped_owner_step_is_never_started_and_what_needs_it_is_skipped() {
        let w = w();
        after(&w);
        db::owner_step_set(&w.db, w.step, db::OwnerMode::Skip).unwrap();
        script(&w, |_| None, ready_one);
        let r = run(&w);
        assert!(r.done.is_empty(), "{r:?}");
        let s = db::steps(&w.db, w.plan).unwrap();
        assert_eq!(s[0].status, Status::Skipped);
        assert!(!w.root.join("1.txt").exists(), "nothing of it was started");
        assert!(db::attempts(&w.db, s[0].id).unwrap().is_empty());
        let file = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
        assert!(file.contains("- [ ] **1. Test step 1**"), "{file}");
        assert!(
            file.contains("  - Skipped: the owner does this step"),
            "{file}"
        );
        assert!(
            r.waiting
                .iter()
                .any(|(n, why)| n == "2" && why.contains("which the owner does")),
            "{r:?}"
        );
        assert_ne!(r.status, "finished", "{r:?}");
    }

    /// The owner chose that the run does the whole step: a leave_open verdict does not hold it back.
    #[test]
    fn a_do_it_owner_step_is_done_as_any_other_whatever_the_judge_says() {
        let w = w();
        db::owner_step_set(&w.db, w.step, db::OwnerMode::DoIt).unwrap();
        script(
            &w,
            |p| {
                p.contains(ASKED).then(|| {
                    json!({"verdict": "leave_open", "line": "the owner may want this open"})
                        .to_string()
                })
            },
            ready_one,
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(db::steps(&w.db, w.plan).unwrap()[0].status, Status::Done);
    }

    /// The owner ticks a waiting step in the file: the next write of the view reads it as done; no other edit is read.
    #[test]
    fn the_owner_ticking_a_waiting_step_in_the_file_is_read_as_done() {
        let w = w();
        db::owner_step_set(&w.db, w.step, db::OwnerMode::LeaveOpen).unwrap();
        script(
            &w,
            |p| {
                p.contains(ASKED)
                    .then(|| json!({"verdict": "report", "line": "ready"}).to_string())
            },
            ready_one,
        );
        run(&w);
        let path = w.root.join("PLAN.md");
        let file = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, file.replace("- [ ] **1.", "- [x] **1.")).unwrap();
        crate::plan::v2::view::write(&w.db, w.plan, &path, None).unwrap();
        assert_eq!(db::steps(&w.db, w.plan).unwrap()[0].status, Status::Done);
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(file.contains("- [x] **1."), "{file}");
        assert!(!file.contains("Waiting: owner"), "{file}");
    }

    fn events(w: &W, name: &str) -> Vec<db::Event> {
        db::timeline_of_run(&w.db, RUN)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == name)
            .collect()
    }

    /// Step 52b: the plan never goes on without its judge. A judge that does not answer is waited for (said once in
    /// the timeline) and asked again; when it answers, the run goes on from its answer.
    #[test]
    fn a_judge_that_does_not_answer_is_waited_for_and_asked_again() {
        let w = w();
        *w.env.judge_silent.lock().unwrap() = true;
        let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let a = asked.clone();
        script(
            &w,
            move |p| {
                if !p.contains(ASKED) {
                    return p.contains("QUESTION (").then(|| {
                        json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string()
                    });
                }
                // Silent twice (an answer it cannot read), then back.
                (a.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2).then(|| {
                    json!({"verdict": "decided", "answer": "done", "why": "2.txt belongs to step 2",
                           "rests_on": "the plan's steps"})
                    .to_string()
                })
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let r = run(&w);
        assert_eq!(r.status, "finished", "{r:?}");
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w), vec!["done"]);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 3);
        let v = verdicts(&w);
        assert_eq!((v.len(), &v[0]["given"]), (1, &json!(true)), "{v:?}");
        let waits = events(&w, crate::plan::v2::run::JUDGE_WAIT_EVENT);
        assert_eq!(waits.len(), 1, "said once: {waits:?}");
        assert_eq!(events(&w, crate::plan::v2::run::JUDGE_BACK_EVENT).len(), 1);
        assert!(w.env.inbox().is_empty());
    }

    /// Step 61: words typed after the agent's last turn (during the checks and reviews) reach the step's verdict, and
    /// words that come while the judge decides are read before the step is marked done: the judge is asked again,
    /// and the step goes back to its agent with the owner's words.
    #[test]
    fn owner_words_during_the_checks_and_the_verdict_reach_the_verdict() {
        let w = w();
        let controls = Arc::new(Controls::default());
        let cc = controls.clone();
        let (said, asks) = (
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
            Arc::new(std::sync::atomic::AtomicU32::new(0)),
        );
        script(
            &w,
            move |p| {
                if !p.contains("QUESTION (") {
                    // A review of the step: the owner types meanwhile.
                    if !said.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        cc.owner_message("use tabs, not spaces");
                    }
                    return None;
                }
                if !p.contains(ASKED) {
                    return Some(
                        json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string(),
                    );
                }
                let n = asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let answer = match n {
                    0 => {
                        assert!(
                            p.contains("use tabs, not spaces"),
                            "the words reach the verdict"
                        );
                        cc.owner_message("also write 2.txt");
                        json!({"verdict": "decided", "answer": "done", "why": "test"})
                    }
                    1 => {
                        assert!(
                            p.contains("also write 2.txt"),
                            "asked again with the new words"
                        );
                        json!({"verdict": "send_back", "what": "write 2.txt as the owner asks",
                               "rests_on": "the owner's words"})
                    }
                    _ => json!({"verdict": "decided", "answer": "done", "why": "test"}),
                };
                Some(answer.to_string())
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w), vec!["not_yet", "done"]);
        let turns: Vec<String> = w
            .env
            .requests()
            .into_iter()
            .filter(|r| r.mode != "plan")
            .map(|r| r.prompt)
            .collect();
        let back = turns[1].clone();
        assert!(
            back.contains("use tabs, not spaces") && back.contains("also write 2.txt"),
            "{back}"
        );
        assert!(
            crate::plan::v2::runjudge::chat_unread(&w.db, w.plan)
                .unwrap()
                .is_empty(),
            "read by the judge"
        );
        assert_eq!(controls.waiting_messages(), 0);

        // Words left when no turn comes to take them (here every step is done already): the judge reads them at the
        // run's end, so they are never lost.
        let w2 = self::w();
        db::step_set_status(&w2.db, w2.step, Status::Done).unwrap();
        let controls = Arc::new(Controls::default());
        controls.owner_message("keep the old export for now");
        script(
            &w2,
            move |p| {
                p.contains("QUESTION (").then(|| {
                    json!({"verdict": "decided", "answer": "go on", "why": "test", "overturns": [], "pass_on": ""})
                        .to_string()
                })
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let mut cfg = RunConfig::new(
            &w2.root,
            &w2.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        run_plan(&w2.db, w2.plan, cfg, &w2.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(controls.waiting_messages(), 0);
        let owner: Vec<_> = crate::plan::v2::runjudge::log(&w2.db, w2.plan)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "owner" && e.text.contains("keep the old export"))
            .collect();
        assert!(!owner.is_empty(), "in the judge's log");
        assert!(
            crate::plan::v2::runjudge::chat_unread(&w2.db, w2.plan)
                .unwrap()
                .is_empty(),
            "read by the judge"
        );
    }

    /// Paused while the run waited for the judge's step verdict: no verdict came, so the try is paused, not failed,
    /// and the loop guard keeps no fingerprint of it; Resume asks for the verdict again and the step is done.
    #[test]
    fn a_pause_while_the_step_verdict_waits_is_no_failed_try() {
        let w = w();
        *w.env.judge_silent.lock().unwrap() = true;
        let controls = Arc::new(Controls::default());
        let (cc, asked) = (
            controls.clone(),
            Arc::new(std::sync::atomic::AtomicU32::new(0)),
        );
        let a = asked.clone();
        script(
            &w,
            move |p| {
                if !p.contains(ASKED) {
                    return p.contains("QUESTION (").then(|| {
                        json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string()
                    });
                }
                if a.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                    cc.pause();
                }
                None
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(r.status, "paused", "{r:?}");
        assert_eq!(outcomes(&w), vec!["paused"]);
        let tries = db::attempts(&w.db, w.step).unwrap();
        assert!(
            tries[0].fingerprint.is_empty(),
            "no failure for the loop guard"
        );
        assert_eq!(db::step_get(&w.db, w.step).unwrap().status, Status::Open);

        *w.env.judge_silent.lock().unwrap() = false;
        script(
            &w,
            |p| {
                p.contains("QUESTION (").then(|| {
                    json!({"verdict": "decided", "answer": "done", "why": "test"}).to_string()
                })
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let r = run_as(&w, "run-verdict-2");
        assert_eq!(r.status, "finished", "{r:?}");
        assert_eq!(outcomes(&w), vec!["paused", "done"]);
    }

    /// A usage limit on the judge is waited out until its reset, however long, and the judge is asked again.
    #[test]
    fn a_usage_limit_on_the_judge_waits_for_its_reset() {
        let w = w();
        *w.env.judge_silent.lock().unwrap() = true;
        let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let a = asked.clone();
        script(
            &w,
            move |p| {
                if !p.contains(ASKED) {
                    return p.contains("QUESTION (").then(|| {
                        json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string()
                    });
                }
                Some(
                    if a.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                        "You've hit your usage limit · resets 11pm (UTC)".into()
                    } else {
                        json!({"verdict": "decided", "answer": "done", "why": "2.txt belongs to step 2",
                           "rests_on": "the plan's steps"})
                    .to_string()
                    },
                )
            },
            |_, _, _| ("wrote 1.txt".into(), failing_proof()),
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        let waits = events(&w, crate::plan::v2::run::JUDGE_WAIT_EVENT);
        assert_eq!(waits.len(), 1, "{waits:?}");
        assert!(waits[0].data["reset_at"].is_i64(), "{waits:?}");
        assert!(
            w.env.now_ms() >= waits[0].data["reset_at"].as_i64().unwrap(),
            "the clock stands at the reset"
        );
        assert_eq!(events(&w, crate::plan::v2::run::JUDGE_BACK_EVENT).len(), 1);
        assert!(w.env.inbox().is_empty());
    }
}

/// Step 49: a step's agent asks the plan's judge; the answer goes into the same session. Only the owner's own kinds,
/// and what the judge cannot decide, reach the owner.
mod agent_asks {
    use super::*;
    use crate::plan::turn::Controls;
    use crate::plan::v2::db::{NewStep, Status};
    use crate::plan::v2::run::asks::JUDGE_ANSWERED_EVENT;
    use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
    use crate::plan::v2::tools::{JUDGE_ASKED_EVENT, RunTools};
    use std::path::Path;

    const RUN: &str = "run-asks-1";
    const ASKED: &str = "QUESTION (agent_question)";

    struct W {
        _dir: tempfile::TempDir,
        root: PathBuf,
        db: Db,
        plan: i64,
        env: FakeEnv,
    }

    fn w(steps: &[&str]) -> W {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
        let db = Db::open_in_memory().unwrap();
        let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
        for n in steps {
            let s = db::step_add(
                &db,
                plan,
                &NewStep {
                    number: n.to_string(),
                    title: format!("Test step {n}"),
                    goal: format!("write {n}.txt"),
                    ..Default::default()
                },
            )
            .unwrap();
            db::check_add(
                &db,
                plan,
                Some(s.id),
                "file",
                &json!({"path": format!("{n}.txt"), "contains": "one"}),
            )
            .unwrap();
        }
        W {
            _dir: dir,
            root,
            db,
            plan,
            env: FakeEnv::new(),
        }
    }

    /// Read-only turns go to `judge`; the working step's agent runs `work` (its step number, turn, prompt, tools).
    fn script(
        w: &W,
        judge: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
        work: impl Fn(&str, u32, &str, &RunTools) + Send + Sync + 'static,
    ) {
        let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
        w.env.set_agent(move |call| {
            if call.mode == "plan" {
                return AgentReply {
                    cost: Some(0.01),
                    result: judge(call.prompt),
                    ..Default::default()
                };
            }
            let step = db::steps(&db, plan)
                .unwrap()
                .into_iter()
                .find(|s| s.status == Status::Working)
                .unwrap();
            // The run at work: the newest line's (a test may run the plan again under a new id).
            let run = db::timeline(&db, plan, 0)
                .unwrap()
                .into_iter()
                .rev()
                .find_map(|e| e.run_id)
                .unwrap_or_else(|| RUN.into());
            let t = RunTools::new(db.clone(), &root, &run, step.id, call.session_id).unwrap();
            work(&step.number, call.turn, call.prompt, &t);
            AgentReply {
                result: Some("Done.".into()),
                ..Default::default()
            }
        });
    }

    fn ready(n: &str, t: &RunTools, root: &Path) {
        std::fs::write(root.join(format!("{n}.txt")), "one\n").unwrap();
        t.run_tool(
            "step_ready",
            &json!({"summary": "wrote the file", "claims": [{"claim": "the file says one", "proof": "check"}]}),
        )
        .unwrap();
    }

    fn run(w: &W) -> RunReport {
        run_as(w, RUN)
    }

    fn run_as(w: &W, id: &str) -> RunReport {
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            id,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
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

    fn outcomes(w: &W, n: &str) -> Vec<String> {
        let s = db::steps(&w.db, w.plan)
            .unwrap()
            .into_iter()
            .find(|s| s.number == n)
            .unwrap();
        db::attempts(&w.db, s.id)
            .unwrap()
            .into_iter()
            .map(|a| a.outcome)
            .collect()
    }

    #[test]
    fn a_step_asks_the_judge_and_goes_on_without_an_owner_question() {
        let w = w(&["1"]);
        let root = w.root.clone();
        script(
            &w,
            |p| {
                p.contains(ASKED).then(|| {
                    assert!(p.contains("The question: one JSON row or a table for the settings?"), "{p}");
                    assert!(p.contains("What it already checked: the brief says nothing"), "{p}");
                    assert!(p.contains("Option 2: a table"), "{p}");
                    json!({"verdict": "decided", "answer": "a table", "why": "later steps query single settings",
                           "rests_on": "step 2's goal"})
                    .to_string()
                })
            },
            move |n, turn, prompt, t| {
                if turn == 1 {
                    let m = t
                        .run_tool(
                            "ask_judge",
                            &json!({"question": "one JSON row or a table for the settings?",
                                    "checked": "the brief says nothing", "options": ["one JSON row", "a table"]}),
                        )
                        .unwrap();
                    assert!(m.contains("End your turn now"), "{m}");
                    return;
                }
                assert!(
                    prompt.contains("The plan's judge answers your question (\"one JSON row or a table for the settings?\"): a table\nWhy: later steps query single settings"),
                    "{prompt}"
                );
                ready(n, t, &root);
            },
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w, "1"), vec!["asked_judge", "done"]);
        assert!(db::blockers(&w.db, w.plan).unwrap().is_empty());
        assert!(w.env.inbox().is_empty(), "{:?}", w.env.inbox());
        let answered = events(&w, JUDGE_ANSWERED_EVENT);
        assert_eq!(answered.len(), 1);
        assert_eq!(answered[0].data["verdict"], "decided");
        assert_eq!(answered[0].data["by"], "judge-big");
        // The answer went into the same session.
        let sessions: Vec<Option<String>> = w
            .env
            .requests()
            .into_iter()
            .filter(|r| r.mode != "plan")
            .map(|r| r.session_id)
            .collect();
        assert_eq!(sessions.len(), 2);
        assert!(sessions[1].is_some(), "{sessions:?}");
    }

    #[test]
    fn a_fact_only_the_owner_knows_and_a_grant_reach_the_owner_without_the_judge() {
        let w = w(&["1", "2"]);
        script(
            &w,
            |p| {
                assert!(!p.contains(ASKED), "the judge is not asked: {p}");
                None
            },
            |n, _, _, t| {
                let args = if n == "1" {
                    json!({"kind": "owner_action", "need": "the owner's favourite fruit", "tried": "the brief and the facts",
                           "asks": "Which fruit is your favourite? One word."})
                } else {
                    json!({"kind": "grant", "need": "write the shared folder", "tried": "the docs",
                           "target_kind": "path", "target": "/srv/shared", "action": "write", "host": "basevm376"})
                };
                let m = t.run_tool("step_blocked", &args).unwrap();
                assert!(m.contains("set aside"), "{m}");
            },
        );
        let r = run(&w);
        assert_eq!(r.set_aside.len(), 2, "{r:?}");
        let kinds: Vec<String> = db::blockers(&w.db, w.plan)
            .unwrap()
            .into_iter()
            .map(|b| b.kind)
            .collect();
        assert_eq!(kinds, vec!["owner_action", "grant"]);
        assert!(events(&w, JUDGE_ASKED_EVENT).is_empty());
    }

    #[test]
    fn what_the_judge_cannot_decide_goes_to_the_owner_as_its_consultation() {
        let w = w(&["1"]);
        script(
            &w,
            |p| {
                p.contains(ASKED).then(|| {
                    json!({"verdict": "ask_owner", "problem": "keep the old orders or start clean",
                           "checked": "the brief and the database", "options": ["keep them", "start clean"], "recommended": 1})
                    .to_string()
                })
            },
            |_, _, _, t| {
                t.run_tool("ask_judge", &json!({"question": "keep the old orders?"}))
                    .unwrap();
            },
        );
        let r = run(&w);
        assert_eq!(r.set_aside.len(), 1, "{r:?}");
        assert_eq!(outcomes(&w, "1"), vec!["blocked"]);
        let b = db::blockers(&w.db, w.plan).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(
            (
                b[0].kind.as_str(),
                b[0].raised_by.as_str(),
                b[0].need.as_str()
            ),
            ("decision", "judge", "keep the old orders or start clean")
        );
        assert_eq!(b[0].detail["options"], json!(["keep them", "start clean"]));
    }

    const GRANT_ASKED: &str = "QUESTION (grant_program)";
    const PART: &str = "node running inline code";

    #[test]
    fn a_command_part_the_gate_cannot_read_is_allowed_by_the_judge_as_its_grant() {
        let w = w(&["1"]);
        let root = w.root.clone();
        script(
            &w,
            |p| {
                p.contains(GRANT_ASKED).then(|| {
                    assert!(p.contains(&format!("The command part: {PART}")), "{p}");
                    assert!(p.contains("Why the step needs it: prove a claim"), "{p}");
                    json!({"verdict": "decided", "answer": "allow", "why": "it only reads the project's own files",
                           "rests_on": "the command part"})
                    .to_string()
                })
            },
            move |n, turn, prompt, t| {
                if turn == 1 {
                    let m = t
                        .run_tool(
                            "grant_request",
                            &json!({"kind": "program", "target": PART, "action": "run", "why": "prove a claim"}),
                        )
                        .unwrap();
                    assert!(m.contains("End your turn now"), "{m}");
                    return;
                }
                assert!(
                    prompt.contains(&format!(
                        "The plan's judge allowed `{PART}` for this step (it only reads the project's own files). Run it now."
                    )),
                    "{prompt}"
                );
                // The grant is there for the session: asked again, it is already allowed.
                let m = t
                    .run_tool(
                        "grant_request",
                        &json!({"kind": "program", "target": PART, "action": "run", "why": "prove a claim"}),
                    )
                    .unwrap();
                assert!(m.contains("Already allowed"), "{m}");
                ready(n, t, &root);
            },
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w, "1"), vec!["asked_judge", "done"]);
        assert!(db::blockers(&w.db, w.plan).unwrap().is_empty());
        let step = db::steps(&w.db, w.plan).unwrap()[0].id;
        let g = db::grants_for(&w.db, w.plan, Some(step)).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(
            (
                g[0].target_kind.as_str(),
                g[0].target.as_str(),
                g[0].action.as_str(),
                g[0].granted_by.as_str(),
                g[0].step_id
            ),
            ("program", PART, "run", "judge", Some(step))
        );
        assert_eq!(
            events(&w, JUDGE_ANSWERED_EVENT)[0].data["kind"],
            "grant_program"
        );
    }

    #[test]
    fn a_host_grant_never_goes_to_the_judge_and_a_command_part_it_brings_to_the_owner_is_asked() {
        let w = w(&["1", "2"]);
        script(
            &w,
            |p| {
                assert!(
                    !p.contains("The command part: basevm999"),
                    "a host grant is never the judge's: {p}"
                );
                p.contains("QUESTION (grant_").then(|| {
                    json!({"verdict": "ask_owner", "problem": "may it run this program?", "checked": "the case",
                           "options": ["yes", "no"], "recommended": 1})
                    .to_string()
                })
            },
            |n, _, _, t| {
                let (args, said) = if n == "1" {
                    (
                        json!({"kind": "host", "target": "basevm999", "action": "write", "why": "deploy the page"}),
                        "Asked once in the owner's Inbox",
                    )
                } else {
                    (
                        json!({"kind": "program", "target": PART, "action": "run", "why": "prove a claim"}),
                        "End your turn now",
                    )
                };
                let m = t.run_tool("grant_request", &args).unwrap();
                assert!(m.contains(said), "{m}");
            },
        );
        let r = run(&w);
        assert_eq!(r.set_aside.len(), 2, "{r:?}");
        assert_eq!(outcomes(&w, "2"), vec!["blocked"]);
        let b = db::blockers(&w.db, w.plan).unwrap();
        let asked: Vec<(&str, &str, &str)> = b
            .iter()
            .map(|b| {
                (
                    b.kind.as_str(),
                    b.raised_by.as_str(),
                    b.detail["target"].as_str().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert_eq!(asked[0], ("grant", "agent", "basevm999"));
        assert_eq!(asked[1].2, PART);
        assert!(db::grants_for(&w.db, w.plan, None).unwrap().is_empty());
        assert!(events(&w, crate::plan::v2::run::JUDGE_WAIT_EVENT).is_empty());
    }

    /// Step 50: the judge's consultation in the Inbox, answered by the owner (`reply`, with the plan's judge).
    fn owner_says(w: &W, words: &str) -> crate::plan::v2::blockers::Reply {
        use crate::plan::v2::blockers::{self, EnvInbox, Reader};
        let setup = crate::plan::turn::TurnSetup::default();
        let reader = Reader {
            env: &w.env,
            setup: &setup,
            model: "small",
            judge: Some(Judge {
                db: &w.db,
                env: &w.env,
                setup: &setup,
                plan_id: w.plan,
                model: "judge-big".into(),
                root: w.root.clone(),
                log_file: None,
            }),
        };
        let b = db::blockers_open(&w.db, w.plan).unwrap().pop().unwrap();
        blockers::reply(&w.db, &EnvInbox(&w.env), &reader, b.id, words, Some(RUN)).unwrap()
    }

    #[test]
    fn the_owner_settles_the_judges_consultation_and_the_step_goes_on_in_its_own_session() {
        use crate::plan::v2::blockers::{self, Reply};
        let w = w(&["1"]);
        let root = w.root.clone();
        let (jdb, jplan) = (w.db.clone(), w.plan);
        script(
            &w,
            move |p| {
                if p.contains(ASKED) {
                    // Asked again after the owner settled it: the owner's final word is in the judge's log (in this
                    // prompt, or told it in an earlier one of the same session).
                    if log(&jdb, jplan).unwrap().iter().any(|e| {
                        e.kind == "owner"
                            && e.text.contains(
                                "the owner settled \"keep the old orders or start clean\"",
                            )
                    }) {
                        return Some(
                            json!({"verdict": "decided", "answer": "start clean", "why": "the owner's final word",
                                   "rests_on": "the owner's answer in the log"})
                            .to_string(),
                        );
                    }
                    return Some(
                        json!({"verdict": "ask_owner", "problem": "keep the old orders or start clean",
                               "checked": "the brief and the database", "options": ["keep them", "start clean"],
                               "recommended": 2})
                        .to_string(),
                    );
                }
                if p.contains("QUESTION (consultation)") {
                    assert!(
                        p.contains("The owner asks:\nwhat does keeping them break?"),
                        "{p}"
                    );
                    return Some(
                        json!({"verdict": "decided", "answer": "Keeping them leaves 40 test orders in the reports.",
                               "why": "the reports count every order"})
                        .to_string(),
                    );
                }
                if p.contains("QUESTION (") {
                    return None;
                }
                // The reader of the owner's replies.
                if p.contains("The owner's reply:\nwhat does keeping them break?") {
                    return Some(r#"{"meaning": "talk"}"#.into());
                }
                if p.contains("The owner's reply:\nthe clean one") {
                    return Some(r#"{"meaning": "answer", "answer": 1}"#.into());
                }
                if p.contains("The owner's reply:\nyes") {
                    return Some(r#"{"meaning": "confirm"}"#.into());
                }
                None
            },
            move |n, _, prompt, t| {
                if prompt.contains("The plan's judge answers your question") {
                    assert!(prompt.contains("start clean"), "{prompt}");
                    ready(n, t, &root);
                    return;
                }
                if prompt.contains("This is the owner's final word") {
                    assert!(prompt.contains("pick: start clean"), "{prompt}");
                }
                t.run_tool("ask_judge", &json!({"question": "keep the old orders?"}))
                    .unwrap();
            },
        );
        let r = run(&w);
        assert_eq!(r.set_aside.len(), 1, "{r:?}");
        let b = db::blockers_open(&w.db, w.plan).unwrap().pop().unwrap();
        // The card: the judge's pick first, what it checked.
        assert_eq!(b.detail["options"], json!(["start clean", "keep them"]));
        let step = db::steps(&w.db, w.plan).unwrap().pop().unwrap();
        let q = blockers::question(&b, &step);
        assert!(
            q.contains("1) pick: start clean (recommended)  2) pick: keep them"),
            "{q}"
        );
        assert!(q.contains("The plan's judge already checked: "), "{q}");

        // The owner asks back: the judge answers; nothing changes.
        assert_eq!(
            owner_says(&w, "what does keeping them break?"),
            Reply::Ask("Keeping them leaves 40 test orders in the reports.".into())
        );
        // The owner picks, and confirms the card.
        assert!(matches!(owner_says(&w, "the clean one"), Reply::Card(_)));
        let done = owner_says(&w, "yes");
        assert!(matches!(done, Reply::Resolved(_)), "{done:?}");
        assert!(db::blockers_open(&w.db, w.plan).unwrap().is_empty());
        // The owner's final word: in the judge's log, in the step's facts.
        let log = log(&w.db, w.plan).unwrap();
        assert!(
            log.iter()
                .any(|e| e.kind == "owner" && e.text.contains("pick: start clean")),
            "{log:?}"
        );
        let facts = db::facts(&w.db, w.plan).unwrap();
        assert!(
            facts
                .iter()
                .any(|f| blockers::owner_said(f) && f.text.contains("start clean")),
            "{facts:?}"
        );

        // The next run: the step goes on in the session that waited, with the owner's word; the same question
        // asked again is answered by the judge from it.
        let blocked = db::attempts(&w.db, step.id).unwrap().pop().unwrap();
        assert_eq!(blocked.outcome, "blocked");
        let before = w.env.requests().len();
        let r = run_as(&w, "run-asks-2");
        assert_eq!(r.done, vec!["1"], "{r:?}");
        let work: Vec<_> = w.env.requests()[before..]
            .iter()
            .filter(|r| r.mode != "plan")
            .cloned()
            .collect();
        assert_eq!(
            work[0].session_id.as_deref(),
            Some(blocked.session_id.as_str()),
            "{work:?}"
        );
    }

    /// Step 52b: an agent's question waits for a judge that does not answer; when it is back, its answer goes to the
    /// step's session and the step goes on (the agent never decides alone, and nothing goes to the owner).
    #[test]
    fn an_agents_question_waits_for_the_judge_and_goes_on_with_its_answer() {
        let w = w(&["1"]);
        *w.env.judge_silent.lock().unwrap() = true;
        let root = w.root.clone();
        let silent = Arc::new(AtomicBool::new(true));
        let s2 = silent.clone();
        script(
            &w,
            move |p| {
                if !p.contains(ASKED) {
                    return p.contains("QUESTION (").then(|| {
                        json!({"verdict": "decided", "answer": "go on", "why": "test"}).to_string()
                    });
                }
                if s2.swap(false, Ordering::SeqCst) {
                    return None;
                }
                Some(
                    json!({"verdict": "decided", "answer": "green", "why": "the brand colour",
                           "rests_on": "the brief"})
                    .to_string(),
                )
            },
            move |n, turn, prompt, t| {
                if turn == 1 {
                    t.run_tool(
                        "step_blocked",
                        &json!({"kind": "decision", "need": "blue or green buttons", "tried": "the brief", "options": ["blue", "green"]}),
                    )
                    .unwrap();
                    return;
                }
                assert!(prompt.contains("green"), "{prompt}");
                ready(n, t, &root);
            },
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(outcomes(&w, "1"), vec!["asked_judge", "done"]);
        assert!(db::blockers(&w.db, w.plan).unwrap().is_empty());
        assert_eq!(events(&w, crate::plan::v2::run::JUDGE_WAIT_EVENT).len(), 1);
        assert_eq!(events(&w, crate::plan::v2::run::JUDGE_BACK_EVENT).len(), 1);
        assert!(w.env.inbox().is_empty());
    }

    /// Step 53 (found live on Zorin): the owner answered the step's question while its turn was still ending; the
    /// step is not set aside with the answer in hand, it goes on with it in the same run.
    #[test]
    fn an_answer_given_while_the_turn_ends_lets_the_step_go_on_in_the_same_run() {
        let w = w(&["1"]);
        let root = w.root.clone();
        let db2 = w.db.clone();
        let turns = Arc::new(std::sync::atomic::AtomicU32::new(0));
        script(
            &w,
            |_| None,
            move |n, _, _, t| {
                if turns.fetch_add(1, Ordering::SeqCst) == 0 {
                    t.run_tool(
                        "step_blocked",
                        &json!({"kind": "owner_action", "need": "the owner's fruit", "tried": "the brief",
                                "asks": "Which fruit do you pick?"}),
                    )
                    .unwrap();
                    // The owner answers at once, before the run reads the turn's end.
                    let b = db::blockers_open(&db2, 1).unwrap().pop().unwrap();
                    crate::plan::v2::blockers::choose(&db2, &db2, b.id, 0, "mango", Some(RUN))
                        .unwrap();
                    return;
                }
                ready(n, t, &root);
            },
        );
        let r = run(&w);
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert!(r.set_aside.is_empty(), "{r:?}");
        assert_eq!(outcomes(&w, "1"), vec!["blocked", "done"]);
        assert_eq!(events(&w, "step_goes_on").len(), 1);
    }

    struct NoForge;
    impl crate::plan::v2::report::Forge for NoForge {
        fn github(&self, _root: &Path) -> Result<String, String> {
            Err("this test project has no GitHub remote".into())
        }
        fn open_pr(
            &self,
            _root: &Path,
            _pr: &crate::plan::v2::report::PullRequest,
        ) -> Result<String, String> {
            Err("no PR in tests".into())
        }
    }

    /// Step 52: what the judge settled alone is listed in the report with what it rested on; the owner's overturn is
    /// the final word in the judge's log (the learning reads it), a fact of the step, a timeline line, and reaches the
    /// step at work at once.
    #[test]
    fn the_report_lists_what_the_judge_settled_alone_and_an_overturn_reaches_the_step_at_work() {
        let w = w(&["1"]);
        let root = w.root.clone();
        let controls = Arc::new(Controls::default());
        let (db, plan, cc) = (w.db.clone(), w.plan, controls.clone());
        let told = Arc::new(std::sync::Mutex::new(
            None::<crate::plan::v2::runjudge::Overturned>,
        ));
        let told2 = told.clone();
        w.env.set_agent(move |call| {
            if call.mode == "plan" {
                let result = call.prompt.contains(ASKED).then(|| {
                    json!({"verdict": "decided", "answer": "a table", "why": "later steps query single settings",
                           "rests_on": "memory: the owner keeps settings in tables"})
                    .to_string()
                });
                return AgentReply {
                    cost: Some(0.01),
                    result,
                    ..Default::default()
                };
            }
            let step = db::steps(&db, plan)
                .unwrap()
                .into_iter()
                .find(|s| s.status == Status::Working)
                .unwrap();
            let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
            if call.turn == 1 {
                t.run_tool(
                    "ask_judge",
                    &json!({"question": "one JSON row or a table for the settings?", "checked": "the brief"}),
                )
                .unwrap();
                return AgentReply::default();
            }
            if call.turn == 2 {
                // The run screen lists the judge's answer while the step works; the owner overturns it there.
                let j = crate::plan::v2::screen::screen(&db, plan).unwrap().judged;
                assert_eq!(j.len(), 1, "{j:?}");
                assert_eq!(j[0].overturned, "");
                let o = crate::plan::v2::runjudge::overturn(&db, plan, j[0].entry, "one JSON row", Some(&cc))
                    .unwrap();
                *told2.lock().unwrap() = Some(o);
                ready(&step.number, &t, &root);
                return AgentReply {
                    ticks: 2,
                    result: Some("Done.".into()),
                    ..Default::default()
                };
            }
            AgentReply {
                result: Some("Done.".into()),
                ..Default::default()
            }
        });
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(r.done, vec!["1"], "{r:?}");

        // The step at work heard the overturn at once, in its own session.
        let o = told.lock().unwrap().clone().unwrap();
        assert!(o.told, "{o:?}");
        let sent: Vec<String> = w.env.sent().into_iter().map(|(_, t)| t).collect();
        assert!(
            sent.iter()
                .any(|t| t.contains("The owner's final word: one JSON row")
                    && t.contains("one JSON row or a table for the settings?")
                    && t.contains("(it was: a table)")),
            "{sent:?}"
        );

        // The report: the question, the verdict, why, what it rested on and where from, and the overturn.
        let rep = crate::plan::v2::report::report(&w.db, w.plan, Some(RUN), &w.root, &NoForge)
            .unwrap()
            .unwrap();
        assert_eq!(
            rep.judged.len(),
            1,
            "only questions settled alone: {:?}",
            rep.judged
        );
        let d = &rep.judged[0];
        assert_eq!(d.step, "1");
        assert_eq!(d.kind, "agent_question");
        assert_eq!(d.about, "one JSON row or a table for the settings?");
        assert_eq!(d.answer, "a table");
        assert_eq!(d.why, "later steps query single settings");
        assert_eq!(d.rests_on, "memory: the owner keeps settings in tables");
        assert_eq!(d.from, "memory");
        assert_eq!(d.by, "judge-big");
        assert_eq!(d.overturned, "one JSON row");

        // The owner's final word in the judge's log, as the learning reads it (need and word apart).
        let owner: Vec<_> = crate::plan::v2::runjudge::log(&w.db, w.plan)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "owner")
            .collect();
        assert_eq!(owner.len(), 1, "{owner:?}");
        assert_eq!(
            owner[0].data["need"],
            "one JSON row or a table for the settings?"
        );
        assert_eq!(owner[0].data["word"], "one JSON row");
        assert_eq!(owner[0].data["overturns"], d.entry);
        assert!(owner[0].line(&[]).contains("FINAL"));
        let line = events(&w, crate::plan::v2::runjudge::OVERTURN_EVENT);
        assert_eq!(line.len(), 1);
        assert_eq!(line[0].data["told"], true);
        let facts = db::facts(&w.db, w.plan).unwrap();
        assert!(
            facts.iter().any(|f| f.text.contains(
                "The owner's answer: one JSON row or a table for the settings?: one JSON row"
            )),
            "{facts:?}"
        );

        // After the run: a step not at work is not told (its next session reads the log and the facts); the newest
        // overturn is the one shown. Nothing to overturn, or no words, is refused.
        let again = crate::plan::v2::runjudge::overturn(
            &w.db,
            w.plan,
            d.entry,
            "a table after all",
            Some(&controls),
        )
        .unwrap();
        assert!(!again.told);
        let j = crate::plan::v2::runjudge::judged(&w.db, w.plan, None).unwrap();
        assert_eq!(j[0].overturned, "a table after all");
        assert!(crate::plan::v2::runjudge::overturn(&w.db, w.plan, d.entry, "  ", None).is_err());
        assert!(crate::plan::v2::runjudge::overturn(&w.db, w.plan, 9999, "x", None).is_err());
    }

    /// Step 52a: what the owner says in the run chat reaches the plan's judge: its answer the words go against shows
    /// overturned, and what the plan's other steps must follow reaches the next step's packet as the owner's final
    /// word for the whole plan.
    #[test]
    fn the_owners_run_chat_words_reach_the_judge_which_overturns_its_answer_and_passes_them_on() {
        let w = w(&["1", "2"]);
        let root = w.root.clone();
        let controls = Arc::new(Controls::default());
        let (db, plan, cc) = (w.db.clone(), w.plan, controls.clone());
        let jdb = w.db.clone();
        let chat_seen = Arc::new(AtomicBool::new(false));
        let seen = chat_seen.clone();
        let step2_prompt = Arc::new(std::sync::Mutex::new(String::new()));
        let p2 = step2_prompt.clone();
        w.env.set_agent(move |call| {
            if call.mode == "plan" {
                let result = if call.prompt.contains("QUESTION (owner_chat)") {
                    seen.store(true, Ordering::SeqCst);
                    let j = crate::plan::v2::runjudge::judged(&jdb, plan, None).unwrap();
                    assert!(call.prompt.contains("keep the settings in one JSON row"), "{}", call.prompt);
                    assert!(call.prompt.contains(&format!("#{} step 1", j[0].entry)), "{}", call.prompt);
                    Some(
                        json!({"verdict": "decided", "answer": "one JSON row, not a table",
                               "overturns": [j[0].entry],
                               "pass_on": "keep the settings in one JSON row in every step"})
                        .to_string(),
                    )
                } else if call.prompt.contains(ASKED) {
                    Some(
                        json!({"verdict": "decided", "answer": "a table", "why": "later steps query settings",
                               "rests_on": "step 2's goal"})
                        .to_string(),
                    )
                } else {
                    None
                };
                return AgentReply {
                    cost: Some(0.01),
                    result,
                    ..Default::default()
                };
            }
            let step = db::steps(&db, plan)
                .unwrap()
                .into_iter()
                .find(|s| s.status == Status::Working)
                .unwrap();
            let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
            if step.number == "1" && call.turn == 1 {
                t.run_tool(
                    "ask_judge",
                    &json!({"question": "one JSON row or a table for the settings?", "checked": "the brief"}),
                )
                .unwrap();
                return AgentReply::default();
            }
            if step.number == "1" {
                cc.owner_message("no, keep the settings in one JSON row, in every step");
                ready("1", &t, &root);
                return AgentReply {
                    ticks: 2,
                    result: Some("Done.".into()),
                    ..Default::default()
                };
            }
            if p2.lock().unwrap().is_empty() {
                *p2.lock().unwrap() = t.run_tool("step_get", &json!({})).unwrap();
            }
            ready(&step.number, &t, &root);
            AgentReply {
                result: Some("Done.".into()),
                ..Default::default()
            }
        });
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(r.done, vec!["1", "2"], "{r:?}");
        assert!(
            chat_seen.load(Ordering::SeqCst),
            "the judge read the chat words"
        );

        // The words are the owner's final word in the judge's log, kept as the learning reads them.
        let owner: Vec<_> = crate::plan::v2::runjudge::log(&w.db, w.plan)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "owner")
            .collect();
        assert_eq!(owner.len(), 1, "{owner:?}");
        assert_eq!(
            owner[0].data["word"],
            "no, keep the settings in one JSON row, in every step"
        );
        assert_eq!(owner[0].data["chat"], true);

        // The judge's own answer shows overturned by the chat words; the chat question itself is not listed.
        let j = crate::plan::v2::runjudge::judged(&w.db, w.plan, Some(RUN)).unwrap();
        assert_eq!(j.len(), 1, "{j:?}");
        assert_eq!(j[0].answer, "a table");
        assert_eq!(
            j[0].overturned,
            "no, keep the settings in one JSON row, in every step"
        );

        // Passed on: step 2's packet (step_get) has it as the owner's word for the whole plan.
        let p = step2_prompt.lock().unwrap().clone();
        assert!(
            p.contains("the owner's own words for the whole plan, given in the run chat")
                && p.contains("keep the settings in one JSON row in every step"),
            "{p}"
        );
        let read = events(&w, crate::plan::v2::runjudge::CHAT_READ_EVENT);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].data["given"], true);
        assert!(
            read[0]
                .reason
                .contains("Saved for this plan: keep the settings in one JSON row in every step"),
            "{}",
            read[0].reason
        );
        let passed = events(&w, crate::plan::v2::runjudge::PASSED_ON_EVENT);
        assert_eq!(passed.len(), 1);
        assert!(
            passed[0].reason.starts_with("Saved for this plan: "),
            "{}",
            passed[0].reason
        );
    }

    /// Step 52b: the owner's chat words are in the judge's log at once; a judge that does not answer is waited for,
    /// and it reads them when it is back (each word read once).
    #[test]
    fn the_chat_words_wait_for_the_judge_and_are_read_when_it_is_back() {
        let w = w(&["1"]);
        *w.env.judge_silent.lock().unwrap() = true;
        let root = w.root.clone();
        let controls = Arc::new(Controls::default());
        let (db, plan, cc) = (w.db.clone(), w.plan, controls.clone());
        let chat_asks = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let ca = chat_asks.clone();
        w.env.set_agent(move |call| {
            if call.mode == "plan" {
                if !call.prompt.contains("QUESTION (owner_chat)") {
                    return AgentReply {
                        cost: Some(0.01),
                        result: call.prompt.contains("QUESTION (").then(|| {
                            json!({"verdict": "decided", "answer": "go on", "why": "test"})
                                .to_string()
                        }),
                        ..Default::default()
                    };
                }
                let result = call.prompt.contains("QUESTION (owner_chat)").then(|| {
                    assert!(
                        call.prompt.contains("use tabs, not spaces"),
                        "{}",
                        call.prompt
                    );
                    if ca.fetch_add(1, Ordering::SeqCst) == 0 {
                        return String::new();
                    }
                    json!({"verdict": "decided", "answer": "tabs", "overturns": [],
                           "pass_on": "use tabs, not spaces, in every step"})
                    .to_string()
                });
                return AgentReply {
                    cost: Some(0.01),
                    result,
                    ..Default::default()
                };
            }
            let step = db::steps(&db, plan)
                .unwrap()
                .into_iter()
                .find(|s| s.status == Status::Working)
                .unwrap();
            let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
            cc.owner_message("use tabs, not spaces");
            ready("1", &t, &root);
            AgentReply {
                ticks: 2,
                result: Some("Done.".into()),
                ..Default::default()
            }
        });
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join(".data/jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "test-model",
        );
        cfg.judge_model = "judge-big".into();
        let r = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        assert_eq!(r.done, vec!["1"], "{r:?}");
        assert_eq!(chat_asks.load(Ordering::SeqCst), 2);
        let owner: Vec<_> = crate::plan::v2::runjudge::log(&w.db, w.plan)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "owner")
            .collect();
        assert_eq!(owner.len(), 1);
        assert!(
            crate::plan::v2::runjudge::chat_unread(&w.db, w.plan)
                .unwrap()
                .is_empty(),
            "read once"
        );
        let read = events(&w, crate::plan::v2::runjudge::CHAT_READ_EVENT);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].data["given"], true);
        assert_eq!(
            events(&w, crate::plan::v2::runjudge::PASSED_ON_EVENT).len(),
            1
        );
        assert_eq!(events(&w, crate::plan::v2::run::JUDGE_WAIT_EVENT).len(), 1);
        assert_eq!(events(&w, crate::plan::v2::run::JUDGE_BACK_EVENT).len(), 1);
    }
}

#[test]
fn review_doctor_and_fresh_eyes_lines_reach_the_judge_and_the_timeline_stays() {
    let w = world();
    let two = step(&w, "2");
    let j = judge(&w, "m-big");
    j.ask(Some("run-1"), Some(&two), "blocked", "which fruit?", "")
        .unwrap();
    let before = db::timeline(&w.db, w.plan, 0).unwrap().len();
    for (ev, why) in [
        (
            crate::plan::v2::review::MISSING_EVENT,
            "requirement 1 is not done: no test",
        ),
        (
            crate::plan::v2::doctor::DIAGNOSIS_EVENT,
            "the port is taken",
        ),
        (
            crate::plan::v2::loopguard::FRESH_EYES_EVENT,
            "a new session takes over",
        ),
    ] {
        db::timeline_add(
            &w.db,
            w.plan,
            Some("run-1"),
            Some(two.id),
            "runner",
            ev,
            why,
            &json!({}),
        )
        .unwrap();
    }
    assert_eq!(db::timeline(&w.db, w.plan, 0).unwrap().len(), before + 3);
    j.ask(
        Some("run-1"),
        Some(&two),
        "step_done",
        "is step 2 done?",
        "",
    )
    .unwrap();
    let p = &w.env.requests()[1].prompt;
    assert!(
        p.contains("[review step 2] requirement 1 is not done"),
        "{p}"
    );
    assert!(p.contains("[doctor step 2] the port is taken"), "{p}");
    assert!(
        p.contains("[fresh_eyes step 2] a new session takes over"),
        "{p}"
    );
    let kinds: Vec<String> = log(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(kinds.contains(&"review".to_string()));
}

/// Slim runner (dirova run 2026-12-16): a Fable judge was 30% of the spend. With no pick the judge runs on the
/// agent's Opus-tier model; Fable only when the owner picks it.
#[test]
fn the_judge_runs_on_opus_unless_the_owner_picks_another_model() {
    use crate::plan::routing::AgentModel;
    let m = |id: &str| AgentModel {
        id: id.into(),
        label: id.into(),
        price: None,
    };
    let models = vec![
        m("claude-fable-5-2"),
        m("claude-opus-5-5"),
        m("claude-sonnet-5-5"),
    ];
    assert_eq!(pick_model(None, &models, "", "run"), "claude-opus-5-5");
    assert_eq!(
        pick_model(Some("claude-fable-5-2"), &models, "", "run"),
        "claude-fable-5-2"
    );
    let no_opus = vec![m("gpt-big"), m("gpt-small")];
    assert_eq!(pick_model(None, &no_opus, "", "run"), "gpt-big");
}

/// PLAN-SLIM step 7: a fresh judge session on a long plan reads a short case and a short record, not the whole case
/// pasted in; it is told where the rest is (the plan file, the plan's notes folder, the step's notes, its own log and
/// index) and the owner's own words stay whole.
#[test]
fn a_fresh_judge_reads_a_short_case_and_record_and_is_told_where_the_rest_is() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    for i in 0..300 {
        std::fs::write(root.join(format!("f{i:04}.txt")), "x").unwrap();
    }
    std::fs::write(root.join("AGENTS.md"), "Rule: keep it plain.\n".repeat(400)).unwrap();
    let long = "a detail line that goes on and on about the work in this step ".repeat(8);
    let mut text = String::from("# Long plan\n\nGoal: many steps.\n\n## Work\n\n");
    for i in 1..=40 {
        text.push_str(&format!(
            "- [ ] **{i}. Step number {i}**\n  - {long}\n  - {long}\n  - Validate: file `a{i}.txt` exists\n\n"
        ));
    }
    let db = Db::open_in_memory().unwrap();
    let plan = import::import_v1(&db, "p1", "PLAN.md", &text, None)
        .unwrap()
        .id;
    let env = FakeEnv::new();
    env.set_agent(|_| AgentReply {
        result: Some(DECIDED.into()),
        ..Default::default()
    });
    let w = World {
        _dir: dir,
        root,
        db,
        plan,
        env,
        setup: TurnSetup {
            provider: "codex".into(),
            ..Default::default()
        },
    };
    let one = step(&w, "1");
    let owner_words = format!(
        "use the blue theme everywhere {}",
        "and keep it so ".repeat(30)
    );
    db::fact_add(&w.db, w.plan, None, OWNER_FACT, &owner_words, "").unwrap();
    for i in 0..60 {
        db::timeline_add(
            &w.db,
            w.plan,
            Some("run-1"),
            Some(one.id),
            "runner",
            "sent_back",
            &format!("round {i}: {}", "the reason is long ".repeat(20)),
            &json!({}),
        )
        .unwrap();
        note(
            &w.db,
            w.plan,
            Some("run-1"),
            Some(one.id),
            "event",
            &format!("event {i}: {}", "what happened ".repeat(100)),
        )
        .unwrap();
    }
    let j = judge(&w, "m-big");
    j.ask(
        Some("run-1"),
        Some(&one),
        "step_verdict",
        "is step 1 done?",
        "check 1 passed",
    )
    .unwrap();
    let p = &w.env.requests()[0].prompt;
    eprintln!("fresh judge prompt: {} chars", p.len());
    assert!(p.len() < 20_000, "{} chars: {p}", p.len());
    assert!(p.contains(&owner_words), "the owner's words whole: {p}");
    assert!(p.contains("round 59"), "the newest of what happened: {p}");
    assert!(!p.contains("f0123.txt"), "no file map pasted: {p}");
    assert!(!p.contains("Rule: keep it plain."), "no rules pasted: {p}");
    for path in [
        ".jagnar/plan-logs/PLAN/",
        "steps/1.details.md",
        "judge-log.txt",
        "index.md",
    ] {
        assert!(p.contains(path), "names {path}: {p}");
    }
    assert!(p.contains("QUESTION (step_verdict)") && p.contains("check 1 passed"));
}

/// dirova 2026-12-17: a judge session past `SESSION_LIMIT` is not resumed (it re-read 154k tokens on every call); a new
/// one reads the record, and the change is in the log. A small session is still resumed.
#[test]
fn a_judge_session_past_its_limit_is_replaced_by_one_that_reads_the_record() {
    let w = world();
    let one = step(&w, "1");
    let usage = |cached: u64| {
        json!({"type": "assistant", "message": {"usage": {"input_tokens": 10, "cache_read_input_tokens": cached,
            "cache_creation_input_tokens": 0}}})
        .to_string()
    };
    let small = usage(SESSION_LIMIT / 2);
    let big = usage(SESSION_LIMIT + 1000);
    let turns = std::sync::atomic::AtomicUsize::new(0);
    w.env.set_agent(move |_| {
        let n = turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        AgentReply {
            result: Some(DECIDED.into()),
            // First turn small, second big, third (the new session) small again.
            lines: vec![if n == 1 { big.clone() } else { small.clone() }],
            ..Default::default()
        }
    });
    let j = judge(&w, "m-big");
    for q in ["done?", "still done?", "and now?"] {
        j.ask(Some("run-1"), Some(&one), "step_done", q, "")
            .unwrap();
    }
    let reqs = w.env.requests();
    assert!(reqs[1].session_id.is_some(), "a small session is resumed");
    assert_eq!(reqs[2].session_id, None, "a session past the limit is not");
    assert!(reqs[2].prompt.contains("YOUR RECORD"));
    let log = log(&w.db, w.plan).unwrap();
    assert!(log.iter().any(|e| e.kind == "session"
        && e.text.contains("reached")
        && e.text.contains(&format!("limit {}k", SESSION_LIMIT / 1000))));
}

/// A judge session idle past `IDLE_LIMIT_MS` (its prompt cache gone cold) starts anew from the record; one used
/// recently is resumed.
#[test]
fn a_judge_session_idle_past_the_cache_life_starts_anew() {
    use crate::plan::env::RunEnv;
    let w = world();
    let one = step(&w, "1");
    let now = w.env.now_ms();
    let line = move |ago_ms: i64| {
        let at = jiff::Timestamp::from_millisecond(now - ago_ms).unwrap();
        json!({"type": "assistant", "timestamp": at.to_string(),
            "message": {"usage": {"input_tokens": 10, "cache_read_input_tokens": 20_000}}})
        .to_string()
    };
    let turns = std::sync::atomic::AtomicUsize::new(0);
    w.env.set_agent(move |_| {
        let n = turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        AgentReply {
            result: Some(DECIDED.into()),
            // First turn: a minute ago; second: two hours ago (idle); third: a minute ago.
            lines: vec![line(if n == 1 { 2 * IDLE_LIMIT_MS } else { 60_000 })],
            ..Default::default()
        }
    });
    let j = judge(&w, "m-big");
    for q in ["done?", "still done?", "and now?"] {
        j.ask(Some("run-1"), Some(&one), "step_done", q, "")
            .unwrap();
    }
    let reqs = w.env.requests();
    assert!(reqs[1].session_id.is_some(), "a recent session is resumed");
    assert_eq!(reqs[2].session_id, None, "an idle one is not");
    assert!(reqs[2].prompt.contains("YOUR RECORD"));
    let log = log(&w.db, w.plan).unwrap();
    assert!(
        log.iter()
            .any(|e| e.kind == "session" && e.text.contains("idle 120 minutes"))
    );
}

/// OWNER 2026-12-17: the reviews' model is the owner's pick on the start screen; else Sonnet on Claude Code; else the
/// agent's least costly listed model.
#[test]
fn the_reviews_model_is_the_owners_pick_else_sonnet_else_the_least_costly() {
    use crate::plan::routing::AgentModel;
    let m = |id: &str| AgentModel {
        id: id.into(),
        label: id.into(),
        price: None,
    };
    let claude = TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    let codex = TurnSetup {
        provider: "codex".into(),
        ..Default::default()
    };
    let listed = vec![
        m("claude-opus-5-5"),
        m("claude-sonnet-5-5"),
        m("claude-haiku-5-5"),
    ];
    assert_eq!(
        pick_review_model(Some("claude-opus-5-5"), &claude, &listed),
        "claude-opus-5-5"
    );
    assert_eq!(
        pick_review_model(None, &claude, &listed),
        "claude-sonnet-5-5"
    );
    assert!(pick_review_model(Some(" "), &claude, &[]).contains("sonnet"));
    assert_eq!(
        pick_review_model(None, &codex, &[m("gpt-big"), m("gpt-mini")]),
        "gpt-mini"
    );
    assert_eq!(pick_review_model(None, &codex, &[]), "");
}

/// PLAN-JUDGE-CHAT step 2: the judge's answer to the owner's words, as `chat_apply` reads it.
fn chat_answer(raw: Value) -> Asked {
    Asked {
        verdict: Verdict::Decided {
            answer: "go on".into(),
            why: String::new(),
            rests_on: String::new(),
        },
        by: "m-big".into(),
        cost: 0.0,
        entry: 0,
        still_open: Vec::new(),
        raw,
    }
}

fn plan_events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

/// PLAN-JUDGE-CHAT step 2: owner words about a step at work whose agent has not got them reach that step's live
/// session through its controls; the judge log and the timeline say "Told step N: ...", and after the agent's next
/// reply "Step N: <what it did>", once.
#[test]
fn the_judge_tells_the_step_at_work_the_owners_words_and_logs_its_reply() {
    use crate::plan::turn::Controls;
    let w = world();
    let (one, two) = (step(&w, "1"), step(&w, "2"));
    let j = judge(&w, "m-big");
    let (c1, c2) = (Controls::default(), Controls::default());
    let at_work = vec![
        AtWork {
            step: one.clone(),
            lane: Some(1),
            controls: &c1,
        },
        AtWork {
            step: two.clone(),
            lane: Some(2),
            controls: &c2,
        },
    ];
    chat_record(
        &j,
        Some("run-1"),
        &one,
        &["the fruit is a pear".into()],
        false,
    )
    .unwrap();
    let unread = chat_unread(&w.db, w.plan).unwrap();
    let ask = chat_ask(&w.db, w.plan, &unread, &at_work).unwrap();
    assert!(
        ask.evidence.contains("Steps at work now"),
        "{}",
        ask.evidence
    );
    assert!(
        ask.evidence.contains("step 2 (lane 2): The owner's fruit")
            && ask.evidence.contains("has not got these words"),
        "{}",
        ask.evidence
    );
    let a = chat_answer(
        json!({"verdict": "decided", "answer": "the fruit is a pear", "overturns": [],
        "pass_on": "", "tell": [{"step": "2", "words": "write pear in fruit.txt, not apple"}], "which": ""}),
    );
    let taken = chat_apply(&j, Some("run-1"), &one, &ask, &a).unwrap();
    assert_eq!(
        taken.tell,
        vec![(
            "2".to_string(),
            "write pear in fruit.txt, not apple".to_string()
        )]
    );
    let told = tell_steps(&j, Some("run-1"), &one, &ask, &taken, &at_work).unwrap();
    assert_eq!(told, vec!["2".to_string()]);
    // Step 2's live session gets the words as they are; step 1's gets nothing.
    let sent = c2.take_told();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].contains("write pear in fruit.txt, not apple") && sent[0].contains("step 2"),
        "{}",
        sent[0]
    );
    assert!(c1.take_told().is_empty());
    let lines = plan_events(&w, TOLD_STEP_EVENT);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        lines[0].reason,
        "Told step 2: write pear in fruit.txt, not apple"
    );
    assert_eq!(lines[0].step_id, Some(two.id));
    assert_eq!(lines[0].actor, "judge");
    assert!(
        log(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|e| e.kind == "event" && e.data["told_step"] == json!(two.id)),
        "the judge's own log has it"
    );

    // The agent's next reply: one short line, once.
    assert!(!told_reply(&w.db, w.plan, Some("run-1"), &one, "Done.").unwrap());
    assert!(
        told_reply(
            &w.db,
            w.plan,
            Some("run-1"),
            &two,
            "\nChanged fruit.txt to pear.\nThe tests pass."
        )
        .unwrap()
    );
    assert!(!told_reply(&w.db, w.plan, Some("run-1"), &two, "Done again.").unwrap());
    let did = plan_events(&w, STEP_DID_EVENT);
    assert_eq!(did.len(), 1, "{did:?}");
    assert_eq!(did[0].reason, "Step 2: Changed fruit.txt to pear.");
    assert_eq!(did[0].step_id, Some(two.id));

    // Live proof (Mac 2026-12-30): a reply that opens with a bare status left from its last turn ("Handed over") is
    // shown by the line that says what the agent did.
    crate::plan::v2::db::timeline_add(
        &w.db,
        w.plan,
        Some("run-1"),
        Some(two.id),
        "judge",
        TOLD_STEP_EVENT,
        "Told step 2: add a total line",
        &json!({}),
    )
    .unwrap();
    assert!(
        told_reply(
            &w.db,
            w.plan,
            Some("run-1"),
            &two,
            "Handed over\n\nI added the last line to out/report.txt as the owner asked."
        )
        .unwrap()
    );
    let did = plan_events(&w, STEP_DID_EVENT);
    assert_eq!(
        did.last().unwrap().reason,
        "Step 2: I added the last line to out/report.txt as the owner asked."
    );
}

/// PLAN-JUDGE-CHAT step 2: words the step's agent already has are not sent again, a step not at work is told nothing,
/// and when the judge cannot tell which step is meant it asks the owner back.
#[test]
fn the_judge_sends_nothing_twice_and_asks_back_when_it_cannot_tell_the_step() {
    use crate::plan::turn::Controls;
    let w = world();
    let (one, two) = (step(&w, "1"), step(&w, "2"));
    let j = judge(&w, "m-big");
    let (c1, c2) = (Controls::default(), Controls::default());
    let at_work = vec![
        AtWork {
            step: one.clone(),
            lane: Some(1),
            controls: &c1,
        },
        AtWork {
            step: two.clone(),
            lane: Some(2),
            controls: &c2,
        },
    ];
    chat_record(&j, Some("run-1"), &one, &["make it shorter".into()], true).unwrap();
    let unread = chat_unread(&w.db, w.plan).unwrap();
    let ask = chat_ask(&w.db, w.plan, &unread, &at_work).unwrap();
    assert!(
        ask.evidence
            .contains("step 1 (lane 1): Two files; its agent already has"),
        "{}",
        ask.evidence
    );
    let a = chat_answer(
        json!({"verdict": "decided", "answer": "shorter", "overturns": [], "pass_on": "",
        "tell": [{"step": "1", "words": "make it shorter"}, {"step": "5", "words": "make it shorter"}],
        "which": "Which step should be shorter: step 1 or step 2?"}),
    );
    let taken = chat_apply(&j, Some("run-1"), &one, &ask, &a).unwrap();
    assert_eq!(
        taken.which,
        "Which step should be shorter: step 1 or step 2?"
    );
    let told = tell_steps(&j, Some("run-1"), &one, &ask, &taken, &at_work).unwrap();
    assert!(told.is_empty(), "{told:?}");
    assert!(c1.take_told().is_empty() && c2.take_told().is_empty());
    assert!(plan_events(&w, TOLD_STEP_EVENT).is_empty());
    let asks = plan_events(&w, ASKS_WHICH_EVENT);
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert_eq!(
        asks[0].reason,
        "The judge asks: Which step should be shorter: step 1 or step 2?"
    );
    // A "which" outside a decided answer, or with nothing at work, takes nothing.
    let none = chat_ask(&w.db, w.plan, &unread, &[]).unwrap();
    assert!(
        none.evidence.contains("no step is at work"),
        "{}",
        none.evidence
    );
}
