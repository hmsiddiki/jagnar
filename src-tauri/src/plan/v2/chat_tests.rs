//! The blocked step's chat (V-7): it runs under the run's gate and grants and writes to the run's timeline; talk changes
//! nothing; "do it here" makes the chat's session the step's next attempt, which the runner checks like any other (the
//! chat cannot mark the step done); a blocker raised in the chat supersedes the one it was about; an owner action the
//! screen hands can do is offered and done on the screen after the owner's confirm; unclear words are asked again,
//! never guessed. A scripted agent in a temp folder.

use super::*;
use crate::inbox::{BLOCKER_KEY_PREFIX, InboxItem};
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::v2::blockers::{GO_AHEAD_EVENT, READER_SYSTEM, RESOLVED_EVENT};
use crate::plan::v2::db::{Brief, NewStep};
use crate::plan::v2::grants::{self, Decision};
use crate::plan::v2::run::run_plan;
use crate::plan::v2::tools::{self, RunTools};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const RUN: &str = "run-chat-1";
const MODEL: &str = "claude-opus-5-5";

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    step: Step,
    env: FakeEnv,
}

/// A plan with one step whose check wants 1.txt to say "done". `prefix` keeps this test's session ids its own (the
/// gate's table is shared by the whole process).
fn world(prefix: &str) -> World {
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
    let step = db::step_add(
        &db,
        plan,
        &NewStep {
            number: "1".into(),
            title: "Settings page".into(),
            goal: "The settings are saved".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &db,
        plan,
        Some(step.id),
        "file",
        &json!({"path": "1.txt", "contains": "done"}),
    )
    .unwrap();
    let env = FakeEnv::new();
    *env.session_prefix.lock().unwrap() = prefix.to_string();
    World {
        _dir: dir,
        root,
        db,
        plan,
        step,
        env,
    }
}

fn cfg(w: &World) -> RunConfig {
    RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        MODEL,
    )
}

/// The first run: the step raises `blocker` (step_blocked's arguments) and is set aside; one Inbox item.
fn blocked_run(w: &World, blocker: Value) -> Blocker {
    let (db, root) = (w.db.clone(), w.root.clone());
    let step_id = w.step.id;
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply::default();
        }
        let t = RunTools::new(db.clone(), &root, RUN, step_id, call.session_id).unwrap();
        t.run_tool("step_blocked", &blocker).unwrap();
        AgentReply {
            result: Some("Blocked.".into()),
            ..Default::default()
        }
    });
    let report = run_plan(
        &w.db,
        w.plan,
        cfg(w),
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.status, "waiting");
    assert_eq!(
        db::step_get(&w.db, w.step.id).unwrap().status,
        Status::SetAside
    );
    assert_eq!(items(w).len(), 1);
    db::blockers_open(&w.db, w.plan).unwrap().pop().unwrap()
}

fn grant_blocker() -> Value {
    json!({"kind": "grant", "need": "write the page to basevm999", "tried": "the local copy", "target_kind": "host", "target": "basevm999", "action": "write"})
}

fn items(w: &World) -> Vec<InboxItem> {
    w.env
        .inbox()
        .into_iter()
        .filter(|i| {
            i.key
                .as_deref()
                .is_some_and(|k| k.starts_with(BLOCKER_KEY_PREFIX))
        })
        .collect()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn owner_said(prompt: &str) -> String {
    prompt
        .split("The owner's reply:\n")
        .nth(1)
        .unwrap_or("")
        .split("\n\n")
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

type Handler = Arc<dyn Fn(&AgentCall) -> AgentReply + Send + Sync>;

/// The chat's agent: the reader (`meaning(owner's words)`), the chat while it talks, and the step's attempts.
fn chat_agent(
    w: &World,
    meaning: impl Fn(&str, &str) -> Option<String> + Send + Sync + 'static,
    talk: Handler,
    work: Handler,
) {
    w.env.set_agent(move |call| {
        if call.mode == "plan" && call.prompt.contains(READER_SYSTEM) {
            return AgentReply {
                result: meaning(&owner_said(call.prompt), call.prompt),
                ..Default::default()
            };
        }
        if call.mode == TALK_MODE
            && (call.prompt.starts_with(TALK_MARK) || call.prompt.starts_with("The owner says:"))
        {
            return talk(call);
        }
        if call.mode == "plan" {
            // The claims audit and the reviews: nothing to say.
            return AgentReply::default();
        }
        work(call)
    });
}

fn nothing() -> Handler {
    Arc::new(|call: &AgentCall| panic!("not expected here: {} {}", call.mode, call.prompt))
}

type Seen = Arc<Mutex<Vec<(String, String, Option<Decision>, Option<Decision>)>>>;
type SeenScreen = Arc<Mutex<Vec<(String, Option<Decision>)>>>;

fn say_(w: &World, words: &str, b: &Blocker) -> Said {
    say(
        &w.db,
        cfg(w),
        &w.env,
        &Controls::default(),
        b.id,
        words,
        &mut |_| {},
    )
    .unwrap()
}

fn ready(t: &RunTools) {
    t.run_tool("step_ready", &json!({"summary": "1.txt written", "claims": [{"claim": "1.txt says done", "proof": "check"}]})).unwrap();
}

// ---------------------------------------------------------------------------------------------------------------
// Talk: under the run's gate and grants, in the run's timeline, nothing changed.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v7_the_chat_talks_under_the_runs_gate_and_writes_the_timeline() {
    let w = world("chat-talk-");
    let b = blocked_run(&w, grant_blocker());
    let attempts_before = db::attempts(&w.db, w.step.id).unwrap().len();

    let seen: Seen = Arc::default();
    let s = seen.clone();
    let (db, root, step_id) = (w.db.clone(), w.root.clone(), w.step.id);
    let talk: Handler = Arc::new(move |call: &AgentCall| {
        // Under the step's gate: a write on a host with no grant is refused, reading the project is not.
        let write = grants::session_decide(
            call.session_id,
            "Bash",
            &json!({"command": "ssh basevm999 'echo hi > /srv/www/page.html'"}),
        );
        let read = grants::session_decide(
            call.session_id,
            "Read",
            &json!({"file_path": root.join("README.txt").to_string_lossy()}),
        );
        s.lock().unwrap().push((
            call.session_id.to_string(),
            call.prompt.to_string(),
            write,
            read,
        ));
        if call.prompt.contains("is it ready?") {
            // Said ready while it only talks: not taken.
            ready(&RunTools::new(db.clone(), &root, RUN, step_id, call.session_id).unwrap());
        }
        AgentReply {
            result: Some(
                "The page has to go to basevm999, and nothing here may write there yet.".into(),
            ),
            ..Default::default()
        }
    });
    chat_agent(
        &w,
        |_, _| Some(r#"{"meaning": "talk"}"#.into()),
        talk,
        nothing(),
    );

    let r = say_(&w, "Why do you need that host?", &b);
    assert_eq!(
        r,
        Said::Answer(
            "The page has to go to basevm999, and nothing here may write there yet.".into()
        )
    );
    let r = say_(&w, "And is it ready?", &b);
    assert!(matches!(r, Said::Answer(_)), "{r:?}");

    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    // One session for the blocker's chat: its first message is the chat's, with the question and the step's packet.
    let (first, second) = (&seen[0], &seen[1]);
    assert!(first.0.starts_with("chat-talk-"));
    assert_eq!(first.0, second.0, "the chat goes on in its own session");
    assert!(
        first.1.starts_with(TALK_MARK) && first.1.contains("do not call step_ready"),
        "{}",
        first.1
    );
    assert!(
        first
            .1
            .contains("Step 1 (Settings page) needs a grant: write the page to basevm999"),
        "{}",
        first.1
    );
    assert!(
        first.1.contains("A settings page for the shop")
            && first.1.ends_with("Why do you need that host?"),
        "{}",
        first.1
    );
    assert!(
        second.1.starts_with("The owner says:\nAnd is it ready?"),
        "{}",
        second.1
    );
    // The second turn's session was gated before it started: the gate refused the write and let the read through.
    assert!(
        matches!(&second.2, Some(Decision::Need(n)) if n.action == "write" && n.host.as_deref() == Some("basevm999")),
        "{:?}",
        second.2
    );
    assert!(
        matches!(&second.3, Some(Decision::Allow(_))),
        "{:?}",
        second.3
    );
    // Read-only, with the runner's tools, as the step's sessions.
    let reqs = w.env.requests();
    // The run's own retro at its end is a read-only question too: not a chat turn.
    let retro = Some(super::super::retro::TITLE);
    let talks: Vec<_> = reqs
        .iter()
        .filter(|r| {
            r.mode == TALK_MODE && !r.prompt.contains(READER_SYSTEM) && r.title.as_deref() != retro
        })
        .collect();
    assert_eq!(talks.len(), 2);
    assert!(
        talks
            .iter()
            .all(|r| r.mcp_servers.iter().any(|(n, _)| n == tools::SERVER_NAME))
    );
    assert_eq!(talks[1].session_id.as_deref(), Some(first.0.as_str()));
    assert!(
        w.env.stopped().contains(&first.0),
        "the chat holds no agent between turns"
    );

    // Everything is in the run's timeline.
    let said = events(&w, OWNER_EVENT);
    assert_eq!(
        said.iter()
            .map(|e| e.data["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["Why do you need that host?", "And is it ready?"]
    );
    assert!(
        said.iter()
            .all(|e| e.actor == "owner" && e.run_id.as_deref() == Some(RUN))
    );
    let answered = events(&w, ANSWER_EVENT);
    assert_eq!(answered.len(), 2);
    assert!(
        answered
            .iter()
            .all(|e| e.data["session_id"] == first.0.as_str() && e.run_id.as_deref() == Some(RUN))
    );
    let refused = events(&w, "gate_refused");
    assert!(
        refused
            .iter()
            .any(|e| e.reason.contains("ssh basevm999") && e.run_id.as_deref() == Some(RUN)),
        "{refused:?}"
    );
    let not = events(&w, NOT_ATTEMPT_EVENT);
    assert_eq!(not.len(), 1);
    assert!(
        not[0].reason.contains("not taken and nothing checked"),
        "{}",
        not[0].reason
    );

    // Talk changed nothing: no attempt, nothing checked, the step and its question as they were.
    assert_eq!(
        db::attempts(&w.db, w.step.id).unwrap().len(),
        attempts_before
    );
    assert!(events(&w, "verified").is_empty() && events(&w, "not_yet").is_empty());
    assert_eq!(
        db::step_get(&w.db, w.step.id).unwrap().status,
        Status::SetAside
    );
    assert_eq!(db::blocker_get(&w.db, b.id).unwrap().status, "open");
    assert_eq!(items(&w).len(), 1);
    assert!(!w.root.join("1.txt").exists());
}

// ---------------------------------------------------------------------------------------------------------------
// "Do it here": the step's next attempt, checked by the runner.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v7_do_it_here_is_the_steps_next_attempt_and_the_runner_checks_it() {
    let w = world("chat-work-");
    let b = blocked_run(
        &w,
        json!({"kind": "design_change", "need": "where the settings live: the brief's table cannot hold them", "tried": "the brief", "proposal": "settings live in one JSON row"}),
    );
    let ww = Arc::new((w.db.clone(), w.root.clone(), w.step.id));
    let talk: Handler = Arc::new(|_: &AgentCall| AgentReply {
        result: Some("One JSON row is simpler here.".into()),
        ..Default::default()
    });
    let x = ww.clone();
    let prompts: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let p = prompts.clone();
    let work: Handler = Arc::new(move |call: &AgentCall| {
        let (db, root, step_id) = &*x;
        p.lock().unwrap().push((
            call.session_id.to_string(),
            call.mode.to_string(),
            call.prompt.to_string(),
        ));
        let t = RunTools::new(db.clone(), root, RUN, *step_id, call.session_id).unwrap();
        // The first try claims it is done when it is not: the runner's check finds out.
        let text = if call.prompt.starts_with(WORK_MARK) {
            "almost\n"
        } else {
            "done\n"
        };
        std::fs::write(root.join("1.txt"), text).unwrap();
        ready(&t);
        AgentReply {
            result: Some("Done, the settings are saved as one JSON row.".into()),
            ..Default::default()
        }
    });
    chat_agent(
        &w,
        |said, _| {
            Some(match said {
                "Which one would you take?" => r#"{"meaning": "talk"}"#.into(),
                "Vale, hazlo aquí, con una fila JSON" => r#"{"meaning": "work"}"#.into(),
                other => panic!("unexpected {other}"),
            })
        },
        talk,
        work,
    );
    let Said::Answer(_) = say_(&w, "Which one would you take?", &b) else {
        panic!()
    };
    let chat_session = events(&w, ANSWER_EVENT)[0].data["session_id"]
        .as_str()
        .unwrap()
        .to_string();

    let r = say_(&w, "Vale, hazlo aquí, con una fila JSON", &b);
    let Said::Worked(a) = &r else { panic!("{r:?}") };
    assert_eq!(a.status, "done", "{a:?}");
    assert_eq!(
        a.session, chat_session,
        "the chat's own session worked the step"
    );
    assert!(
        a.message
            .starts_with("Step 1 is done: the runner checked it."),
        "{}",
        a.message
    );

    // The chat's session was the attempt: the go-ahead first, then the runner's failure back to the same session.
    let prompts = prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(
        prompts
            .iter()
            .all(|(s, m, _)| *s == chat_session && m == "auto")
    );
    let first = &prompts[0].2;
    assert!(
        first.starts_with(WORK_MARK) && first.contains("\"Vale, hazlo aquí, con una fila JSON\""),
        "{first}"
    );
    assert!(
        first.contains("You cannot mark the step done yourself")
            && first.contains("A settings page for the shop"),
        "{first}"
    );
    assert!(
        prompts[1].2.contains("not done yet (checks failed)") && prompts[1].2.contains("1.txt"),
        "{}",
        prompts[1].2
    );

    // Same contract, same checks: the first step_ready did not make it done; the runner's check did, later.
    let tries = db::attempts(&w.db, w.step.id).unwrap();
    let chat_tries: Vec<_> = tries
        .iter()
        .filter(|t| t.session_id == chat_session)
        .collect();
    assert_eq!(
        chat_tries
            .iter()
            .map(|t| t.outcome.as_str())
            .collect::<Vec<_>>(),
        vec!["not_yet", "done"]
    );
    assert!(chat_tries.iter().all(|t| t.run_id == RUN));
    assert!(
        (chat_tries[0].cost - 0.01).abs() < 1e-9,
        "the chat's talk is not counted in the attempt: {}",
        chat_tries[0].cost
    );
    let step = db::step_get(&w.db, w.step.id).unwrap();
    assert_eq!(step.status, Status::Done);
    assert!(
        step.done_note.starts_with("Checked by the runner"),
        "{}",
        step.done_note
    );

    // In the run's timeline, in order.
    let line: Vec<db::Event> = db::timeline_of_run(&w.db, RUN).unwrap();
    let from = line.iter().position(|e| e.event == ATTEMPT_EVENT).unwrap();
    let order: Vec<&str> = line[from..]
        .iter()
        .map(|e| e.event.as_str())
        .filter(|e| {
            [
                "step_started",
                "not_yet",
                "sent_back",
                "verified",
                "step_done",
                RESOLVED_EVENT,
                ENDED_EVENT,
            ]
            .contains(e)
        })
        .collect();
    assert_eq!(
        order,
        vec![
            "step_started",
            "not_yet",
            "sent_back",
            "verified",
            "step_done",
            RESOLVED_EVENT,
            ENDED_EVENT
        ]
    );
    let started = line[from..]
        .iter()
        .find(|e| e.event == "step_started")
        .unwrap();
    assert_eq!(started.data["chat"], b.id);
    assert!(
        started.reason.contains("started in its chat"),
        "{}",
        started.reason
    );

    // The blocker is settled by the check, and its item is gone at once.
    let b = db::blocker_get(&w.db, b.id).unwrap();
    assert_eq!(
        (b.status.as_str(), b.resolution.as_str()),
        (
            "resolved",
            "step 1 was done in its chat and the runner's check passed"
        )
    );
    assert!(items(&w).is_empty());
    // A later run has nothing left to do.
    let report = run_plan(
        &w.db,
        w.plan,
        RunConfig::new(
            &w.root,
            &w.root.join("jagnar.db"),
            Path::new("/bin/jagnar"),
            "run-chat-2",
            MODEL,
        ),
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.status, "finished");
}

#[test]
fn v7_the_chats_attempt_stays_under_the_gate_and_a_new_blocker_supersedes_the_old() {
    let w = world("chat-gate-");
    let b = blocked_run(&w, grant_blocker());
    let talk: Handler = Arc::new(|_: &AgentCall| AgentReply {
        result: Some("I need the grant for basevm999.".into()),
        ..Default::default()
    });
    let seen: Arc<Mutex<Vec<Option<Decision>>>> = Arc::default();
    let s = seen.clone();
    let x = Arc::new((w.db.clone(), w.root.clone(), w.step.id));
    let work: Handler = Arc::new(move |call: &AgentCall| {
        let (db, root, step_id) = &*x;
        // "Do it here" gives no grant: the write on the host is still refused.
        s.lock().unwrap().push(grants::session_decide(
            call.session_id,
            "Bash",
            &json!({"command": "scp page.html basevm999:/srv/www/"}),
        ));
        RunTools::new(db.clone(), root, RUN, *step_id, call.session_id)
            .unwrap()
            .run_tool("step_blocked", &json!({"kind": "secret", "need": "the deploy key for basevm999", "name": "DEPLOY_KEY"}))
            .unwrap();
        AgentReply {
            result: Some("Blocked on the deploy key.".into()),
            ..Default::default()
        }
    });
    chat_agent(&w, |_, _| Some(r#"{"meaning": "talk"}"#.into()), talk, work);
    say_(&w, "What exactly is missing?", &b);

    // The chat's button: do it here.
    let a = do_here(
        &w.db,
        cfg(&w),
        &w.env,
        &Controls::default(),
        b.id,
        "try it here anyway",
        false,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(a.status, "set_aside", "{a:?}");
    let seen = seen.lock().unwrap().clone();
    assert!(
        matches!(&seen[0], Some(Decision::Need(n)) if n.words().contains("basevm999")),
        "{seen:?}"
    );
    assert!(
        events(&w, "gate_refused")
            .iter()
            .any(|e| e.reason.contains("scp page.html"))
    );

    // The new question supersedes the old one: one item, for the new blocker.
    let old = db::blocker_get(&w.db, b.id).unwrap();
    let new = db::blockers_open(&w.db, w.plan).unwrap();
    assert_eq!(new.len(), 1);
    assert_eq!(
        (old.status.as_str(), old.resolution.clone()),
        (
            "dropped",
            format!("superseded by blocker {}, raised in its chat", new[0].id)
        )
    );
    assert_eq!(new[0].kind, "secret");
    let it = items(&w);
    assert_eq!(it.len(), 1);
    assert_eq!(
        it[0].key.as_deref(),
        Some(blockers::key(new[0].id).as_str())
    );
    assert!(
        a.message
            .contains(&format!("It asks you again (blocker {})", new[0].id)),
        "{}",
        a.message
    );
    assert_eq!(
        db::step_get(&w.db, w.step.id).unwrap().status,
        Status::SetAside
    );
    assert!(
        db::grants_for(&w.db, w.plan, Some(w.step.id))
            .unwrap()
            .is_empty(),
        "talk or a go-ahead grants nothing"
    );
    assert_eq!(events(&w, ENDED_EVENT)[0].data["status"], "set_aside");
}

// ---------------------------------------------------------------------------------------------------------------
// "I can do it on your screen now".
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v7_an_owner_action_is_done_on_the_screen_after_the_owners_confirm() {
    let w = world("chat-screen-");
    let b = blocked_run(
        &w,
        json!({"kind": "owner_action", "need": "allow Jagnar in Privacy settings", "tried": "the saved setting", "steps": ["open System Settings", "click Allow for Jagnar"], "screen": true}),
    );
    assert_eq!(
        b.answers,
        vec![
            "I can do it on your screen now",
            "done",
            "here's my answer",
            "skip"
        ]
    );
    assert!(blockers::question(&b, &w.step).contains("Jagnar can do these on your screen now"));
    // Without the screen flag there is no such offer.
    assert_eq!(
        blockers::answers("owner_action", &json!({"steps": ["tap Approve"]})).len(),
        3
    );

    let seen: SeenScreen = Arc::default();
    let s = seen.clone();
    let talk: Handler = Arc::new(move |call: &AgentCall| {
        s.lock().unwrap().push((
            "talk".into(),
            grants::session_decide(call.session_id, blockers::SCREEN_TOOL, &json!({"acts": []})),
        ));
        AgentReply {
            result: Some("I would open System Settings and click Allow.".into()),
            ..Default::default()
        }
    });
    let s = seen.clone();
    let x = Arc::new((w.db.clone(), w.root.clone(), w.step.id));
    let work: Handler = Arc::new(move |call: &AgentCall| {
        let (db, root, step_id) = &*x;
        s.lock().unwrap().push((
            call.prompt.to_string(),
            grants::session_decide(
                call.session_id,
                blockers::SCREEN_TOOL,
                &json!({"acts": [{"act": "click", "part": 4}]}),
            ),
        ));
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        ready(&RunTools::new(db.clone(), root, RUN, *step_id, call.session_id).unwrap());
        AgentReply {
            result: Some("Allowed, and the settings are saved.".into()),
            ..Default::default()
        }
    });
    chat_agent(
        &w,
        |said, prompt| {
            Some(match said {
                "Was würdest du klicken?" => r#"{"meaning": "talk"}"#.into(),
                "Mach es auf meinem Bildschirm" => r#"{"meaning": "answer", "answer": 1}"#.into(),
                "ja" => {
                    assert!(
                        prompt.contains("The chat so far:")
                            && prompt.contains("Jagnar: I'll do it on your screen now"),
                        "{prompt}"
                    );
                    r#"{"meaning": "confirm"}"#.into()
                }
                other => panic!("unexpected {other}"),
            })
        },
        talk,
        work,
    );
    assert!(matches!(
        say_(&w, "Was würdest du klicken?", &b),
        Said::Answer(_)
    ));
    let r = say_(&w, "Mach es auf meinem Bildschirm", &b);
    let Said::Blocker(Reply::Card(card)) = &r else {
        panic!("{r:?}")
    };
    assert!(card.starts_with("I'll do it on your screen now, while you are there:\n1. open System Settings\n2. click Allow for Jagnar"), "{card}");
    assert!(
        card.contains(blockers::SCREEN_TOOL) && card.ends_with("Confirm?"),
        "{card}"
    );
    assert!(
        db::grants_for(&w.db, w.plan, Some(w.step.id))
            .unwrap()
            .is_empty(),
        "nothing before the confirm"
    );

    let r = say_(&w, "ja", &b);
    let Said::Worked(a) = &r else { panic!("{r:?}") };
    assert_eq!(a.status, "done", "{a:?}");
    // The confirm granted the screen for this step only, said in the timeline.
    let g = db::grants_for(&w.db, w.plan, Some(w.step.id)).unwrap();
    assert_eq!(
        (
            g[0].target_kind.as_str(),
            g[0].target.as_str(),
            g[0].action.as_str(),
            g[0].step_id
        ),
        ("program", blockers::SCREEN_TOOL, "run", Some(w.step.id))
    );
    assert!(db::grants_for(&w.db, w.plan, None).unwrap().is_empty());
    assert_eq!(events(&w, GO_AHEAD_EVENT)[0].actor, "owner");
    // While it talked the screen was refused; in the attempt the grant lets it through, with Jagnar's own tools on.
    let seen = seen.lock().unwrap().clone();
    assert!(
        matches!(&seen[0], (w, Some(Decision::Need(_))) if w == "talk") || seen[0].1.is_none(),
        "{seen:?}"
    );
    let (prompt, d) = &seen[1];
    assert!(
        prompt.starts_with(WORK_MARK)
            && prompt.contains("1. open System Settings\n2. click Allow for Jagnar"),
        "{prompt}"
    );
    assert!(
        matches!(d, Some(Decision::Allow(why)) if why.starts_with("grant")),
        "{d:?}"
    );
    let attempt_req = w
        .env
        .requests()
        .into_iter()
        .find(|r| r.prompt.starts_with(WORK_MARK))
        .unwrap();
    assert!(attempt_req.index_tools);
    assert_eq!(attempt_req.mode, "auto");
    // Done by the runner's check: the blocker is resolved and its item gone.
    assert_eq!(db::step_get(&w.db, w.step.id).unwrap().status, Status::Done);
    assert_eq!(db::blocker_get(&w.db, b.id).unwrap().status, "resolved");
    assert!(items(&w).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// Read by meaning: never guessed, answers go to the blocker.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v7_unclear_words_are_asked_again_and_answers_go_to_the_blocker() {
    let w = world("chat-read-");
    let b = blocked_run(&w, grant_blocker());
    // The chat is read outside the run: the judge gives no answer here, as the test's text is not one.
    *w.env.judge_silent.lock().unwrap() = true;
    let reads: Arc<Mutex<Vec<String>>> = Arc::default();
    let r2 = reads.clone();
    let answer: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(Some(r#"{"meaning": "unclear", "plainer": "Should I work on it here now, or do you want to answer the question first?"}"#.into())));
    let a2 = answer.clone();
    chat_agent(
        &w,
        move |_, prompt| {
            r2.lock().unwrap().push(prompt.to_string());
            a2.lock().unwrap().clone()
        },
        nothing(),
        nothing(),
    );
    // No word list: "go ahead" is only what the model reads it as. Unclear: asked again, nothing runs, as often as it
    // stays unclear.
    for _ in 0..30 {
        let r = say_(&w, "go ahead", &b);
        assert_eq!(
            r,
            Said::Blocker(Reply::Ask(
                "Should I work on it here now, or do you want to answer the question first?".into()
            ))
        );
    }
    // No model at all: asked again with the answers.
    *answer.lock().unwrap() = None;
    let r = say_(&w, "do it here", &b);
    assert!(
        matches!(&r, Said::Blocker(Reply::Ask(q)) if q.contains("1) grant for this step")),
        "{r:?}"
    );
    assert_eq!(
        db::attempts(&w.db, w.step.id).unwrap().len(),
        1,
        "nothing ran"
    );
    assert_eq!(
        db::step_get(&w.db, w.step.id).unwrap().status,
        Status::SetAside
    );

    // An answer makes the card; the reader sees the chat so far; a confirm grants and reopens.
    *answer.lock().unwrap() = Some(r#"{"meaning": "answer", "answer": 1}"#.into());
    let r = say_(&w, "Gib es für diesen Schritt frei", &b);
    assert_eq!(r, Said::Blocker(Reply::Card("I'll add a grant to write host basevm999 for step 1 only, and run step 1 again. Confirm?".into())));
    *answer.lock().unwrap() = Some(r#"{"meaning": "confirm"}"#.into());
    let r = say_(&w, "ja", &b);
    assert!(
        matches!(&r, Said::Blocker(Reply::Resolved(d)) if d.contains(&"step 1 reopened".to_string())),
        "{r:?}"
    );
    let last = reads.lock().unwrap().last().cloned().unwrap();
    assert!(
        last.contains("The chat so far:\nOwner: go ahead\nJagnar: Should I work on it here now"),
        "{last}"
    );
    assert!(last.contains("Owner: Gib es für diesen Schritt frei\nJagnar: I'll add a grant to write host basevm999"), "{last}");
    assert_eq!(db::step_get(&w.db, w.step.id).unwrap().status, Status::Open);
    assert!(items(&w).is_empty());
    // Each word and each reply of the chat is a line of the run.
    assert_eq!(events(&w, OWNER_EVENT).len(), 33);
    assert_eq!(events(&w, ANSWER_EVENT).len(), 33);
    // A closed blocker's chat takes no more words.
    assert!(
        say(
            &w.db,
            cfg(&w),
            &w.env,
            &Controls::default(),
            b.id,
            "hello",
            &mut |_| {}
        )
        .unwrap_err()
        .contains("already resolved")
    );
}

#[test]
fn v7_a_step_the_run_is_working_is_not_worked_twice() {
    let w = world("chat-busy-");
    let b = blocked_run(&w, grant_blocker());
    chat_agent(
        &w,
        |_, _| Some(r#"{"meaning": "work"}"#.into()),
        nothing(),
        nothing(),
    );
    db::step_set_status(&w.db, w.step.id, Status::Working).unwrap();
    let r = say_(&w, "do it here", &b);
    let Said::Worked(a) = &r else { panic!("{r:?}") };
    assert_eq!(a.status, "busy");
    assert!(
        a.message.contains("being worked by the run right now"),
        "{}",
        a.message
    );
    assert_eq!(db::attempts(&w.db, w.step.id).unwrap().len(), 1);
    assert_eq!(db::blocker_get(&w.db, b.id).unwrap().status, "open");
}
