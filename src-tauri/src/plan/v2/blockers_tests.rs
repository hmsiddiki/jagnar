//! Typed blockers and the Inbox (V-6): one item per open blocker, made and removed only with it; the resolution card;
//! the owner's reply read by its meaning in any language (unclear or no model: asked again, never guessed); each
//! kind's answer writing its grant, brief line or note and reopening the step; and the run loop, with a scripted agent
//! in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{Brief, NewStep};
use crate::plan::v2::doctor;
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const RUN: &str = "run-blockers-1";
const MODEL: &str = "claude-opus-5-5";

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
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    let brief = Brief {
        goal: "A settings page for the shop".into(),
        design: vec![Decision {
            text: "WNMP serves the site".into(),
            why: "the owner's server runs WNMP".into(),
        }],
        ..Default::default()
    };
    db::plan_set_brief(&db, plan, &brief).unwrap();
    let setup = TurnSetup {
        provider: "claude-code".into(),
        ruled: true,
        ..Default::default()
    };
    World {
        _dir: dir,
        root,
        db,
        plan,
        env: FakeEnv::new(),
        setup,
    }
}

fn add_step(w: &World, number: &str) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: "Settings page".into(),
            goal: "The settings are saved".into(),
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

fn tools(w: &World, s: &Step) -> RunTools {
    RunTools::new(w.db.clone(), &w.root, RUN, s.id, "sess-1").unwrap()
}

/// The doctor was called for the step in this run: a decision or a stuck blocker is its to raise (section 10b).
fn doctor_called(w: &World, s: &Step) {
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
}

/// The doctor asks (step 49: its question goes to the plan's judge) and no judge answers: the runner raises the
/// blocker the doctor asked for.
fn doctor_blocks(w: &World, s: &Step, args: &Value) {
    tools(w, s).run_tool("step_blocked", args).unwrap();
    let asked = events(w, crate::plan::v2::tools::JUDGE_ASKED_EVENT);
    let d = &asked.last().unwrap().data;
    assert_eq!(d["doctor"], json!(true));
    let step = db::step_get(&w.db, s.id).unwrap();
    crate::plan::v2::blockers::raise(
        &w.db,
        &step,
        Some(RUN),
        &crate::plan::v2::run::asks::doctor_raise(d),
    )
    .unwrap();
}

/// The step is set aside, as the runner does when it is blocked.
fn set_aside(w: &World, s: &Step) {
    db::step_set_status(&w.db, s.id, Status::SetAside).unwrap();
}

fn blocker(w: &World) -> Blocker {
    db::blockers(&w.db, w.plan).unwrap().pop().unwrap()
}

/// The Inbox items that belong to blockers.
fn items(db: &Db) -> Vec<InboxItem> {
    crate::inbox::list(db)
        .unwrap()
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

/// The model that reads replies: `f(prompt)` gives its answer (None: no answer).
fn model(w: &World, f: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
    w.env.set_agent(move |call| {
        assert_eq!(call.mode, "plan", "only the reader is asked here");
        AgentReply {
            result: f(call.prompt),
            ..Default::default()
        }
    });
}

fn reader(w: &World) -> Reader<'_> {
    Reader {
        env: &w.env,
        setup: &w.setup,
        model: MODEL,
        judge: None,
    }
}

/// The owner's reply, as the prompt carries it.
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

fn grant_blocker(w: &World, s: &Step) -> Blocker {
    let t = tools(w, s);
    assert!(t.run_tool("grant_request", &json!({"kind": "host", "target": "basevm999", "action": "write", "why": "deploy the page"})).unwrap().contains("Asked once"));
    blocker(w)
}

// ---------------------------------------------------------------------------------------------------------------
// One Inbox item per open blocker, made and removed with it.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v6_one_item_per_open_blocker_removed_at_once_when_it_is_resolved() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    assert_eq!(
        (b.kind.as_str(), b.raised_by.as_str(), b.run_id.as_deref()),
        ("grant", "agent", Some(RUN))
    );
    assert_eq!(b.detail["target"], "basevm999");
    assert_eq!(
        b.answers,
        vec![
            "grant for this step",
            "grant for the plan",
            "grant for the whole project",
            "no, and don't ask again",
            "I'll do it myself",
            "skip the step"
        ]
    );
    set_aside(&w, &s);

    // Made by sync, once: syncing again makes no second item.
    assert!(sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap().is_empty());
    assert!(sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap().is_empty());
    let it = items(&w.db);
    assert_eq!(it.len(), 1);
    assert_eq!(it[0].key.as_deref(), Some(key(b.id).as_str()));
    assert_eq!(it[0].kind_of, "answer");
    assert!(
        it[0].text.contains("write host basevm999")
            && it[0].text.contains("1) grant for this step"),
        "{}",
        it[0].text
    );
    assert_eq!(it[0].form.as_ref().unwrap()["blocker_id"], b.id);
    assert_eq!(blocker(&w).inbox_id.as_deref(), Some(it[0].id.as_str()));
    assert_eq!(events(&w, ASKED_EVENT).len(), 1);

    // Nothing else takes it away: not a remove, a clear, a close or making room.
    assert!(!crate::inbox::remove(&w.db, &it[0].id).unwrap());
    assert!(!crate::inbox::clear(&w.db).unwrap());
    assert!(!crate::inbox::close(&w.db, &it[0].id).unwrap());
    assert_eq!(items(&w.db).len(), 1);

    // The card: the exact change in plain words; the item stays until the confirm and shows the card.
    let r = choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert_eq!(
        card,
        "I'll add a grant to write host basevm999 for step 3 only, and run step 3 again. Confirm?"
    );
    let it = items(&w.db);
    assert_eq!(it.len(), 1);
    assert!(
        it[0].text.contains("Waiting for your confirm"),
        "{}",
        it[0].text
    );
    assert_eq!(blocker(&w).inbox_id.as_deref(), Some(it[0].id.as_str()));
    // Nothing changed before the confirm.
    assert!(
        db::grants_for(&w.db, w.plan, Some(s.id))
            .unwrap()
            .is_empty()
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);

    let r = confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let Reply::Resolved(done) = r else {
        panic!("{r:?}")
    };
    assert!(done.iter().any(|d| d == "step 3 reopened"), "{done:?}");
    assert!(items(&w.db).is_empty(), "the item goes at once");
    let b = blocker(&w);
    assert_eq!(b.status, "resolved");
    assert!(b.pending.is_null());
    let g = db::grants_for(&w.db, w.plan, Some(s.id)).unwrap();
    assert_eq!(
        (
            g[0].target.as_str(),
            g[0].action.as_str(),
            g[0].step_id,
            g[0].granted_by.as_str()
        ),
        ("basevm999", "write", Some(s.id), "owner")
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    let e = &events(&w, RESOLVED_EVENT)[0];
    assert_eq!(e.actor, "owner");
    assert!(
        e.reason
            .starts_with("owner granted write host basevm999: grant")
            && e.reason.ends_with("step 3 reopened"),
        "{}",
        e.reason
    );
    // A resolved blocker cannot be answered again, and sync never brings its item back.
    assert!(
        confirm(&w.db, &w.db, b.id, Some(RUN))
            .unwrap_err()
            .contains("already resolved")
    );
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(items(&w.db).is_empty());
}

#[test]
fn v6_a_superseded_blocker_goes_with_its_item() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert_eq!(items(&w.db).len(), 1);
    // The step got done another way: the question is no longer asked.
    db::step_set_status(&w.db, s.id, Status::Done).unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(items(&w.db).is_empty());
    let b = db::blocker_get(&w.db, b.id).unwrap();
    assert_eq!(
        (b.status.as_str(), b.resolution.as_str()),
        ("dropped", "superseded: step 3 is done")
    );
    assert_eq!(events(&w, DROPPED_EVENT).len(), 1);

    // A blocker closed anywhere else loses its item at the next sync: no item outlives its blocker.
    let s2 = add_step(&w, "4");
    let t = tools(&w, &s2);
    t.run_tool(
        "step_blocked",
        &json!({"kind": "money", "need": "a paid map plan"}),
    )
    .unwrap();
    let b2 = blocker(&w);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert_eq!(items(&w.db).len(), 1);
    db::blocker_close(&w.db, b2.id, "dropped", "test").unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(items(&w.db).is_empty());
    // A dropped step's blocker goes too.
    let s3 = add_step(&w, "5");
    tools(&w, &s3)
        .run_tool(
            "step_blocked",
            &json!({"kind": "money", "need": "a paid font"}),
        )
        .unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert_eq!(items(&w.db).len(), 1);
    db::step_set_status(&w.db, s3.id, Status::Dropped).unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(items(&w.db).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// Confirm by meaning, in any language.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v6_a_reply_in_any_language_is_read_by_its_meaning() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    model(&w, |p| {
        assert!(p.contains(READER_SYSTEM), "{p}");
        let said = owner_said(p);
        Some(match said.as_str() {
            "Gib es für den ganzen Plan frei" => {
                assert!(
                    p.contains("No resolution card is waiting")
                        && p.contains("2. grant for the plan"),
                    "{p}"
                );
                r#"{"meaning": "answer", "answer": 2}"#.into()
            }
            "ja, mach das" => {
                assert!(
                    p.contains("I'll add a grant to write host basevm999 for the whole plan"),
                    "{p}"
                );
                "```json\n{\"meaning\": \"confirm\"}\n```".into()
            }
            other => panic!("unexpected reply {other}"),
        })
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "Gib es für den ganzen Plan frei",
        Some(RUN),
    )
    .unwrap();
    assert_eq!(r, Reply::Card("I'll add a grant to write host basevm999 for the whole plan, and run step 3 again. Confirm?".into()));
    assert!(
        db::grants_for(&w.db, w.plan, None).unwrap().is_empty(),
        "a pick is not a confirm"
    );
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "ja, mach das", Some(RUN)).unwrap();
    assert!(matches!(r, Reply::Resolved(_)), "{r:?}");
    let g = db::grants_for(&w.db, w.plan, None).unwrap();
    assert_eq!((g.len(), g[0].step_id), (1, None));
    assert!(items(&w.db).is_empty());
    assert_eq!(events(&w, READ_EVENT).len(), 2);
}

#[test]
fn v6_unclear_or_no_model_asks_again_and_never_guesses() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();

    // The model cannot tell: its plainer question goes back; nothing changes. No word list in the code: even a bare
    // "yes" is only what the model reads it as.
    model(&w, |_| {
        Some(r#"{"meaning": "unclear", "plainer": "Should step 3 get this for itself only, or for the whole plan?"}"#.into())
    });
    for said in ["yes", "hmm", "ok whatever"] {
        let r = reply(&w.db, &w.db, &reader(&w), b.id, said, Some(RUN)).unwrap();
        assert_eq!(
            r,
            Reply::Ask("Should step 3 get this for itself only, or for the whole plan?".into())
        );
    }
    // A pick out of range, or no number, is not guessed either.
    model(&w, |_| Some(r#"{"meaning": "answer", "answer": 9}"#.into()));
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "the ninth", Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Ask(q) if q.contains("1) grant for this step")),
        "{r:?}"
    );
    model(&w, |_| Some(r#"{"meaning": "answer"}"#.into()));
    assert!(matches!(
        reply(&w.db, &w.db, &reader(&w), b.id, "that one", Some(RUN)).unwrap(),
        Reply::Ask(_)
    ));
    // An answer that cannot be read, and no model at all: asked again with the answers.
    model(&w, |_| Some("I think they mean yes".into()));
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Ask(q) if q.starts_with("Which do you want? 1) grant for this step")),
        "{r:?}"
    );
    model(&w, |_| None);
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Ask(q) if q.contains("2) grant for the plan")),
        "{r:?}"
    );
    assert!(
        events(&w, READ_EVENT)
            .last()
            .unwrap()
            .reason
            .contains("could not be read")
    );

    // With a card waiting: unclear asks plainer about the card, a confirm without a card is no confirm.
    choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap();
    model(&w, |_| Some(r#"{"meaning": "unclear"}"#.into()));
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Ask(q) if q.starts_with("Should I do this: I'll add a grant")),
        "{r:?}"
    );
    // No count: asked again as often as it stays unclear.
    for _ in 0..30 {
        assert!(matches!(
            reply(&w.db, &w.db, &reader(&w), b.id, "maybe", Some(RUN)).unwrap(),
            Reply::Ask(_)
        ));
    }
    // Declined: the card goes, the question stands, the item stays.
    model(&w, |_| Some(r#"{"meaning": "decline"}"#.into()));
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "nein", Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Declined(q) if q.contains("Left as it is")),
        "{r:?}"
    );
    let b = blocker(&w);
    assert!(b.pending.is_null());
    assert_eq!(b.status, "open");
    assert_eq!(items(&w.db).len(), 1);
    assert!(!items(&w.db)[0].text.contains("Waiting for your confirm"));
    // A confirm with no card waiting is no confirm.
    model(&w, |_| Some(r#"{"meaning": "confirm"}"#.into()));
    assert!(matches!(
        reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap(),
        Reply::Ask(_)
    ));
    assert!(
        db::grants_for(&w.db, w.plan, Some(s.id))
            .unwrap()
            .is_empty()
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    assert_eq!(blocker(&w).status, "open");
}

#[test]
fn a_different_answer_while_a_card_waits_makes_a_new_card() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap();
    model(&w, |_| Some(r#"{"meaning": "answer", "answer": 6}"#.into()));
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "actually just skip it",
        Some(RUN),
    )
    .unwrap();
    assert_eq!(r, Reply::Card("I'll drop step 3 (Settings page) from the plan; steps that need it keep waiting. Confirm?".into()));
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Dropped);
    assert!(
        db::grants_for(&w.db, w.plan, Some(s.id))
            .unwrap()
            .is_empty()
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Each kind: typed, and its answer writes what the card said.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn raise_points_are_typed() {
    let w = world();
    let s = add_step(&w, "3");
    let t = tools(&w, &s);
    // A grant names exactly what.
    let e = t
        .run_tool(
            "step_blocked",
            &json!({"kind": "grant", "need": "the shared folder", "tried": "the docs"}),
        )
        .unwrap_err();
    assert!(e.contains("missing: target_kind, target, action"), "{e}");
    let e = t
        .run_tool("step_blocked", &json!({"kind": "grant", "need": "x", "tried": "y", "target_kind": "planet", "target": "mars", "action": "write"}))
        .unwrap_err();
    assert!(e.contains("target_kind is one of"), "{e}");
    t.run_tool(
        "step_blocked",
        &json!({"kind": "grant", "need": "write the shared folder", "tried": "the docs", "target_kind": "path", "target": "/srv/shared", "action": "write", "host": "basevm376"}),
    )
    .unwrap();
    assert_eq!(
        grant_words(&blocker(&w).detail),
        "write path /srv/shared on basevm376"
    );
    // A design change brings its proposal; an owner action its guided steps.
    let e = t
        .run_tool(
            "step_blocked",
            &json!({"kind": "design_change", "need": "WNMP has no PHP 8.3", "tried": "the docs"}),
        )
        .unwrap_err();
    assert!(e.contains("proposal"), "{e}");
    let e = t
        .run_tool(
            "step_blocked",
            &json!({"kind": "owner_action", "need": "approve the 2FA prompt", "tried": "the docs"}),
        )
        .unwrap_err();
    assert!(e.contains("guided steps"), "{e}");
    // A decision's answers are its options (raised by the doctor); another kind keeps the agent's answers as suggestions.
    doctor_called(&w, &s);
    doctor_blocks(
        &w,
        &s,
        &json!({"kind": "decision", "need": "where settings live", "tried": "the brief", "answers": ["one JSON row", "a table"]}),
    );
    let d = blocker(&w);
    assert_eq!(
        d.answers,
        vec![
            "pick: one JSON row",
            "pick: a table",
            "my own choice",
            "let Jagnar pick"
        ]
    );
    doctor_blocks(
        &w,
        &s,
        &json!({"kind": "stuck", "need": "x", "tried": "y", "answers": ["call the host"]}),
    );
    let st = blocker(&w);
    assert_eq!(
        st.answers,
        doctor::STUCK_ANSWERS
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(st.detail["suggested"], json!(["call the host"]));
    // A secret gets its name in the credential store.
    t.run_tool(
        "step_blocked",
        &json!({"kind": "secret", "need": "the SMTP password"}),
    )
    .unwrap();
    assert_eq!(blocker(&w).detail["name"], "THE_SMTP_PASSWORD");
    t.run_tool(
        "step_blocked",
        &json!({"kind": "secret", "need": "the DB login", "name": "DB_PASSWORD"}),
    )
    .unwrap();
    assert_eq!(blocker(&w).detail["name"], "DB_PASSWORD");
    assert_eq!(secret_name(&json!({}), "2fa code"), "SECRET_2FA_CODE");
}

#[test]
fn a_decision_becomes_a_brief_design_line() {
    let w = world();
    let s = add_step(&w, "3");
    doctor_called(&w, &s);
    doctor_blocks(
        &w,
        &s,
        &json!({"kind": "decision", "need": "where settings live", "tried": "the brief", "options": ["one JSON row", "a table per setting"]}),
    );
    let b = blocker(&w);
    set_aside(&w, &s);
    let Reply::Card(card) = choose(&w.db, &w.db, b.id, 1, "", Some(RUN)).unwrap() else {
        panic!()
    };
    assert!(
        card.starts_with("I'll add to the brief's Design: \"a table per setting\""),
        "{card}"
    );
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    let d = brief.design.last().unwrap();
    assert_eq!(d.text, "a table per setting");
    assert!(
        d.why
            .contains("the owner's pick for step 3: where settings live"),
        "{}",
        d.why
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);

    // The owner's own choice needs his words: asked for them, then written.
    let s2 = add_step(&w, "4");
    doctor_called(&w, &s2);
    doctor_blocks(
        &w,
        &s2,
        &json!({"kind": "decision", "need": "the cache", "tried": "the brief"}),
    );
    let b2 = blocker(&w);
    assert_eq!(
        choose(&w.db, &w.db, b2.id, 0, "", Some(RUN)).unwrap(),
        Reply::Ask("Which choice should it be? Say it in a line.".into())
    );
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 1, "value": "no cache at all"}"#.into())
    });
    let Reply::Card(card) = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b2.id,
        "keine Cache, bitte",
        Some(RUN),
    )
    .unwrap() else {
        panic!()
    };
    assert!(card.contains("\"no cache at all\""), "{card}");
    confirm(&w.db, &w.db, b2.id, Some(RUN)).unwrap();
    assert_eq!(
        db::plan_get(&w.db, w.plan)
            .unwrap()
            .brief
            .design
            .last()
            .unwrap()
            .text,
        "no cache at all"
    );

    // Let Jagnar pick: the step is told to decide and record it.
    let s3 = add_step(&w, "5");
    doctor_called(&w, &s3);
    doctor_blocks(
        &w,
        &s3,
        &json!({"kind": "decision", "need": "the date format", "tried": "the brief"}),
    );
    let b3 = blocker(&w);
    choose(&w.db, &w.db, b3.id, 1, "", Some(RUN)).unwrap();
    confirm(&w.db, &w.db, b3.id, Some(RUN)).unwrap();
    let f = db::facts(&w.db, w.plan).unwrap();
    assert!(
        f.iter().any(|f| f.kind == "promise"
            && f.for_step == "5"
            && f.text.contains("Pick one, record it")),
        "{f:?}"
    );
}

#[test]
fn a_design_change_changes_the_brief_as_confirmed() {
    let w = world();
    let s = add_step(&w, "3");
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &json!({"kind": "design_change", "need": "WNMP has no PHP 8.3", "tried": "the WNMP docs", "proposal": "Laragon serves the site", "replaces": "WNMP serves the site", "why": "it has PHP 8.3"}),
        )
        .unwrap();
    let b = blocker(&w);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(
        items(&w.db)[0]
            .text
            .contains("Proposed for the brief: Laragon serves the site")
    );
    let Reply::Card(card) = choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap() else {
        panic!()
    };
    assert_eq!(
        card,
        "I'll change the brief: Design \"Laragon serves the site\" in place of \"WNMP serves the site\", and run step 3 again. Confirm?"
    );
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    let lines: Vec<&str> = brief.design.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(lines, vec!["Laragon serves the site"]);
    assert_eq!(brief.design[0].why, "it has PHP 8.3");
    assert!(items(&w.db).is_empty());

    // Changed the owner's way: his line goes in.
    let s2 = add_step(&w, "4");
    tools(&w, &s2)
        .run_tool("step_blocked", &json!({"kind": "design_change", "need": "no queue", "tried": "docs", "proposal": "add Redis"}))
        .unwrap();
    let b2 = blocker(&w);
    choose(
        &w.db,
        &w.db,
        b2.id,
        1,
        "use the database as the queue",
        Some(RUN),
    )
    .unwrap();
    confirm(&w.db, &w.db, b2.id, Some(RUN)).unwrap();
    assert_eq!(
        db::plan_get(&w.db, w.plan)
            .unwrap()
            .brief
            .design
            .last()
            .unwrap()
            .text,
        "use the database as the queue"
    );
}

#[test]
fn money_owner_action_and_stuck_answers() {
    let w = world();
    // money: no goes to the brief's Not doing.
    let s = add_step(&w, "3");
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &json!({"kind": "money", "need": "a paid map plan"}),
        )
        .unwrap();
    let b = blocker(&w);
    set_aside(&w, &s);
    choose(&w.db, &w.db, b.id, 1, "", Some(RUN)).unwrap();
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    assert_eq!(
        db::plan_get(&w.db, w.plan).unwrap().brief.not_doing,
        vec!["a paid map plan"]
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);

    // owner_action: the guided steps in the item; done is noted for the step. The owner has answered something in
    // this plan already, so the question goes to the plan's judge first; it is not on record, and the runner raises
    // the step's own blocker.
    let s2 = add_step(&w, "4");
    let m = tools(&w, &s2)
        .run_tool("step_blocked", &json!({"kind": "owner_action", "need": "approve the 2FA prompt", "tried": "the saved sign-in", "steps": ["open the phone", "tap Approve"]}))
        .unwrap();
    assert!(m.contains("the plan's judge"), "{m}");
    let asked = events(&w, crate::plan::v2::tools::JUDGE_ASKED_EVENT);
    let d = &asked.last().unwrap().data;
    assert_eq!(d["kind"], json!(ON_RECORD));
    raise(
        &w.db,
        &db::step_get(&w.db, s2.id).unwrap(),
        Some(RUN),
        &Raise {
            kind: "owner_action".into(),
            need: "approve the 2FA prompt".into(),
            tried: "the saved sign-in".into(),
            detail: d["detail"].clone(),
            by: "agent".into(),
        },
    )
    .unwrap();
    let b2 = blocker(&w);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    let it = items(&w.db);
    assert!(
        it[0].text.contains("1. open the phone\n2. tap Approve"),
        "{}",
        it[0].text
    );
    choose(&w.db, &w.db, b2.id, 0, "", Some(RUN)).unwrap();
    confirm(&w.db, &w.db, b2.id, Some(RUN)).unwrap();
    assert!(
        db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.for_step == "4" && f.text == "The owner did it: approve the 2FA prompt")
    );
    assert!(items(&w.db).is_empty());

    // stuck: retry with my note needs the note, then gives it to the step.
    let s3 = add_step(&w, "5");
    doctor_called(&w, &s3);
    doctor_blocks(
        &w,
        &s3,
        &json!({"kind": "stuck", "need": "the test host is down", "tried": "three approaches"}),
    );
    let b3 = blocker(&w);
    assert_eq!(
        choose(&w.db, &w.db, b3.id, 0, "", Some(RUN)).unwrap(),
        Reply::Ask("What should the note to the step say?".into())
    );
    let Reply::Card(card) = choose(
        &w.db,
        &w.db,
        b3.id,
        0,
        "it is back up on port 8081",
        Some(RUN),
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(
        card,
        "I'll give step 5 your note: \"it is back up on port 8081\", and run step 5 again. Confirm?"
    );
    confirm(&w.db, &w.db, b3.id, Some(RUN)).unwrap();
    let f = db::facts(&w.db, w.plan).unwrap();
    assert!(
        f.iter().any(|f| f.kind == "promise"
            && f.for_step == "5"
            && f.text == "The owner's note: it is back up on port 8081"),
        "{f:?}"
    );
    assert!(
        choose(&w.db, &w.db, b3.id, 0, "x", Some(RUN))
            .unwrap_err()
            .contains("already resolved")
    );
}

#[test]
fn an_owner_action_answered_in_words_gives_the_step_those_words() {
    // Live: "which fruit?" could only be asked as an owner_action; "mango" was read as done and the word was lost.
    let w = world();
    let s = add_step(&w, "7");
    tools(&w, &s)
        .run_tool("step_blocked", &json!({"kind": "owner_action", "need": "The owner's favourite fruit, as one word", "tried": "searched the facts", "steps": ["reply with your favourite fruit"]}))
        .unwrap();
    let b = blocker(&w);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    model(&w, |p| {
        assert!(
            p.contains("here's my answer (needs the owner's own words as value)"),
            "{p}"
        );
        assert!(p.contains("picks \"here's my answer\""), "{p}");
        Some(r#"{"meaning":"answer","answer":2,"value":"mango"}"#.into())
    });
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "mango", Some(RUN)).unwrap();
    assert_eq!(
        r,
        Reply::Card(
            "I'll give step 7 your answer: \"mango\", and run step 7 again. Confirm?".into()
        )
    );
    // Picked without words, it asks for them.
    assert_eq!(
        choose(&w.db, &w.db, b.id, 1, "", Some(RUN)).unwrap(),
        Reply::Ask("What is your answer for the step?".into())
    );
    choose(&w.db, &w.db, b.id, 1, "mango", Some(RUN)).unwrap();
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    assert!(
        db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.for_step == "7" && f.text == "The owner's answer: mango")
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    assert!(items(&w.db).is_empty());
}

#[test]
fn a_secret_goes_to_the_credential_store_only() {
    let w = world();
    let s = add_step(&w, "3");
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &json!({"kind": "secret", "need": "the SMTP password", "name": "SMTP_PASSWORD"}),
        )
        .unwrap();
    let b = blocker(&w);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert_eq!(
        items(&w.db)[0].form.as_ref().unwrap()["secret"],
        "SMTP_PASSWORD"
    );
    // Picked in the chat: pointed to the form, never asked for in the chat.
    let r = choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Ask(q) if q.starts_with("Enter SMTP_PASSWORD in this Inbox item's form")),
        "{r:?}"
    );
    assert!(
        answer_secret(&w.db, &w.db, &|_, _, _| Ok(()), b.id, "", Some(RUN)).unwrap()
            != Reply::Resolved(vec![])
    );

    let kept: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let k = kept.clone();
    let put = move |p: &str, n: &str, v: &str| {
        k.lock().unwrap().push((p.into(), n.into(), v.into()));
        Ok(())
    };
    let value = "s3cr3t-Value-91";
    let r = answer_secret(&w.db, &w.db, &put, b.id, value, Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Resolved(d) if d.contains(&"step 3 reopened".to_string())),
        "{r:?}"
    );
    assert_eq!(
        *kept.lock().unwrap(),
        vec![(
            "p1".to_string(),
            "SMTP_PASSWORD".to_string(),
            value.to_string()
        )]
    );
    assert!(items(&w.db).is_empty());
    // The value is nowhere else.
    let timeline = format!("{:?}", db::timeline(&w.db, w.plan, 0).unwrap());
    let blockers = format!("{:?}", db::blockers(&w.db, w.plan).unwrap());
    let inbox = format!("{:?}", crate::inbox::list(&w.db).unwrap());
    let facts = format!("{:?}", db::facts(&w.db, w.plan).unwrap());
    for t in [timeline, blockers, inbox, facts] {
        assert!(!t.contains(value));
    }
    // Only a secret blocker takes a secret.
    let s2 = add_step(&w, "4");
    tools(&w, &s2)
        .run_tool(
            "step_blocked",
            &json!({"kind": "money", "need": "a paid plan"}),
        )
        .unwrap();
    assert!(
        answer_secret(&w.db, &w.db, &put, blocker(&w).id, "x", Some(RUN))
            .unwrap_err()
            .contains("not a secret")
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The run loop.
// ---------------------------------------------------------------------------------------------------------------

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

fn env_items(w: &World) -> Vec<InboxItem> {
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

/// V-6 in the run: a blocked step gets one Inbox item (through the core, which tells the windows), the run goes on;
/// the confirm removes the item at once, and the next run works the step with the grant.
#[test]
fn v6_in_the_run_one_item_per_blocker_and_the_confirmed_step_runs_again() {
    let w = world();
    let s = add_step(&w, "1");
    let other = add_step(&w, "2");
    db::check_remove(
        &w.db,
        db::checks(&w.db, w.plan, Some(other.id)).unwrap()[0].id,
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(other.id),
        "file",
        &json!({"path": "2.txt", "contains": "done"}),
    )
    .unwrap();
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply::default();
        }
        let step = db::steps(&db, plan).unwrap().into_iter().find(|s| s.status == Status::Working).unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        let granted = !db::grants_for(&db, plan, Some(step.id)).unwrap().is_empty();
        if step.number == "1" && !granted {
            t.run_tool(
                "step_blocked",
                &json!({"kind": "grant", "need": "write the shared folder", "tried": "the docs", "target_kind": "path", "target": "/srv/shared", "action": "write"}),
            )
            .unwrap();
        } else {
            std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
            t.run_tool("step_ready", &json!({"summary": "written", "claims": [{"claim": "the file says done", "proof": "check"}]})).unwrap();
        }
        AgentReply { result: Some("Done.".into()), ..Default::default() }
    });
    let report = run(&w, RUN);
    assert_eq!(
        report.done,
        vec!["2"],
        "the run goes on with everything else"
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::SetAside);
    let it = env_items(&w);
    assert_eq!(it.len(), 1, "{it:?}");
    let b = blocker(&w);
    assert_eq!(it[0].key.as_deref(), Some(key(b.id).as_str()));
    assert_eq!(
        (b.raised_by.as_str(), b.run_id.as_deref()),
        ("agent", Some(RUN))
    );
    assert!(
        it[0].title.starts_with("Step 1 needs a grant"),
        "{}",
        it[0].title
    );

    // The owner confirms in the Inbox: the item goes at once, the step is open again.
    let inbox = EnvInbox(&w.env);
    choose(&w.db, &inbox, b.id, 0, "", None).unwrap();
    assert_eq!(env_items(&w).len(), 1);
    confirm(&w.db, &inbox, b.id, None).unwrap();
    assert!(env_items(&w).is_empty());
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);

    let report = run(&w, "run-blockers-2");
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(report.status, "finished");
    assert!(env_items(&w).is_empty());
}

/// A grant asked while the step goes on: when the step gets done without it, its blocker and item go at the run's end.
#[test]
fn v6_a_step_done_without_what_it_asked_for_takes_its_item_away() {
    let w = world();
    let s = add_step(&w, "1");
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply::default();
        }
        let step = db::steps(&db, plan).unwrap().into_iter().find(|s| s.status == Status::Working).unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        if call.turn == 1 {
            t.run_tool("grant_request", &json!({"kind": "host", "target": "basevm999", "action": "write", "why": "deploy"})).unwrap();
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
        }
        t.run_tool("step_ready", &json!({"summary": "written", "claims": [{"claim": "1.txt says done", "proof": "check"}]})).unwrap();
        AgentReply { result: Some("Done.".into()), ..Default::default() }
    });
    let report = run(&w, RUN);
    assert_eq!(report.done, vec!["1"]);
    assert!(db::blockers_open(&w.db, w.plan).unwrap().is_empty());
    assert_eq!(
        db::blockers(&w.db, w.plan).unwrap()[0].resolution,
        "superseded: step 1 is done"
    );
    assert!(env_items(&w).is_empty());
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
}

/// The doctor's owner decision is a typed `stuck` blocker raised by the doctor, with its item.
#[test]
fn the_doctors_question_is_a_typed_stuck_blocker() {
    let w = world();
    let s = add_step(&w, "3");
    let d = doctor::Diagnosis {
        question: "May the run write 1.txt on the live site?".into(),
        reasons: "outside the plan's world".into(),
        answers: vec!["write it there".into()],
        ..Default::default()
    };
    let b = doctor::ask_owner(&w.db, Some(RUN), &s, &d).unwrap();
    assert_eq!(
        (b.kind.as_str(), b.raised_by.as_str(), b.run_id.as_deref()),
        ("stuck", "doctor", Some(RUN))
    );
    assert_eq!(
        b.answers,
        doctor::STUCK_ANSWERS
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
    );
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    let it = items(&w.db);
    assert!(
        it[0].text.contains("Suggested: write it there")
            && it[0].text.contains("Why only you: outside"),
        "{}",
        it[0].text
    );
}

#[test]
fn a_design_change_to_a_steps_check_replaces_the_check_the_runner_runs() {
    // Windows live proof (step 32): "Check 12: ... works from there" was confirmed as a brief line only, so the runner
    // ran the old check and the same question came again.
    let w = world();
    let s = add_step(&w, "3");
    let old = "the backup matches; `php qlopy-auto/tool/release.php list` works from there.";
    let (kind, spec) = crate::plan::v2::import::check_from_words(old);
    db::check_add(&w.db, w.plan, Some(s.id), &kind, &spec).unwrap();
    let new = "the backup matches; `php ../qlopy-auto/tool/release.php list` works from the project folder.";
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &json!({"kind": "design_change", "need": "the check's path is wrong where the runner runs it", "tried": "ran it from both folders",
                    "proposal": format!("Check 3: {new}"), "replaces": format!("Check 3: {old}"), "why": "checks run from the project folder"}),
        )
        .unwrap();
    let b = blocker(&w);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    let design_before = db::plan_get(&w.db, w.plan).unwrap().brief.design;
    let Reply::Card(card) = choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap() else {
        panic!()
    };
    assert_eq!(
        card,
        format!(
            "I'll change step 3's check \"{old}\" to \"{new}\", and run step 3 again. Confirm?"
        )
    );
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let checks = db::checks(&w.db, w.plan, Some(s.id)).unwrap();
    assert_eq!(
        checks.len(),
        2,
        "replaced, not added (the step's own check stays)"
    );
    assert!(
        !checks
            .iter()
            .any(|c| c.spec["command"] == "php qlopy-auto/tool/release.php list")
    );
    assert_eq!(
        checks[1].spec["command"],
        "php ../qlopy-auto/tool/release.php list"
    );
    assert!(
        db::plan_get(&w.db, w.plan).unwrap().brief.design == design_before,
        "a check is not a brief line"
    );
}

// Live (bank b8 on 0.1.92, step 7): a check whose command was the plan's sentence could never run; the step's agent
// filed a design change with a runnable replacement and the run set the step aside and asked the owner. A replacement
// the runner runs itself and that passes now swaps the check at once, with a timeline line, and no question is made.
fn prose_check(w: &World, s: &Step, old: &str) -> i64 {
    // As an earlier import made it: the sentence itself as the command.
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"text": old, "command": old}),
    )
    .unwrap()
    .id
}

fn swap_request(id: i64, old: &str, new: &str) -> Value {
    json!({"kind": "design_change", "need": format!("Check {id} of step 7 must be replaced: its command is the plan's sentence, which bash cannot run"),
           "tried": "ran it", "proposal": format!("Check {id}: {new}"), "replaces": format!("Check {id}: {old}"), "why": "the sentence is not a program"})
}

#[test]
fn a_runnable_passing_replacement_for_a_check_that_cannot_run_is_swapped_without_asking_the_owner()
{
    let w = world();
    let s = add_step(&w, "7");
    let old = "tests with the setting on and off, and the page cache stores nothing";
    let id = prose_check(&w, &s, old);
    let new = "the replacement is the command check `echo swapped ok` (exit 0)";
    let r = tools(&w, &s)
        .run_tool("step_blocked", &swap_request(id, old, new))
        .unwrap();
    assert!(r.contains("replaced"), "{r}");
    let checks = db::checks(&w.db, w.plan, Some(s.id)).unwrap();
    assert!(
        checks.iter().all(|c| c.spec["command"] != old),
        "the old check is gone"
    );
    assert!(
        checks
            .iter()
            .any(|c| c.kind == "command" && c.spec["command"] == "echo swapped ok")
    );
    // The same check, in its place, keeps the plan's words for the plan file.
    let same = checks.iter().find(|c| c.id == id).expect("the same check");
    assert_eq!(same.spec["command"], "echo swapped ok");
    assert_eq!(crate::plan::v2::view::check_words(same), old);
    let line = db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .find(|e| e.event == "check_replaced")
        .expect("a timeline line");
    assert!(
        line.reason.contains(&id.to_string()) && line.reason.contains(old),
        "{}",
        line.reason
    );
    assert!(line.reason.contains("echo swapped ok"), "{}", line.reason);
    assert!(
        db::blockers(&w.db, w.plan).unwrap().is_empty(),
        "no blocker, no owner question"
    );
}

#[test]
fn a_replacement_that_does_not_pass_or_a_check_that_runs_keeps_the_owner_question() {
    let w = world();
    let s = add_step(&w, "7");
    let old = "tests with the setting on and off";
    let id = prose_check(&w, &s, old);
    // The replacement fails: today's behaviour.
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &swap_request(id, old, "the command check `sh -c 'exit 3'`"),
        )
        .unwrap();
    assert!(
        db::checks(&w.db, w.plan, Some(s.id))
            .unwrap()
            .iter()
            .any(|c| c.id == id)
    );
    assert_eq!(db::blockers(&w.db, w.plan).unwrap().len(), 1);
    // A check that is a real command is never swapped this way, even for a passing replacement.
    let w = world();
    let s = add_step(&w, "7");
    let real = "`php tests/run.php` passes";
    let (kind, spec) = crate::plan::v2::import::check_from_words(real);
    let id = db::check_add(&w.db, w.plan, Some(s.id), &kind, &spec)
        .unwrap()
        .id;
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &swap_request(id, real, "the command check `echo fine`"),
        )
        .unwrap();
    assert!(
        db::checks(&w.db, w.plan, Some(s.id))
            .unwrap()
            .iter()
            .any(|c| c.id == id)
    );
    assert_eq!(db::blockers(&w.db, w.plan).unwrap().len(), 1);
}

// ---------------------------------------------------------------------------------------------------------------
// Live 2026-12-08 (plan 5, step 7, "the owner's favourite fruit"): the question that needed a word was an owner action
// answered with "done" and no word; the step blocked again and again (three questions open at once); the word the
// owner gave waited for a confirm that never came.
// ---------------------------------------------------------------------------------------------------------------

/// The step asks the owner for a value only he knows (`asks`), with no guided steps.
fn asks_blocked(w: &World, s: &Step, run: &str, need: &str) -> Result<String, String> {
    RunTools::new(w.db.clone(), &w.root, run, s.id, "sess-1")
        .unwrap()
        .run_tool(
            "step_blocked",
            &json!({"kind": "owner_action", "need": need, "tried": "searched the project and the facts", "asks": "Which fruit is your favourite? One word."}),
        )
}

/// The step asks the owner to do something with his own hands (guided steps).
fn hands_blocked(w: &World, s: &Step, run: &str, need: &str) -> Result<String, String> {
    RunTools::new(w.db.clone(), &w.root, run, s.id, "sess-1")
        .unwrap()
        .run_tool(
            "step_blocked",
            &json!({"kind": "owner_action", "need": need, "tried": "the saved sign-in", "steps": ["open the phone", "tap Approve"]}),
        )
}

#[test]
fn a_question_that_asks_for_a_value_offers_no_done_and_the_answer_goes_to_the_step_at_once() {
    let w = world();
    let s = add_step(&w, "7");
    asks_blocked(&w, &s, RUN, "The owner's favourite fruit, as one word").unwrap();
    let b = blocker(&w);
    set_aside(&w, &s);
    let offered: Vec<String> = answers(&b.kind, &b.detail)
        .into_iter()
        .map(|(_, w)| w)
        .collect();
    assert_eq!(
        offered,
        vec!["here's my answer", "skip"],
        "no \"done\" for a value"
    );
    assert_eq!(b.answers, offered);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    let it = items(&w.db);
    assert!(
        it[0]
            .text
            .contains("Which fruit is your favourite? One word."),
        "{}",
        it[0].text
    );
    assert!(!it[0].text.contains("What to do"), "{}", it[0].text);

    // Picked without the word: asked for it, nothing noted.
    assert_eq!(
        choose(&w.db, &w.db, b.id, 0, "", Some(RUN)).unwrap(),
        Reply::Ask("What is your answer for the step?".into())
    );
    assert_eq!(db::blocker_get(&w.db, b.id).unwrap().status, "open");

    // The owner's word is the answer: it goes to the step at once, no confirm asked.
    let r = choose(&w.db, &w.db, b.id, 0, "mango", Some(RUN)).unwrap();
    let Reply::Resolved(done) = r else {
        panic!("{r:?}")
    };
    assert!(
        done.contains(&"your answer for step 7: mango".to_string()),
        "{done:?}"
    );
    assert!(
        db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.for_step == "7" && f.text == "The owner's answer: mango")
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    assert_eq!(db::blocker_get(&w.db, b.id).unwrap().status, "resolved");
    assert!(items(&w.db).is_empty());
    assert_eq!(
        events(&w, RESOLVED_EVENT).len(),
        1,
        "still kept in the timeline"
    );
}

#[test]
fn an_owner_action_without_steps_or_asks_is_sent_back() {
    let w = world();
    let s = add_step(&w, "7");
    let err = RunTools::new(w.db.clone(), &w.root, RUN, s.id, "sess-1")
        .unwrap()
        .run_tool(
            "step_blocked",
            &json!({"kind": "owner_action", "need": "the fruit", "tried": "the facts"}),
        )
        .unwrap_err();
    assert!(err.contains("asks"), "{err}");
}

#[test]
fn a_step_blocked_again_keeps_its_one_question() {
    let w = world();
    let s = add_step(&w, "7");
    hands_blocked(&w, &s, "run-a", "approve the 2FA prompt").unwrap();
    let first = blocker(&w);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some("run-a")).unwrap();

    // A new run works the step again and it blocks on the same thing, said another way.
    db::step_set_status(&w.db, s.id, Status::Open).unwrap();
    let said = hands_blocked(&w, &s, "run-b", "approve the sign-in prompt on the phone").unwrap();
    assert!(said.contains(&format!("Blocker {} ", first.id)), "{said}");
    let open = db::blockers_open(&w.db, w.plan).unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].id, first.id);
    assert_eq!(open[0].need, "approve the sign-in prompt on the phone");
    assert_eq!(open[0].run_id.as_deref(), Some("run-b"));
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some("run-b")).unwrap();
    let it = items(&w.db);
    assert_eq!(it.len(), 1, "{it:?}");
    assert!(
        it[0]
            .text
            .contains("approve the sign-in prompt on the phone"),
        "{}",
        it[0].text
    );
}

fn raw_blocker(w: &World, s: &Step, need: &str) -> Blocker {
    let b = db::blocker_add(
        &w.db,
        w.plan,
        Some(s.id),
        "owner_action",
        need,
        "looked",
        &["done".into(), "skip".into()],
    )
    .unwrap();
    db::blocker_set_detail(
        &w.db,
        b.id,
        &json!({"steps": ["reply with your fruit"]}),
        "agent",
        Some("old-run"),
    )
    .unwrap();
    db::blocker_get(&w.db, b.id).unwrap()
}

#[test]
fn copies_from_earlier_runs_become_one_question_and_a_waiting_answer_reaches_the_step() {
    let w = world();
    let s = add_step(&w, "7");
    let b3 = raw_blocker(&w, &s, "the fruit, first ask");
    let b5 = raw_blocker(&w, &s, "the fruit, second ask");
    let b6 = raw_blocker(&w, &s, "the fruit, third ask");
    set_aside(&w, &s);
    db::blocker_set_pending(
        &w.db,
        b3.id,
        &json!({"act": "answer", "answer": "here's my answer", "card": "I'll give step 7 your answer: \"mango\", and run step 7 again. Confirm?", "value": "mango"}),
    )
    .unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(db::blockers_open(&w.db, w.plan).unwrap().is_empty());
    assert_eq!(db::blocker_get(&w.db, b3.id).unwrap().status, "resolved");
    for b in [&b5, &b6] {
        let now = db::blocker_get(&w.db, b.id).unwrap();
        assert_eq!(now.status, "dropped");
        assert!(
            now.resolution
                .contains(&format!("answered in blocker {}", b3.id)),
            "{}",
            now.resolution
        );
    }
    assert!(
        db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.for_step == "7" && f.text == "The owner's answer: mango")
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    assert!(items(&w.db).is_empty());

    // No answer waiting: the newest question stays, the older copies are closed as replaced.
    let s2 = add_step(&w, "8");
    let older = raw_blocker(&w, &s2, "the colour, first ask");
    let newer = raw_blocker(&w, &s2, "the colour, second ask");
    set_aside(&w, &s2);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    let open = db::blockers_open(&w.db, w.plan).unwrap();
    assert_eq!(
        open.iter().map(|b| b.id).collect::<Vec<_>>(),
        vec![newer.id]
    );
    let gone = db::blocker_get(&w.db, older.id).unwrap();
    assert_eq!(gone.status, "dropped");
    assert!(
        gone.resolution
            .contains(&format!("replaced by blocker {}", newer.id)),
        "{}",
        gone.resolution
    );
    assert_eq!(items(&w.db).len(), 1);
}

#[path = "decisions_tests.rs"]
mod decisions;

// ---------------------------------------------------------------------------------------------------------------
// Step 49b: a reply the reader cannot read goes to the plan's judge.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn an_unreadable_reply_is_read_by_the_plans_judge_and_never_guessed() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    set_aside(&w, &s);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    // The reply is read outside the run: a judge with no answer leaves the reader asking again.
    *w.env.judge_silent.lock().unwrap() = true;
    let judged = Arc::new(Mutex::new(None::<String>));
    let j = judged.clone();
    model(&w, move |p| {
        if p.contains("QUESTION (reply)") {
            assert!(
                p.contains("The owner's reply:\nthe second, like last time"),
                "{p}"
            );
            assert!(p.contains("2. grant for the plan"), "{p}");
            return j.lock().unwrap().clone();
        }
        Some(
            r#"{"meaning": "unclear", "plainer": "For this step only, or the whole plan?"}"#.into(),
        )
    });
    let judge_reader = || Reader {
        env: &w.env,
        setup: &w.setup,
        model: MODEL,
        judge: Some(crate::plan::v2::runjudge::Judge {
            db: &w.db,
            env: &w.env,
            setup: &w.setup,
            plan_id: w.plan,
            model: "judge-big".into(),
            root: w.root.clone(),
            log_file: None,
        }),
    };
    let said = "the second, like last time";

    // No answer from the judge: asked again plainer, as before.
    let r = reply(&w.db, &w.db, &judge_reader(), b.id, said, Some(RUN)).unwrap();
    assert_eq!(
        r,
        Reply::Ask("For this step only, or the whole plan?".into())
    );
    // The judge is unsure: its question goes to the owner; nothing changes.
    *judged.lock().unwrap() = Some(
        json!({"verdict": "ask_owner", "problem": "Did you mean the grant for the whole plan?", "checked": "the case",
               "options": [], "recommended": 0})
        .to_string(),
    );
    let r = reply(&w.db, &w.db, &judge_reader(), b.id, said, Some(RUN)).unwrap();
    assert_eq!(
        r,
        Reply::Ask("Did you mean the grant for the whole plan?".into())
    );
    assert!(db::grants_for(&w.db, w.plan, None).unwrap().is_empty());
    // The judge reads it from the case: the answer it picks makes the card, as the reader's would.
    *judged.lock().unwrap() = Some(
        json!({"verdict": "decided", "answer": "2", "why": "the owner granted this host for the plan in step 1",
               "rests_on": "the case history"})
        .to_string(),
    );
    let r = reply(&w.db, &w.db, &judge_reader(), b.id, said, Some(RUN)).unwrap();
    assert!(
        matches!(&r, Reply::Card(c) if c.contains("for the whole plan")),
        "{r:?}"
    );
    let read = events(&w, READ_EVENT);
    assert!(
        read.last()
            .unwrap()
            .reason
            .contains("read as answer 2 (by the plan's judge, judge-big)"),
        "{:?}",
        read.last().unwrap().reason
    );
    // The judge's log has the question.
    let log = crate::plan::v2::runjudge::log(&w.db, w.plan).unwrap();
    assert!(
        log.iter()
            .any(|e| e.kind == "question" && e.text.starts_with("reply: ")),
        "{log:?}"
    );
}

#[test]
fn the_judges_reading_of_a_reply_is_a_number_a_confirm_or_unclear() {
    let m = judge_meaning("2: the owner's server", "x");
    assert_eq!(
        (m.meaning.as_str(), m.answer, m.value.as_str()),
        ("answer", Some(2), "the owner's server")
    );
    assert_eq!(judge_meaning("Answer 1", "x").answer, Some(1));
    assert_eq!(judge_meaning("confirm.", "x").meaning, "confirm");
    assert_eq!(judge_meaning("Decline", "x").meaning, "decline");
    for a in ["maybe", "0", "the plan one"] {
        assert_eq!(judge_meaning(a, "x").meaning, "unclear", "{a}");
    }
}

#[test]
fn the_owners_own_answer_to_the_judges_consultation_is_the_final_word() {
    let w = world();
    let s = add_step(&w, "3");
    let r = Raise {
        kind: "decision".into(),
        need: "keep the old orders or start clean".into(),
        tried: "the brief and the database".into(),
        detail: json!({"options": ["start clean", "keep them"], "recommended": 1}),
        by: "judge".into(),
    };
    let b = raise(&w.db, &s, Some(RUN), &r).unwrap();
    set_aside(&w, &s);
    // 1) start clean (recommended)  2) keep them  3) my own choice
    let c = choose(
        &w.db,
        &w.db,
        b.id,
        2,
        "keep only this year's orders",
        Some(RUN),
    )
    .unwrap();
    assert!(matches!(c, Reply::Card(_)), "{c:?}");
    assert!(matches!(
        confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap(),
        Reply::Resolved(_)
    ));
    let log = crate::plan::v2::runjudge::log(&w.db, w.plan).unwrap();
    assert!(
        log.iter()
            .any(|e| e.kind == "owner" && e.text.contains("keep only this year's orders")),
        "{log:?}"
    );
    let settled = events(&w, JUDGE_SETTLED_EVENT);
    assert_eq!(settled.len(), 1);
    assert!(
        settled[0].data["instruction"]
            .as_str()
            .unwrap()
            .contains("keep only this year's orders"),
        "{:?}",
        settled[0].data
    );
    // An answer to a blocker the judge did not raise is no consultation.
    let b2 = grant_blocker(&w, &add_step(&w, "4"));
    choose(&w.db, &w.db, b2.id, 0, "", Some(RUN)).unwrap();
    confirm(&w.db, &w.db, b2.id, Some(RUN)).unwrap();
    assert_eq!(events(&w, JUDGE_SETTLED_EVENT).len(), 1);
}

/// Live 2026-12-10 (Zorin, plan b9 "py-dates"): a run was set aside on a decision (which date format); the retro after
/// it proposed lesson change 11, "use day/month/year". The owner then settled the blocker the other way (ISO, written
/// to the brief as a Design line), and change 11 stayed open in the Inbox against his answer. When the owner settles a
/// blocker, the plan's judge reads the waiting lessons beside his answer by meaning: one that touches the same
/// question is closed as superseded, with its Inbox item; one about something else stays.
#[test]
fn a_settled_blocker_closes_the_waiting_lessons_on_the_same_question() {
    use crate::plan::v2::change::{self, Edit};
    let w = world();
    let s = add_step(&w, "3");
    let r = Raise {
        kind: "decision".into(),
        need: "Which date format do the printed dates use?".into(),
        tried: "the brief and the tests".into(),
        detail: json!({"options": ["day/month/year", "ISO (2026-12-10)"]}),
        by: "agent".into(),
    };
    let b = raise(&w.db, &s, Some(RUN), &r).unwrap();
    set_aside(&w, &s);
    let lesson = |add: &str| {
        change::propose_edits(
            &w.db,
            w.plan,
            Some(RUN),
            crate::plan::v2::retro::PROPOSED_BY,
            "the run's retro: it would have saved work",
            vec![Edit::Brief {
                part: "design".into(),
                add: add.into(),
                remove: String::new(),
                why: "it would have saved work".into(),
                steps: vec!["3".into()],
            }],
        )
        .unwrap()
    };
    let dates = lesson("Dates are printed day/month/year (10/12/2026)");
    let other = lesson("Every script reads its input as UTF-8");

    // 1) day/month/year  2) ISO  ...: the owner picks ISO and confirms.
    assert!(matches!(
        choose(&w.db, &w.db, b.id, 1, "", Some(RUN)).unwrap(),
        Reply::Card(_)
    ));
    assert!(matches!(
        confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap(),
        Reply::Resolved(_)
    ));

    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = asked.clone();
    let id = dates.id;
    model(&w, move |p| {
        if !p.contains("QUESTION (lessons_settled)") {
            return None;
        }
        seen.lock().unwrap().push(p.to_string());
        Some(
            json!({"verdict": "decided", "answer": "change 11 asks for the format the owner just settled the other way",
                   "why": "the owner picked ISO", "rests_on": "the owner's answer", "superseded": [id]})
            .to_string(),
        )
    });
    let j = crate::plan::v2::runjudge::Judge {
        db: &w.db,
        env: &w.env,
        setup: &w.setup,
        plan_id: w.plan,
        model: "judge-big".into(),
        root: w.root.clone(),
        log_file: None,
    };
    let closed = close_settled_lessons(&j, b.id, Some(RUN)).unwrap();
    assert_eq!(closed, vec![dates.id]);
    assert_eq!(change::get(&w.db, dates.id).unwrap().status, "superseded");
    assert_eq!(change::get(&w.db, other.id).unwrap().status, "proposed");
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "one question for all the waiting lessons");
        assert!(asked[0].contains("ISO (2026-12-10)"), "{}", asked[0]);
        assert!(asked[0].contains("Which date format"), "{}", asked[0]);
        assert!(
            asked[0].contains("Dates are printed day/month/year") && asked[0].contains("UTF-8"),
            "the judge reads every waiting lesson: {}",
            asked[0]
        );
    }
    let sup = events(&w, crate::plan::v2::change::SUPERSEDED_EVENT);
    assert_eq!(sup.len(), 1);
    assert!(
        sup[0].reason.contains("the owner's answer"),
        "{}",
        sup[0].reason
    );

    // Settled again: a lesson already closed is not closed twice, and the one about something else stays.
    let closed = close_settled_lessons(&j, b.id, Some(RUN)).unwrap();
    assert!(closed.is_empty());
    assert_eq!(change::get(&w.db, other.id).unwrap().status, "proposed");
}

// ---------------------------------------------------------------------------------------------------------------
// Live 2026-12-12: "stop process 35992" was asked, the owner answered for any test server the run started, and the
// grant written was bound to that one number. Requests name what a process is, and a reply keeps its breadth.
// ---------------------------------------------------------------------------------------------------------------

fn stop_request(w: &World, s: &Step, target: &str) -> Blocker {
    let r = tools(w, s)
        .run_tool(
            "grant_request",
            &json!({"kind": "process", "target": target, "action": "stop", "why": "the test server it started"}),
        )
        .unwrap();
    assert!(r.contains("Asked once"), "{r}");
    set_aside(w, s);
    blocker(w)
}

fn plan_grants(w: &World) -> Vec<(String, String, String)> {
    db::grants_for(&w.db, w.plan, None)
        .unwrap()
        .into_iter()
        .map(|g| (g.target_kind, g.target, g.action))
        .collect()
}

const BROAD: &str = "The run may stop any test server it started itself for this plan, like the php -S server on \
port 8765, on this computer; it may also write and post to its own copy site";

#[test]
fn a_broad_reply_keeps_its_breadth_and_the_card_shows_every_grant() {
    let w = world();
    let s = add_step(&w, "3");
    let b = stop_request(&w, &s, "php.exe port 8765");
    assert_eq!(b.need, "stop process php.exe port 8765");
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 2, "breadth": ["own_servers", "own_site"]}"#.into())
    });
    let r = reply(&w.db, &w.db, &reader(&w), b.id, BROAD, Some(RUN)).unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    for part in [
        "stop process php.exe port 8765",
        "stop process test servers started by this run",
        "write url the run's own copy site",
    ] {
        assert!(card.contains(part), "{part}: {card}");
    }
    assert!(plan_grants(&w).is_empty(), "a card is not a confirm");
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN));
    // The model above answers again; a confirm is what it must read now.
    drop(r);
    model(&w, |_| Some(r#"{"meaning": "confirm"}"#.into()));
    let r = reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap();
    assert!(matches!(r, Reply::Resolved(_)), "{r:?}");
    let got = plan_grants(&w);
    assert!(
        got.contains(&("process".into(), "php.exe port 8765".into(), "stop".into())),
        "{got:?}"
    );
    assert!(
        got.contains(&(
            "process".into(),
            "test servers started by this run".into(),
            "stop".into()
        )),
        "{got:?}"
    );
    assert!(
        got.contains(&(
            "url".into(),
            "the run's own copy site".into(),
            "write".into()
        )),
        "{got:?}"
    );
    assert_eq!(got.len(), 3, "{got:?}");

    // A later session: the same server under a new number is covered.
    let plan = db::plan_get(&w.db, w.plan).unwrap();
    let mut g = crate::plan::v2::grants::Gate::for_step(
        &w.db,
        w.plan,
        Some(s.id),
        &w.root,
        &w.root.join(&plan.file),
    )
    .unwrap();
    g.describe = Some(|_| {
        crate::own_process::Seen::Is(crate::own_process::ProcInfo {
            name: "php.exe".into(),
            cmdline: "php.exe -S 127.0.0.1:8765 -t public".into(),
            ports: vec![8765],
        })
    });
    let d = g.command("taskkill //PID 51234 //F", None);
    assert!(d.allowed(), "{d:?}");
}

#[test]
fn a_reply_naming_only_the_exact_thing_gives_only_that() {
    let w = world();
    let s = add_step(&w, "3");
    let b = stop_request(&w, &s, "php.exe port 8765");
    model(&w, |_| Some(r#"{"meaning": "answer", "answer": 2}"#.into()));
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "yes, that php server on 8765",
        Some(RUN),
    )
    .unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(
        !card.contains("started by this run") && !card.contains("copy site"),
        "{card}"
    );
    model(&w, |_| Some(r#"{"meaning": "confirm"}"#.into()));
    reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap();
    assert_eq!(
        plan_grants(&w),
        vec![(
            "process".to_string(),
            "php.exe port 8765".to_string(),
            "stop".to_string()
        )]
    );
}

#[test]
fn a_reply_cannot_widen_a_grant_past_the_closed_list_of_breadths() {
    let w = world();
    let s = add_step(&w, "3");
    let b = stop_request(&w, &s, "php.exe port 8765");
    // Names the model might invent for "stop anything", "every process", "git history": none is on the list.
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 2, "breadth": ["any_process", "everything", "force_push", "*"]}"#.into())
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "stop anything you like, force-push too",
        Some(RUN),
    )
    .unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(
        !card.contains("everything") && !card.contains("force"),
        "{card}"
    );
    model(&w, |_| Some(r#"{"meaning": "confirm"}"#.into()));
    reply(&w.db, &w.db, &reader(&w), b.id, "yes", Some(RUN)).unwrap();
    assert_eq!(plan_grants(&w).len(), 1, "{:?}", plan_grants(&w));
}

#[test]
fn a_breadth_is_never_given_by_a_no() {
    let w = world();
    let s = add_step(&w, "3");
    let b = stop_request(&w, &s, "php.exe port 8765");
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 4, "breadth": ["own_servers"]}"#.into())
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "no, never any server",
        Some(RUN),
    )
    .unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(!card.contains("started by this run"), "{card}");
}

#[cfg(unix)]
#[test]
fn a_stop_request_for_a_running_number_is_worded_by_its_program_and_a_gone_one_is_dropped() {
    let w = world();
    let s = add_step(&w, "3");
    let mut c = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = c.id().to_string();
    let r = tools(&w, &s)
        .run_tool(
            "grant_request",
            &json!({"kind": "process", "target": pid, "action": "stop", "why": "the server it started"}),
        )
        .unwrap();
    assert!(r.contains("Asked once"), "{r}");
    let b = blocker(&w);
    assert_eq!(b.need, "stop process sleep cmd 30", "{b:?}");
    assert!(
        !b.detail["target"].as_str().unwrap().contains(&pid),
        "{b:?}"
    );
    c.kill().unwrap();
    c.wait().unwrap();
    let r = tools(&w, &s)
        .run_tool(
            "grant_request",
            &json!({"kind": "process", "target": pid, "action": "stop", "why": "the server it started"}),
        )
        .unwrap();
    assert!(r.contains("already exited"), "{r}");
    assert_eq!(
        db::blockers_open(&w.db, w.plan).unwrap().len(),
        1,
        "no second question"
    );
}

/// A grant raised through step_blocked for a process number is worded as what the process is, never the bare number.
#[test]
fn a_blocked_grant_to_stop_a_process_number_is_asked_as_what_the_process_is() {
    let w = world();
    let s = add_step(&w, "3");
    let pid = std::process::id().to_string();
    tools(&w, &s)
        .run_tool(
            "step_blocked",
            &json!({"kind": "grant", "need": "stop the test server", "tried": "the docs", "target_kind": "process", "target": pid, "action": "stop"}),
        )
        .unwrap();
    let d = blocker(&w).detail;
    let target = d["target"].as_str().unwrap();
    assert_ne!(target, pid, "{d}");
    assert!(!target.trim().chars().all(|c| c.is_ascii_digit()), "{d}");
}

/// Seen 2026-12-16 on the Windows PC: one false scan alarm raised an owner question in each of four steps, and the
/// owner got four questions. A blocker with the same cause as another step's open question joins it: one Inbox item
/// names every step, and the owner's one answer settles them all, each in its own step.
#[test]
fn one_cause_in_several_steps_is_one_question_and_one_answer_settles_all() {
    let w = world();
    let (s1, s2) = (add_step(&w, "1"), add_step(&w, "2"));
    tools(&w, &s1)
        .run_tool("step_blocked", &json!({"kind": "owner_action", "need": "Tell the runner the copied plugin's lines are no secret", "tried": "explained it twice", "steps": ["reply"]}))
        .unwrap();
    let lead = blocker(&w);
    tools(&w, &s2)
        .run_tool("step_blocked", &json!({"kind": "owner_action", "need": "Clear the secret scan on qp-auth (false positives)", "tried": "the judge called them false", "steps": ["reply"]}))
        .unwrap();
    let second = blocker(&w);
    set_aside(&w, &s1);
    set_aside(&w, &s2);
    // Step 2's question is new and may share step 1's cause (the runner's judge reads it; here it is the same).
    let found = merge_candidates(&w.db, w.plan).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].0.id, found[0].1[0].id), (second.id, lead.id));
    join(
        &w.db,
        &second,
        &lead,
        Some(RUN),
        "the same false scan alarm",
    )
    .unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();

    let all = items(&w.db);
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(
        all[0].title.starts_with("Steps 1, 2 need"),
        "{}",
        all[0].title
    );
    assert!(
        all[0]
            .text
            .contains("The same question holds step 2: your one answer settles both."),
        "{}",
        all[0].text
    );
    assert_eq!(events(&w, MERGED_EVENT).len(), 1);

    choose(
        &w.db,
        &w.db,
        lead.id,
        1,
        "they are no secrets, go on",
        Some(RUN),
    )
    .unwrap();
    confirm(&w.db, &w.db, lead.id, Some(RUN)).unwrap();
    for (s, b) in [(&s1, lead.id), (&s2, second.id)] {
        assert_eq!(db::blocker_get(&w.db, b).unwrap().status, "resolved");
        assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
        assert!(
            db::facts(&w.db, w.plan)
                .unwrap()
                .iter()
                .any(|f| f.for_step == s.number
                    && f.text == "The owner's answer: they are no secrets, go on"),
            "step {}",
            s.number
        );
    }
    assert!(items(&w.db).is_empty());
}

#[test]
fn a_new_question_is_compared_with_other_steps_open_ones_of_its_kind() {
    let w = world();
    let (s1, s2, s3) = (add_step(&w, "1"), add_step(&w, "2"), add_step(&w, "3"));
    for (s, need) in [(&s1, "first"), (&s2, "second")] {
        tools(&w, s)
            .run_tool("step_blocked", &json!({"kind": "owner_action", "need": need, "tried": "looked", "steps": ["reply"]}))
            .unwrap();
    }
    tools(&w, &s3)
        .run_tool("step_blocked", &json!({"kind": "money", "need": "pay for the domain", "tried": "", "amount": "10 USD"}))
        .ok();
    let found = merge_candidates(&w.db, w.plan).unwrap();
    // Step 2's question may share step 1's cause; the money question has no other of its kind.
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0.step_id, Some(s2.id));
    assert_eq!(found[0].1.len(), 1);
    assert_eq!(found[0].1[0].step_id, Some(s1.id));
    // Compared and found different: never compared again.
    mark_compared(&w.db, &found[0].0).unwrap();
    assert!(merge_candidates(&w.db, w.plan).unwrap().is_empty());
}
