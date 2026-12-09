//! Decide, record, go on (V-23, docs/RUNNER-V2.md section 10b): a choice the brief does not settle and that can be
//! undone is decided by the step, kept as a decision fact with its reason and listed in the run's report, with no
//! question to the owner. step_blocked takes only what the owner alone can settle (a secret, money, an action outside
//! the plan's world that cannot be undone, a change to the agreed design); a decision or a stuck step comes only from
//! the doctor. A scripted agent in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::v2::db::{Brief, NewStep, Status};
use crate::plan::v2::tools::{DECIDE_RULE, JUDGE_ASKED_EVENT, RunTools};
use std::sync::{Arc, Mutex};

const RUN: &str = "run-decide-1";

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    env: FakeEnv,
}

/// A plan whose brief says nothing about where the settings live.
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    db::plan_set_brief(
        &db,
        plan,
        &Brief {
            goal: "A settings page for the shop".into(),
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

/// A step whose check is "<number>.txt says done".
fn add_step(w: &World, number: &str, needs: &[&str]) -> Step {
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
        &json!({"path": format!("{number}.txt"), "contains": "done"}),
    )
    .unwrap();
    s
}

fn tools(w: &World, s: &Step) -> RunTools {
    RunTools::new(w.db.clone(), &w.root, RUN, s.id, "sess-decide").unwrap()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

/// What each tool call answered, by what the agent meant to do.
type Said = Arc<Mutex<Vec<(String, Result<String, String>)>>>;

const CHOICE: &str = "settings live in one JSON row";
const WHY: &str = "the page saves them together and a later table can take them over";

#[test]
fn v23_an_undoable_choice_is_decided_recorded_and_reported_with_no_question() {
    let w = world();
    let s1 = add_step(&w, "1", &[]);
    add_step(&w, "2", &["1"]);
    let said: Said = Arc::default();
    let packets: Arc<Mutex<Vec<String>>> = Arc::default();
    let (db, root, plan, said_in, packets_in) = (
        w.db.clone(),
        w.root.clone(),
        w.plan,
        said.clone(),
        packets.clone(),
    );
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply { cost: Some(0.0), ..Default::default() };
        }
        let step = db::steps(&db, plan).unwrap().into_iter().find(|s| s.status == Status::Working).unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        let log = |what: &str, r: Result<String, String>| said_in.lock().unwrap().push((what.to_string(), r));
        packets_in.lock().unwrap().push(t.run_tool("step_get", &json!({})).unwrap());
        if step.number == "1" {
            // The brief does not say where the settings live: the agent tries to ask, then decides.
            log(
                "ask",
                t.run_tool(
                    "step_blocked",
                    &json!({"kind": "decision", "need": "where the settings live", "tried": "the brief", "options": ["one JSON row", "a table"]}),
                ),
            );
            log("no reason", t.run_tool("fact_add", &json!({"kind": "decision", "text": CHOICE})));
            log("decide", t.run_tool("fact_add", &json!({"kind": "decision", "text": CHOICE, "why": WHY})));
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}))
            .unwrap();
        AgentReply::default()
    });
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "test-model",
    );
    let report = run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();

    // The run went on: both steps done, nothing set aside.
    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(report.done, vec!["1", "2"]);
    assert!(report.set_aside.is_empty());

    // Step 49: the question went to the plan's judge (the agent decided in the same turn and said ready, so it was
    // not asked); a decision without its reason was refused; with it, kept.
    let said = said.lock().unwrap().clone();
    let ask = &said[0].1;
    assert!(
        matches!(ask, Ok(m) if m.starts_with("Your question is with the plan's judge")),
        "{ask:?}"
    );
    assert!(
        matches!(&said[1].1, Err(e) if e.contains("why")),
        "{:?}",
        said[1]
    );
    assert!(
        matches!(&said[2].1, Ok(t) if t.contains("report lists it")),
        "{:?}",
        said[2]
    );

    // Recorded with its reason.
    let decided = format!("decided for you: {CHOICE}, because {WHY}");
    let facts = db::facts(&w.db, w.plan).unwrap();
    let f: Vec<_> = facts.iter().filter(|f| f.kind == "decision").collect();
    assert_eq!(f.len(), 1, "{facts:?}");
    assert_eq!(
        (f[0].text.as_str(), f[0].step_id),
        (decided.as_str(), Some(s1.id))
    );
    let added = events(&w, "fact_added");
    assert_eq!(added[0].data["why"], WHY);

    // Listed in the end report and in run_ended.
    assert_eq!(report.decisions, vec![("1".to_string(), decided.clone())]);
    let ended = events(&w, "run_ended");
    assert_eq!(ended[0].data["decisions"], json!([["1", decided.clone()]]));

    // With no question: no blocker, no Inbox item, nothing the owner must answer; the question is in the timeline.
    assert!(db::blockers(&w.db, w.plan).unwrap().is_empty());
    assert!(w.env.inbox().is_empty(), "{:?}", w.env.inbox());
    assert!(events(&w, "step_blocked").is_empty() && events(&w, "blocker_asked").is_empty());
    let asked = events(&w, JUDGE_ASKED_EVENT);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].step_id, Some(s1.id));
    assert_eq!(asked[0].data["kind"], "decision");

    // Every step session is told the rule, and a later step finds the decision in its packet.
    let first: Vec<String> = w
        .env
        .requests()
        .into_iter()
        .filter(|r| r.mode != "plan" && r.prompt.starts_with("Step "))
        .map(|r| r.prompt)
        .collect();
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|p| p.contains(DECIDE_RULE)), "{first:?}");
    let packets = packets.lock().unwrap().clone();
    assert!(
        packets[1].contains(&format!("- decision: {decided}")),
        "{}",
        packets[1]
    );

    // A later run reports only its own decisions.
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        "run-decide-2",
        "test-model",
    );
    let again = run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();
    assert!(again.decisions.is_empty(), "{again:?}");
}

#[test]
fn step_blocked_takes_only_what_the_owner_alone_can_settle() {
    let w = world();
    let s = add_step(&w, "1", &[]);
    let t = tools(&w, &s);
    // Step 49: a decision and a stuck step go to the plan's judge every time, with no count; nothing reaches the
    // owner from the tool.
    for i in 0..30 {
        let m = t
            .run_tool("step_blocked", &json!({"kind": "decision", "need": format!("table name {i}"), "tried": "the brief", "options": ["a", "b"]}))
            .unwrap();
        assert!(
            m.starts_with("Your question is with the plan's judge"),
            "{m}"
        );
    }
    t.run_tool(
        "step_blocked",
        &json!({"kind": "stuck", "need": "the test keeps failing", "tried": "two fixes"}),
    )
    .unwrap();
    assert_eq!(events(&w, JUDGE_ASKED_EVENT).len(), 31);
    assert!(db::blockers(&w.db, w.plan).unwrap().is_empty());

    // A secret, money, an action outside the plan's world (a grant, the owner's own hands) and a design change are taken.
    let taken = [
        json!({"kind": "secret", "need": "the SMTP password", "name": "SMTP_PASSWORD"}),
        json!({"kind": "money", "need": "a paid map plan"}),
        json!({"kind": "grant", "need": "write the shared folder", "tried": "the docs", "target_kind": "path", "target": "/srv/shared", "action": "write", "host": "basevm376"}),
        json!({"kind": "owner_action", "need": "approve the 2FA prompt", "tried": "the saved sign-in", "steps": ["open the phone", "tap Approve"]}),
        json!({"kind": "design_change", "need": "WNMP has no PHP 8.3", "tried": "the WNMP docs", "proposal": "Laragon serves the site"}),
    ];
    for a in &taken {
        let r = t.run_tool("step_blocked", a);
        assert!(matches!(&r, Ok(m) if m.contains("set aside")), "{a}: {r:?}");
    }
    let kinds: Vec<String> = db::blockers(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .map(|b| b.kind)
        .collect();
    assert_eq!(
        kinds,
        vec!["secret", "money", "grant", "owner_action", "design_change"]
    );
    assert_eq!(events(&w, JUDGE_ASKED_EVENT).len(), 31);
}

/// Step 49: the doctor's decision or stuck question goes to the plan's judge too, marked as the doctor's (with no
/// answer from the judge the runner brings it to the owner, as before); another step's or another run's is not.
#[test]
fn the_doctors_questions_go_to_the_judge_marked_as_the_doctors() {
    let w = world();
    let s = add_step(&w, "1", &[]);
    let other = add_step(&w, "2", &[]);
    db::timeline_add(
        &w.db,
        w.plan,
        Some(RUN),
        Some(s.id),
        "runner",
        doctor::CALLED_EVENT,
        "the doctor",
        &json!({}),
    )
    .unwrap();
    let t = tools(&w, &s);
    t.run_tool("step_blocked", &json!({"kind": "decision", "need": "keep the old data or start clean", "tried": "both on a copy", "options": ["keep", "start clean"]}))
        .unwrap();
    t.run_tool(
        "step_blocked",
        &json!({"kind": "stuck", "need": "the test host is down", "tried": "three approaches"}),
    )
    .unwrap();
    tools(&w, &other)
        .run_tool(
            "step_blocked",
            &json!({"kind": "decision", "need": "x", "tried": "y"}),
        )
        .unwrap();
    RunTools::new(
        w.db.clone(),
        &w.root,
        "run-decide-later",
        s.id,
        "sess-later",
    )
    .unwrap()
    .run_tool(
        "step_blocked",
        &json!({"kind": "stuck", "need": "x", "tried": "y"}),
    )
    .unwrap();
    assert!(db::blockers(&w.db, w.plan).unwrap().is_empty());
    let asked = events(&w, JUDGE_ASKED_EVENT);
    let doctor: Vec<bool> = asked
        .iter()
        .map(|e| e.data["doctor"] == json!(true))
        .collect();
    assert_eq!(doctor, vec![true, true, false, false]);
    assert_eq!(asked[0].data["options"], json!(["keep", "start clean"]));
}
