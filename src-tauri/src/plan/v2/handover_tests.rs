//! The structured handover: its parts, the runner's record, the small model's check, and the run loop that hands a
//! step over to a new session (V-10), with a scripted agent in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{NewGrant, NewStep, Status};
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::{Path, PathBuf};

const RUN: &str = "run-handover-1";
const SMALL: &str = "claude-haiku-5-5";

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
    let mut brief = db::Brief {
        goal: "A file that says done".into(),
        ..Default::default()
    };
    brief.not_doing.push("no own web server".into());
    db::plan_set_brief(&db, plan, &brief).unwrap();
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
            title: "Write the file".into(),
            goal: "1.txt says done".into(),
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

fn usage(context: u64) -> String {
    json!({"type": "assistant", "message": {"usage": {"input_tokens": 10, "cache_read_input_tokens": context}}}).to_string()
}

fn tools(w_db: &Db, root: &Path, step_id: i64, call: &AgentCall) -> RunTools {
    RunTools::new(w_db.clone(), root, RUN, step_id, call.session_id).unwrap()
}

/// The scripted world: `check` answers the small model's handover checks (by their prompt), `work` is the step's
/// agent (step id, the call, the project folder, its runner tools).
fn script(
    w: &World,
    check: impl Fn(&str) -> String + Send + Sync + 'static,
    work: impl Fn(&AgentCall, &Path, &RunTools) -> AgentReply + Send + Sync + 'static,
) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                result: Some(check(call.prompt)),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = tools(&db, &root, step.id, call);
        work(call, &root, &t)
    });
}

fn run(w: &World) -> RunReport {
    let controls = Controls::default();
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "claude-opus-5-5",
    );
    cfg.handover_limit = 100_000;
    run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn ready(t: &RunTools) {
    t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "1.txt says done", "proof": "check"}]}))
        .unwrap();
}

/// The text after "Next action: " in a prompt (the new session reads its first move from it).
fn next_action(prompt: &str) -> Option<String> {
    prompt
        .lines()
        .find_map(|l| l.strip_prefix("Next action: "))
        .map(|s| s.trim().to_string())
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

#[test]
fn the_request_asks_for_all_eight_parts_like_the_chats_handover() {
    let r = request();
    assert!(
        r.starts_with(REQUEST_MARK) && r.contains("{context}k tokens"),
        "{r}"
    );
    assert!(
        r.contains("Finish the edit you are making") && r.contains("do not start anything new"),
        "{r}"
    );
    assert!(r.contains("handover_write"));
    for (k, l) in HANDOVER_PARTS {
        assert!(
            r.contains(&format!("{l}: {}", hint(k))),
            "{l} missing in {r}"
        );
    }
    let back = send_back("Done so far names 2.txt, which the diff does not show");
    assert!(
        back.contains("not right yet: Done so far names 2.txt") && back.contains("handover_write"),
        "{back}"
    );
}

#[test]
fn the_code_names_a_missing_goal_check_or_next_action_itself() {
    assert_eq!(
        missing_parts(&json!({"goal_check": "g", "next_action": "n"})),
        None
    );
    assert_eq!(
        missing_parts(&json!({"goal_check": "g", "next_action": "  "})).unwrap(),
        "it has no Next action"
    );
    assert_eq!(
        missing_parts(&json!({})).unwrap(),
        "it has no Goal check and no Next action"
    );
    // A list counts as text.
    assert_eq!(
        missing_parts(&json!({"goal_check": ["a", "b"], "next_action": ["x"]})),
        None
    );
}

#[test]
fn the_models_answer_is_read() {
    assert_eq!(parse_check(r#"{"ok": true}"#), Some((true, String::new())));
    assert_eq!(
        parse_check("Here:\n```json\n{\"ok\": false, \"gap\": \"no Next action\"}\n```"),
        Some((false, "no Next action".into()))
    );
    assert!(
        parse_check(r#"{"ok": false}"#)
            .unwrap()
            .1
            .contains("named no gap")
    );
    assert_eq!(parse_check("looks fine to me"), None);
    assert_eq!(parse_check(r#"{"ok": "yes"}"#), None);
}

#[test]
fn the_small_model_is_the_agents_smallest() {
    let setup = TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    assert_eq!(small_model(&setup, "claude-opus-5-5"), SMALL);
    let other = TurnSetup {
        provider: "codex".into(),
        ..Default::default()
    };
    assert_eq!(small_model(&other, "gpt-9"), "gpt-9");
}

#[test]
fn the_packet_is_brief_contract_handover_facts_checks_grants_with_the_runners_record() {
    let w = world();
    let s = add_step(&w);
    db::fact_add(
        &w.db,
        w.plan,
        None,
        "decision",
        "the file is plain text",
        "",
    )
    .unwrap();
    db::grant_add(
        &w.db,
        w.plan,
        &NewGrant {
            step_id: None,
            target_kind: "host",
            target: "basevm376",
            action: "read",
            granted_by: "owner",
            why: "",
        },
    )
    .unwrap();
    // A failed try as the loop guard records it.
    let a = db::attempt_start(&w.db, s.id, RUN, "m", "s1", "", 0).unwrap();
    let v = crate::plan::v2::run::Verdict {
        ok: false,
        stage: Some("checks"),
        failures: vec!["check 1 (1.txt contains \"done\") failed:\nno such file".into()],
        evidence: vec![],
        left_open: None,
        gate_key: None,
    };
    let j = crate::plan::v2::loopguard::judge(&w.db, RUN, &s, &a, &v, &[], 0).unwrap();
    db::attempt_finish(&w.db, a.id, "not_yet", 0, &j.fingerprint, 0.0).unwrap();
    let changed = vec![Changed {
        path: "1.txt".into(),
        kind: "added".into(),
        diff: "+++ b/1.txt\n+half\n+way\n".into(),
    }];
    let rec = record(&w.db, &s, &[], &changed).unwrap();
    assert_eq!(rec.diff, vec!["added 1.txt (+2 -0)"]);
    assert_eq!(rec.facts, vec!["- decision: the file is plain text"]);
    assert_eq!(rec.grants, vec!["- read host basevm376"]);
    assert_eq!(rec.tried.len(), 1);
    assert!(
        rec.tried[0].starts_with("checks failed: no such file [fingerprint "),
        "{:?}",
        rec.tried
    );
    assert_eq!(Record::from_json(&rec.to_json()), rec);

    let mut body = json!({"goal_check": "1.txt must say done", "tried_and_failed": "writing it by hand: typo", "next_action": "write done into 1.txt"});
    body["runner"] = rec.to_json();
    db::handover_add(&w.db, s.id, "s1", &body).unwrap();
    let p = packet(&w.db, s.id).unwrap();
    in_order(
        &p,
        &[
            "## Brief: goal\nA file that says done",
            "no own web server",
            "## This step\nStep 1: Write the file",
            "## Handover from the last session",
            "Goal check: 1.txt must say done",
            "Tried and failed: writing it by hand: typo",
            "Tried and failed (the runner's record):\n- checks failed",
            "Next action: write done into 1.txt",
            "Changed so far (the runner's diff since the step started):\n- added 1.txt (+2 -0)",
            "## Facts\n- decision: the file is plain text",
            "## Done when",
            "1.txt",
            "## Grants",
            "- read host basevm376",
        ],
    );
    // Empty parts are left out.
    assert!(!p.contains("Open questions"), "{p}");
}

fn review_of(w: &World, body: &Value) -> Review {
    let s = db::steps(&w.db, w.plan).unwrap().remove(0);
    let setup = TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    let rec = Record {
        diff: vec!["added 1.txt (+1 -0)".into()],
        ..Default::default()
    };
    review(
        &w.env,
        &setup,
        SMALL,
        &db::plan_get(&w.db, w.plan).unwrap().brief,
        &s,
        body,
        &rec,
        "+half\n",
        "",
    )
}

#[test]
fn the_small_model_compares_and_names_the_gap() {
    let w = world();
    add_step(&w);
    script(
        &w,
        |prompt| {
            if prompt.contains("2.txt") {
                r#"{"ok": false, "gap": "Done so far names 2.txt, which the diff does not show"}"#
                    .into()
            } else {
                r#"{"ok": true}"#.into()
            }
        },
        |_, _, _| AgentReply::default(),
    );
    let good = json!({"goal_check": "1.txt says done", "done_so_far": "1.txt started", "next_action": "finish 1.txt"});
    let r = review_of(&w, &good);
    assert!(r.ok && r.compared && r.gap.is_empty(), "{r:?}");
    assert_eq!(r.by, SMALL);
    let bad = json!({"goal_check": "1.txt says done", "done_so_far": "1.txt and 2.txt written", "next_action": "finish"});
    let r = review_of(&w, &bad);
    assert!(!r.ok && r.gap.contains("2.txt"), "{r:?}");
    // The question went to the small model, read-only, with the brief, the handover, the checks and the diff.
    let prompts = w.env.prompts();
    let (model, q) = prompts.last().unwrap();
    assert_eq!(model, SMALL);
    in_order(
        q,
        &[
            "claims work the diff doesn't show",
            "Brief: goal: A file that says done",
            "Brief: not doing: no own web server",
            "Done so far: 1.txt and 2.txt written",
            "Check results now",
            "added 1.txt (+1 -0)",
            "+half",
        ],
    );
    assert!(w.env.requests().iter().all(|r| r.mode == "plan"));
    // A missing Next action is named by the code, with no model asked.
    let asked = w.env.requests().len();
    let r = review_of(&w, &json!({"goal_check": "g"}));
    assert!(
        !r.ok && r.gap == "it has no Next action" && r.by == "runner",
        "{r:?}"
    );
    assert_eq!(w.env.requests().len(), asked);
}

#[test]
fn free_models_check_when_the_small_model_cannot_and_nothing_answering_does_not_hold_the_step() {
    let w = world();
    add_step(&w);
    w.env.set_agent(|_| AgentReply {
        result: Some("usage limit reached".into()),
        is_error: true,
        ..Default::default()
    });
    let body = json!({"goal_check": "g", "next_action": "n"});
    // No free models: taken, said as not compared.
    let r = review_of(&w, &body);
    assert!(
        r.ok && !r.compared && r.by.contains("could not answer"),
        "{r:?}"
    );
    // With free models set up, they check it.
    w.env.set_decide(|_| {
        Ok((
            "free-model".into(),
            r#"{"ok": false, "gap": "no file named"}"#.into(),
        ))
    });
    let s = db::steps(&w.db, w.plan).unwrap().remove(0);
    let mut setup = TurnSetup {
        provider: "claude-code".into(),
        ..Default::default()
    };
    setup.setups.insert("jagnar".into(), "{}".into());
    let r = review(
        &w.env,
        &setup,
        SMALL,
        &db::Brief::default(),
        &s,
        &body,
        &Record::default(),
        "",
        "",
    );
    assert!(
        !r.ok && r.gap == "no file named" && r.by.starts_with("free-model (free"),
        "{r:?}"
    );
}

/// V-10: the context fills up, the session writes its handover (sent back until it is right), and the new session
/// starts from brief → contract → handover → facts → checks → grants; its first move is the handover's Next action.
#[test]
fn v10_a_handover_keeps_the_next_action_and_the_new_session_continues_it() {
    let w = world();
    let s = add_step(&w);
    db::fact_add(
        &w.db,
        w.plan,
        None,
        "decision",
        "the file is plain text",
        "",
    )
    .unwrap();
    db::grant_add(
        &w.db,
        w.plan,
        &NewGrant {
            step_id: None,
            target_kind: "host",
            target: "basevm376",
            action: "read",
            granted_by: "owner",
            why: "",
        },
    )
    .unwrap();
    script(
        &w,
        |prompt| {
            if prompt.contains("2.txt") {
                r#"{"ok": false, "gap": "Done so far names 2.txt, which the diff does not show"}"#
                    .into()
            } else {
                r#"{"ok": true}"#.into()
            }
        },
        |call, root, t| {
            // The new session: its first move is the handover's Next action, read from its first message.
            if let Some(next) = next_action(call.prompt) {
                assert_eq!(next, "write done into 1.txt");
                t.run_tool("step_get", &json!({})).unwrap();
                std::fs::write(root.join("1.txt"), "done\n").unwrap();
                ready(t);
                return AgentReply::default();
            }
            match call.turn {
                // Half-way when the context fills up.
                1 => {
                    std::fs::write(root.join("1.txt"), "half\n").unwrap();
                    AgentReply {
                        lines: vec![usage(210_000)],
                        ..Default::default()
                    }
                }
                // Asked again: a handover that claims more than the diff shows.
                2 => {
                    assert!(
                        call.prompt.contains("no handover was written"),
                        "{}",
                        call.prompt
                    );
                    t.run_tool(
                        "handover_write",
                        &json!({"goal_check": "1.txt says done", "done_so_far": "1.txt and 2.txt written", "next_action": "write done into 1.txt"}),
                    )
                    .unwrap();
                    AgentReply::default()
                }
                // Sent back with the gap named: put right.
                _ => {
                    assert!(
                        call.prompt.contains("Done so far names 2.txt"),
                        "{}",
                        call.prompt
                    );
                    t.run_tool(
                        "handover_write",
                        &json!({
                            "goal_check": "1.txt says done",
                            "done_so_far": "1.txt started (says half)",
                            "in_progress": "1.txt",
                            "decisions": "plain text, no JSON",
                            "traps": "README.txt is not the step's file",
                            "next_action": "write done into 1.txt",
                        }),
                    )
                    .unwrap();
                    AgentReply::default()
                }
            }
        },
    );
    let report = run(&w);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
    // The request went into the running turn, with the context size.
    let sent = w.env.sent();
    assert!(
        sent.iter()
            .any(|(_, t)| t.starts_with(REQUEST_MARK) && t.contains("about 210k tokens")),
        "{sent:?}"
    );

    // Three turns in the first session, then a new session.
    let reqs: Vec<_> = w
        .env
        .requests()
        .into_iter()
        .filter(|r| r.mode != "plan")
        .collect();
    assert_eq!(reqs.len(), 4);
    assert_eq!(reqs[0].session_id, None);
    let first = reqs[1].session_id.clone().expect("the same session");
    assert_eq!(reqs[2].session_id.as_deref(), Some(first.as_str()));
    assert_eq!(reqs[3].session_id, None, "a new session goes on");
    assert!(
        w.env.stopped().contains(&first),
        "the old session is closed"
    );
    in_order(
        &reqs[3].prompt,
        &[
            "handed it over to you (its context reached about 210k tokens)",
            "A file that says done",
            "Step 1: Write the file",
            "Goal check: 1.txt says done",
            "Decisions: plain text, no JSON",
            "Traps: README.txt is not the step's file",
            "Next action: write done into 1.txt",
            "Changed so far",
            "1.txt (+1 -0)",
            "## Settled facts",
            "- decision: the file is plain text",
            "## Done when",
            "failed last time",
            "## Grants",
            "read host basevm376",
            "Go on from the handover's Next action",
        ],
    );
    assert!(
        !reqs[3].prompt.contains("2.txt"),
        "the bad handover is not the one carried"
    );

    // Two checks by the small model: the first named the gap, the second passed.
    let checked = events(&w, "handover_checked");
    assert_eq!(checked.len(), 2);
    assert_eq!(checked[0].data["ok"], json!(false));
    assert_eq!(checked[0].data["by"], json!(SMALL));
    assert_eq!(checked[1].data["ok"], json!(true));
    let back = events(&w, "handover_sent_back");
    assert_eq!(back.len(), 2);
    assert!(back[0].reason.contains("no handover was written"));
    assert!(back[1].reason.contains("2.txt"));
    assert_eq!(events(&w, "handover_asked").len(), 1);
    assert_eq!(events(&w, "handover_taken").len(), 1);
    // PLAN-SLIM step 7: the check reads a short case and the rest itself (no file map or whole history pasted).
    let checks: Vec<_> = w
        .env
        .requests()
        .into_iter()
        .filter(|r| {
            r.title
                .as_deref()
                .is_some_and(|t| t.contains("handover check"))
        })
        .collect();
    assert_eq!(checks.len(), 2);
    for c in &checks {
        assert!(c.prompt.contains("THE CASE (short"), "{}", c.prompt);
        assert!(!c.prompt.contains("The project's files:"), "{}", c.prompt);
    }
    // The handover keeps the runner's record.
    let (_, body) = db::handover_latest(&w.db, s.id).unwrap().unwrap();
    assert_eq!(body["runner"]["diff"], json!(["added 1.txt (+1 -0)"]));
    // Handing over is no try and no failure; the new session's attempt is the one that is done.
    let outcomes: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(
        outcomes,
        vec!["handed_over", "handed_over", "handed_over", "done"]
    );
    assert!(events(&w, "not_yet").is_empty());
}

/// Owner rule: no count limits. A step hands over as often as its context fills up (more than v1's cap of 4).
#[test]
fn a_step_hands_over_as_often_as_it_needs() {
    let w = world();
    let s = add_step(&w);
    script(
        &w,
        |_| r#"{"ok": true}"#.into(),
        |call, root, t| {
            let n: u32 = next_action(call.prompt)
                .and_then(|a| a.strip_prefix("go on in session ")?.parse().ok())
                .unwrap_or(1);
            if n < 7 {
                t.run_tool("handover_write", &json!({"goal_check": "1.txt says done", "next_action": format!("go on in session {}", n + 1)}))
                    .unwrap();
                return AgentReply {
                    lines: vec![usage(150_000)],
                    ..Default::default()
                };
            }
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
            AgentReply::default()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(events(&w, "handover_taken").len(), 6);
    let sessions: std::collections::HashSet<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.session_id)
        .collect();
    assert_eq!(sessions.len(), 7);
}

/// A handover an earlier run's session left (the step was set aside, the run stopped) starts the next session; the
/// runner checks it first and, its session gone, tells the new session the gap.
#[test]
fn a_step_with_an_earlier_handover_starts_from_it() {
    let w = world();
    let s = add_step(&w);
    db::handover_add(
        &w.db,
        s.id,
        "old-session",
        &json!({"goal_check": "1.txt says done", "done_so_far": "3.txt written", "next_action": "write done into 1.txt"}),
    )
    .unwrap();
    script(
        &w,
        |prompt| {
            if prompt.contains("3.txt") {
                r#"{"ok": false, "gap": "3.txt is not in the diff"}"#.into()
            } else {
                r#"{"ok": true}"#.into()
            }
        },
        |call, root, t| {
            assert_eq!(
                next_action(call.prompt).as_deref(),
                Some("write done into 1.txt"),
                "{}",
                call.prompt
            );
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
            AgentReply::default()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    let reqs: Vec<_> = w
        .env
        .requests()
        .into_iter()
        .filter(|r| r.mode != "plan")
        .collect();
    assert_eq!(reqs.len(), 1);
    in_order(
        &reqs[0].prompt,
        &[
            "(in an earlier run)",
            "3.txt is not in the diff",
            "Check that part yourself",
            "## Brief: goal",
            "Next action: write done into 1.txt",
        ],
    );
    let checked = events(&w, "handover_checked");
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0].data["ok"], json!(false));
    let (_, body) = db::handover_latest(&w.db, s.id).unwrap().unwrap();
    assert!(body["runner"].is_object(), "the record is kept: {body}");
}

/// STABLE-FLOWS step 42 (Zorin): shown as a plain "promise", the owner's fruit answer was doubted by the agent and
/// asked for again. The packet says it is the owner's own, settled; the reviews get it through `owner_words`.
#[test]
fn the_owners_answer_reaches_the_agent_as_settled_and_the_reviews_as_the_owners_words() {
    let w = world();
    let s = add_step(&w);
    db::fact_add(
        &w.db,
        w.plan,
        Some(s.id),
        "promise",
        "The owner's answer: mango",
        &s.number,
    )
    .unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        Some(s.id),
        "promise",
        "Wire the button",
        &s.number,
    )
    .unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        None,
        "promise",
        "The owner's answer: kiwi",
        "99",
    )
    .unwrap();
    let p = packet(&w.db, s.id).unwrap();
    assert!(
        p.contains("the owner's own words for step 1, given in the Inbox (settled: use them as they are; never ask the owner for this again): The owner's answer: mango"),
        "{p}"
    );
    assert!(p.contains("- promise for step 1: Wire the button"), "{p}");
    assert!(!p.contains("kiwi"), "another step's answer stays out: {p}");
    assert_eq!(
        owner_words(&w.db, &s).unwrap(),
        ["The owner's answer: mango"]
    );
}

/// A plan with a few steps as the bank plans have them: a small Node project, three steps with their files named, the
/// first two done with the choices they recorded, the owner's words and a judge's decision; step 3 is next.
struct FewSteps {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    steps: Vec<Step>,
}

fn few_steps() -> FewSteps {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("test")).unwrap();
    std::fs::write(
        root.join("src/store.js"),
        "export function load(file) {\n  return {};\n}\nexport function save(file, links) {}\nexport const newCode = () => 'abc123';\n",
    )
    .unwrap();
    std::fs::write(
        root.join("test/store.test.js"),
        "import { load } from '../src/store.js';\nfunction roundTrip() {}\n",
    )
    .unwrap();
    std::fs::write(root.join("package.json"), "{\"type\": \"module\"}\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Short links")
        .unwrap()
        .id;
    let brief = db::Brief {
        goal: "A small server that turns long urls into short links".into(),
        done_when: vec!["npm test passes".into(), "GET /<code> redirects".into()],
        design: vec![db::Decision {
            text: "links are kept in one JSON file".into(),
            why: "no database for a small tool".into(),
        }],
        not_doing: vec!["no accounts".into()],
        constraints: vec!["Node 20, no framework".into()],
    };
    db::plan_set_brief(&db, plan, &brief).unwrap();
    let mk = |number: &str, title: &str, goal: &str, details: &[&str], needs: &[&str]| {
        db::step_add(
            &db,
            plan,
            &NewStep {
                number: number.into(),
                title: title.into(),
                goal: goal.into(),
                details: details.iter().map(|d| d.to_string()).collect(),
                needs: needs.iter().map(|d| d.to_string()).collect(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let s1 = mk(
        "1",
        "The link store",
        "Links are saved and loaded",
        &["Files: `src/store.js`, `test/store.test.js`"],
        &[],
    );
    let s2 = mk(
        "2",
        "The routes",
        "POST /links makes a code, GET /<code> redirects",
        &[
            "Files: `src/server.js`, `test/server.test.js`",
            "Use the store from step 1",
        ],
        &["1"],
    );
    let s3 = mk(
        "3",
        "Readme and limits",
        "The README says how to run it; long urls are refused",
        &["Files: `README.md`, `src/server.js`"],
        &["2"],
    );
    db::step_set_status(&db, s1.id, Status::Done).unwrap();
    db::step_set_status(&db, s2.id, Status::Done).unwrap();
    db::check_add(
        &db,
        plan,
        Some(s3.id),
        "command",
        &json!({"command": "npm test"}),
    )
    .unwrap();
    let fact = |step: Option<i64>, kind: &str, text: &str, for_step: &str| {
        db::fact_add(&db, plan, step, kind, text, for_step).unwrap();
    };
    fact(
        Some(s1.id),
        "decision",
        "decided for you: codes are 6 letters and digits, because they stay short and easy to type",
        "",
    );
    fact(
        Some(s1.id),
        "decision",
        "decided for you: the store writes the whole file on every save, because the file stays small",
        "",
    );
    fact(
        Some(s1.id),
        "finding",
        "node:test runs with `node --test`; no test library is needed",
        "",
    );
    fact(
        Some(s2.id),
        "decision",
        "decided for you: an unknown code answers 404 with a JSON body, because the API speaks JSON",
        "",
    );
    fact(
        Some(s2.id),
        "decision",
        "decided for you: the server listens on PORT or 3000, because tests pass port 0",
        "",
    );
    fact(
        Some(s2.id),
        "promise",
        "The owner's answer: keep http only",
        "2",
    );
    fact(
        None,
        crate::plan::v2::runjudge::OWNER_FACT,
        "keep it small",
        "",
    );
    db.conn()
        .execute(
            "INSERT INTO v2_judge_log (plan_id, at, run_id, step_id, kind, text, verdict, data, by, cost)
             VALUES (?1, 1, 'r1', ?2, 'question', 'agent_question: which status for a bad url', 'decided', ?3, 'judge', 0)",
            rusqlite::params![
                plan,
                s2.id,
                json!({"asked": "agent_question", "answer": "400 with a JSON error", "why": "the client sent it wrong", "about": "which status for a bad url"}).to_string()
            ],
        )
        .unwrap();
    FewSteps {
        _dir: dir,
        root,
        db,
        plan,
        steps: vec![s1, s2, s3],
    }
}

/// The packet of step 3 in `few_steps` before the plan index (lanes plan step 3), measured on 3ef61e1.
const FEW_STEPS_PACKET_BEFORE: usize = 1226;

#[test]
fn a_packet_with_the_index_slice_is_not_bigger_for_a_plan_with_a_few_steps() {
    let f = few_steps();
    let index = crate::plan::v2::index::build(&f.db, f.plan, &f.root).unwrap();
    assert!(index.code_map.iter().any(|m| m.path == "src/store.js"));
    // Step 2 added the server; the runner learns it when the step ends.
    std::fs::write(
        f.root.join("src/server.js"),
        "import { load } from './store.js';\nexport function createServer(file) {\n  return null;\n}\nexport function route(req) {}\n",
    )
    .unwrap();
    let touched = vec![crate::plan::v2::index::Touched {
        path: "src/server.js".into(),
        kind: "added".into(),
        before: None,
    }];
    crate::plan::v2::index::step_ended(&f.db, f.plan, f.steps[1].id, &f.root, &touched).unwrap();
    let p = packet(&f.db, f.steps[2].id).unwrap();
    println!(
        "packet: {} bytes before, {} now\n{p}",
        FEW_STEPS_PACKET_BEFORE,
        p.len()
    );
    assert!(
        p.len() <= FEW_STEPS_PACKET_BEFORE,
        "the packet grew: {} > {FEW_STEPS_PACKET_BEFORE}\n{p}",
        p.len()
    );
    // Its slice: its own file with its symbols, and the pointer to the rest.
    assert!(p.contains("index_get(section, filter)"), "{p}");
    assert!(
        p.contains("- src/server.js: fn createServer:2, fn route:5"),
        "{p}"
    );
    // The choices of the step it needs and the owner's words stay; step 1's choices are in the index only.
    assert!(p.contains("answers 404 with a JSON body"), "{p}");
    assert!(p.contains("keep it small"), "{p}");
    assert!(!p.contains("codes are 6 letters"), "{p}");
    let d = crate::plan::v2::index::get(&f.db, f.plan, "decisions", "1").unwrap();
    assert!(d.contains("codes are 6 letters"), "{d}");
}

/// Lanes plan step 3: the run builds the plan's index when it starts and, when the step ends, learns the files it
/// changed and the functions it added; the step's session reads its slice in step_get.
#[test]
fn a_run_builds_the_plan_index_and_a_done_step_adds_its_files_and_interfaces() {
    let w = world();
    let s = add_step(&w);
    db::step_update(
        &w.db,
        s.id,
        &NewStep {
            number: "1".into(),
            title: "Write the file".into(),
            goal: "1.txt says done".into(),
            details: vec!["Files: `src/words.rs`".into()],
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::create_dir_all(w.root.join("src")).unwrap();
    std::fs::write(w.root.join("src/words.rs"), "pub fn split() {}\n").unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen2 = seen.clone();
    script(
        &w,
        |_| r#"{"ok": true}"#.into(),
        move |_, root, t| {
            *seen2.lock().unwrap() = t.run_tool("step_get", &json!({})).unwrap();
            std::fs::write(
                root.join("src/words.rs"),
                "pub fn split() {}\npub fn count() {}\n",
            )
            .unwrap();
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
            AgentReply::default()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    assert!(
        seen.lock().unwrap().contains("- src/words.rs: fn split:1"),
        "{}",
        seen.lock().unwrap()
    );
    let ix = crate::plan::v2::index::load(&w.db, w.plan)
        .unwrap()
        .unwrap();
    let learned = ix.learned.get(&s.id).unwrap();
    assert!(
        learned.contains(&"src/words.rs".to_string()) && learned.contains(&"1.txt".to_string()),
        "{learned:?}"
    );
    let got: Vec<(String, String, usize)> = ix
        .interfaces
        .iter()
        .map(|i| (i.name.clone(), i.path.clone(), i.line))
        .collect();
    assert_eq!(got, [("count".to_string(), "src/words.rs".to_string(), 2)]);
    assert!(events(&w, crate::plan::v2::index::FAILED_EVENT).is_empty());
}

/// dirova run 2026-12-17 (Windows, 0.1.102): Pause and Stop pressed while the runner checked a step's handover were
/// not heeded: the old session closed and a new one started from the handover, again and again. Either one pressed
/// then ends the step there; no new session starts.
#[test]
fn a_pause_or_stop_during_the_handover_check_starts_no_new_session() {
    for stop in [false, true] {
        let w = world();
        let s = add_step(&w);
        let controls = std::sync::Arc::new(Controls::default());
        let c = controls.clone();
        script(
            &w,
            move |_| {
                // The owner presses while the small model checks the handover.
                if stop {
                    c.stop();
                } else {
                    c.pause();
                }
                r#"{"ok": true}"#.into()
            },
            |_, _, t| {
                t.run_tool("handover_write", &json!({"goal_check": "1.txt says done", "next_action": "write done into 1.txt"}))
                    .unwrap();
                AgentReply {
                    lines: vec![usage(150_000)],
                    ..Default::default()
                }
            },
        );
        let mut cfg = RunConfig::new(
            &w.root,
            &w.root.join("jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "claude-opus-5-5",
        );
        cfg.handover_limit = 100_000;
        let report = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        let want = if stop { "stopped" } else { "paused" };
        assert_eq!(report.status, want, "{report:?}");
        let sessions: std::collections::HashSet<String> = db::attempts(&w.db, s.id)
            .unwrap()
            .into_iter()
            .map(|a| a.session_id)
            .collect();
        assert_eq!(
            sessions.len(),
            1,
            "{want}: no new session after the handover"
        );
        assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    }
}

/// dirova run 2026-12-17: after Stop, the step's agent process was closed by hand and its turn ended in an error; the
/// step was set aside as a failed session ("the run goes on") instead of stopped. With Stop or Pause asked, a turn
/// that ends in an error ends the step as stopped or paused.
#[test]
fn a_turn_that_fails_after_stop_or_pause_is_stopped_not_set_aside() {
    for stop in [false, true] {
        let w = world();
        let s = add_step(&w);
        let controls = std::sync::Arc::new(Controls::default());
        let c = controls.clone();
        script(
            &w,
            |_| r#"{"ok": true}"#.into(),
            move |_, _, _| {
                if stop {
                    c.stop();
                } else {
                    c.pause();
                }
                AgentReply {
                    status: Some("error"),
                    is_error: true,
                    ..Default::default()
                }
            },
        );
        let cfg = RunConfig::new(
            &w.root,
            &w.root.join("jagnar.db"),
            Path::new("/bin/jagnar"),
            RUN,
            "claude-opus-5-5",
        );
        let report = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();
        let want = if stop { "stopped" } else { "paused" };
        assert_eq!(report.status, want, "{report:?}");
        assert!(
            events(&w, "step_set_aside").is_empty(),
            "{want}: not set aside"
        );
        assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    }
}

/// dirova 2026-12-17: every new session after a handover started at ~43k tokens, 34k characters of it every finding of
/// the plan pasted whole. A new session now starts from the short core: the handover whole, the settled facts whole,
/// each other fact as one index line, the rest one call away.
#[test]
fn a_new_session_after_a_handover_starts_slim_with_the_handover_whole_and_a_facts_index() {
    let w = world();
    let s = add_step(&w);
    db::fact_add(
        &w.db,
        w.plan,
        None,
        "decision",
        "the file is plain text",
        "",
    )
    .unwrap();
    let long = format!(
        "migration 7 is dv_branches in inc/branches.php; {}",
        "the rest of a long finding ".repeat(20)
    );
    for i in 0..40 {
        db::fact_add(&w.db, w.plan, None, "finding", &format!("{i}: {long}"), "").unwrap();
    }
    let body = json!({"goal_check": "1.txt must say done", "done_so_far": "1.txt made", "decisions": "plain text, one line",
        "next_action": "write done into 1.txt"});
    db::handover_add(&w.db, s.id, "s1", &body).unwrap();

    let full = packet(&w.db, s.id).unwrap();
    let slim = start(&w.db, s.id).unwrap();
    assert!(
        slim.len() * 3 < full.len(),
        "slim {} against full {}",
        slim.len(),
        full.len()
    );
    for want in [
        "## This step",
        "Goal check: 1.txt must say done",
        "Done so far: 1.txt made",
        "Decisions: plain text, one line",
        "Next action: write done into 1.txt",
        "- decision: the file is plain text",
        "## Facts index",
        "- finding: 39: migration 7 is dv_branches",
        "- and 15 older facts: facts_search(query)",
        "facts_search(query)",
    ] {
        assert!(slim.contains(want), "{want} missing in:\n{slim}");
    }
    assert!(
        !slim.contains(&long),
        "a long finding is listed, not pasted whole:\n{slim}"
    );
    let line = slim
        .lines()
        .find(|l| l.starts_with("- finding: 39:"))
        .unwrap();
    assert!(
        !slim.contains("- finding: 14:"),
        "older facts are counted, not listed:\n{slim}"
    );
    assert!(
        line.chars().count() <= FACT_INDEX_CHARS + 3 && line.ends_with('…'),
        "{line}"
    );
    // step_get's own core still names the handover by section and keeps only its next action.
    let core = core(&w.db, s.id).unwrap();
    assert!(
        !core.contains("Done so far: 1.txt made")
            && core.contains("Next action: write done into 1.txt"),
        "{core}"
    );
}
