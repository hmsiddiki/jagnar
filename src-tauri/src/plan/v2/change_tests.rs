//! Plan change cards (V-11): a change asked in chat pauses only the steps it touches (a step at work stops at a safe
//! point and writes its handover; every other step goes on), shows a card in plain words with the exact change,
//! applies only on the owner's confirm (read by its meaning in any language; unclear or no model: asked again, never
//! guessed), writes the timeline and resumes. A newer change takes a waiting one's place; a decline leaves the plan as
//! it is. The doctor's split goes the same way. An outside edit of the plan file is not read: the view is written
//! again and the timeline says so once. The run loop is driven by a scripted agent in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::TurnSetup;
use crate::plan::v2::blockers::EnvInbox;
use crate::plan::v2::db::Brief;
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::Path;
use std::sync::Arc;

const RUN: &str = "run-change-1";
const MODEL: &str = "test-model";

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    env: FakeEnv,
    setup: TurnSetup,
}

fn test_setup() -> TurnSetup {
    TurnSetup {
        provider: "codex".into(),
        ruled: true,
        ..Default::default()
    }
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
        constraints: vec!["PHP 8.2 only".into()],
        not_doing: vec!["no own web server".into()],
        ..Default::default()
    };
    db::plan_set_brief(&db, plan, &brief).unwrap();
    World {
        _dir: dir,
        root,
        db,
        plan,
        env: FakeEnv::new(),
        setup: test_setup(),
    }
}

/// A step whose check is `<number>.txt` containing "done".
fn add_step(w: &World, number: &str, title: &str, needs: &[&str]) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: title.into(),
            goal: format!("{number}.txt says done"),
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

fn three_steps(w: &World) -> (Step, Step, Step) {
    (
        add_step(w, "1", "Settings form", &[]),
        add_step(w, "2", "Save the settings", &[]),
        add_step(w, "3", "Settings report", &[]),
    )
}

fn step(w: &World, id: i64) -> Step {
    db::step_get(&w.db, id).unwrap()
}

/// The Inbox items that belong to plan changes.
fn items(db: &Db) -> Vec<InboxItem> {
    crate::inbox::list(db)
        .unwrap()
        .into_iter()
        .filter(|i| {
            i.key
                .as_deref()
                .is_some_and(|k| k.starts_with(CHANGE_KEY_PREFIX))
        })
        .collect()
}

/// The same, in the core's Inbox (the run's).
fn env_items(w: &World) -> Vec<InboxItem> {
    w.env
        .inbox()
        .into_iter()
        .filter(|i| {
            i.key
                .as_deref()
                .is_some_and(|k| k.starts_with(CHANGE_KEY_PREFIX))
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

/// The owner's words, as the plan agent's question carries them.
fn owner_said(prompt: &str) -> String {
    prompt
        .split("The owner says:\n")
        .nth(1)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// The plan agent: `f(prompt)` gives its answer (None: no answer at all). Only the plan agent is asked here.
fn planner(w: &World, f: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
    w.env.set_agent(move |call| {
        assert_eq!(call.mode, "plan", "only the plan agent is asked here");
        assert!(call.prompt.starts_with(PLANNER_SYSTEM), "{}", call.prompt);
        AgentReply {
            result: f(call.prompt),
            ..Default::default()
        }
    });
}

fn chat(w: &World) -> Chat<'_> {
    Chat {
        db: &w.db,
        inbox: &w.db,
        reader: Reader {
            env: &w.env,
            setup: &w.setup,
            model: MODEL,
            judge: None,
        },
        controls: None,
        run_id: Some(RUN),
        view: Some(w.root.join("PLAN.md")),
    }
}

/// The plan agent's reading of a change to step 2: its goal and a new check.
const STEP2_CHANGE: &str = r#"{"meaning": "change", "why": "saving must be proved", "edits": [{"op": "change_step", "step": 2, "goal": "2.txt says saved", "add_checks": [{"kind": "file", "spec": {"path": "2.txt", "contains": "saved"}}]}]}"#;

// ---------------------------------------------------------------------------------------------------------------
// Reading and checking a change.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_plan_agents_answer_is_read() {
    let r = parse_reading("Here it is:\n```json\n{\"meaning\": \"Change\", \"why\": \"w\", \"edits\": [{\"op\": \"drop_step\", \"step\": 4}, {\"op\": \"brief\", \"part\": \"design\", \"add\": \"x\", \"steps\": [2, \"3\"]}]}\n```").unwrap();
    assert_eq!(r.meaning, "change");
    assert_eq!(r.edits[0], Edit::DropStep { step: "4".into() });
    assert!(
        matches!(&r.edits[1], Edit::Brief { steps, .. } if steps == &vec!["2".to_string(), "3".to_string()])
    );
    assert_eq!(r.unreadable, None);
    // Edits it cannot read are said, not dropped quietly.
    let r =
        parse_reading(r#"{"meaning": "change", "edits": [{"op": "rename_everything"}]}"#).unwrap();
    assert!(r.edits.is_empty() && r.unreadable.is_some(), "{r:?}");
    // No meaning, or one that is not among the five, is no reading.
    assert_eq!(parse_reading(r#"{"meaning": "maybe"}"#), None);
    assert_eq!(parse_reading("they said yes"), None);
    let r = parse_reading(r#"{"meaning": "unclear", "plainer": "Which step?"}"#).unwrap();
    assert_eq!(
        (r.meaning.as_str(), r.plainer.as_str()),
        ("unclear", "Which step?")
    );
}

#[test]
fn edits_that_cannot_be_applied_are_named() {
    let w = world();
    let (_, s2, _) = three_steps(&w);
    db::step_set_status(&w.db, s2.id, Status::Dropped).unwrap();
    let edits: Vec<Edit> = serde_json::from_value(json!([
        {"op": "add_step", "title": " ", "after": "9", "checks": [{"kind": "ftp", "spec": {}}]},
        {"op": "change_step", "step": "1"},
        {"op": "change_step", "step": "3", "needs": ["3"], "remove_checks": [999]},
        {"op": "split_step", "step": "1", "sub_steps": [{"title": "half"}]},
        {"op": "drop_step", "step": "2"},
        {"op": "brief", "part": "design", "remove": "Apache serves the site"},
        {"op": "brief", "part": "colour", "add": "blue"},
        {"op": "brief", "part": "goal", "add": ""},
        {"op": "add_step", "title": "New", "checks": [{"kind": "command", "spec": {"command": ""}}]},
    ]))
    .unwrap();
    let p = problems(&w.db, w.plan, &edits).unwrap().unwrap();
    for part in [
        "a new step needs a title",
        "the plan has no step 9",
        "a check's kind is one of",
        "the change to step 1 changes nothing",
        "step 3 cannot need itself",
        "step 3 has no check 999",
        "each sub-step of step 1 needs at least one check (\"half\" has none)",
        "step 2 is dropped already",
        "the brief's Design has no line \"Apache serves the site\"",
        "a brief edit's part is one of",
        "a new goal needs its words",
        "a command check needs its command in the spec",
    ] {
        assert!(p.contains(part), "{part:?} missing in {p}");
    }
    assert!(
        problems(&w.db, w.plan, &[])
            .unwrap()
            .unwrap()
            .contains("it names no edit")
    );
    let ok: Vec<Edit> = serde_json::from_value(json!([{"op": "brief", "part": "design", "remove": "wnmp serves the site", "add": "nginx serves the site"}])).unwrap();
    assert_eq!(
        problems(&w.db, w.plan, &ok).unwrap(),
        None,
        "a brief line is matched as the brief has it, any case"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The card, the Inbox item and the confirm.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v11_a_change_asked_in_chat_is_a_card_that_waits_for_the_confirm_in_any_language() {
    let w = world();
    let (s1, s2, s3) = three_steps(&w);
    planner(&w, |p| {
        Some(match owner_said(p).as_str() {
            "Schritt 2 soll das Speichern beweisen: 2.txt muss saved enthalten" => {
                assert!(p.contains("No plan change card is waiting"), "{p}");
                assert!(
                    p.contains("- 2 Save the settings [open]")
                        && p.contains("- design: WNMP serves the site"),
                    "{p}"
                );
                assert!(
                    p.contains("{\"op\": \"split_step\""),
                    "the plan agent is told how edits are written: {p}"
                );
                STEP2_CHANGE.into()
            }
            "ja, mach das" => {
                assert!(
                    p.contains("The plan change card waiting for the owner's confirm"),
                    "{p}"
                );
                assert!(
                    p.contains("Change step 2 (Save the settings): goal \"2.txt says saved\""),
                    "{p}"
                );
                assert!(p.contains("Owner: Schritt 2 soll"), "the chat so far: {p}");
                "```json\n{\"meaning\": \"confirm\"}\n```".into()
            }
            other => panic!("unexpected words {other}"),
        })
    });
    let ch = chat(&w);
    let r = say(
        &ch,
        w.plan,
        None,
        "Schritt 2 soll das Speichern beweisen: 2.txt muss saved enthalten",
    )
    .unwrap();
    let Answer::Card(card) = r else {
        panic!("{r:?}")
    };
    assert_eq!(
        card,
        "Change step 2 (Save the settings): goal \"2.txt says saved\"; add the check \"2.txt contains \"saved\"\"\n\
         Paused until you decide: step 2. Every other step goes on.\nConfirm?"
    );
    let c = pending(&w.db, w.plan).unwrap().pop().unwrap();
    assert_eq!(
        (c.proposed_by.as_str(), c.step_id, c.why.as_str()),
        ("owner", Some(s2.id), "saving must be proved")
    );

    // Nothing changed before the confirm; only step 2 is paused.
    assert_eq!(step(&w, s2.id).goal, "2.txt says done");
    assert_eq!(db::checks(&w.db, w.plan, Some(s2.id)).unwrap().len(), 1);
    assert!(holding(&w.db, &step(&w, s2.id)).unwrap().is_some());
    assert!(holding(&w.db, &s1).unwrap().is_none() && holding(&w.db, &s3).unwrap().is_none());
    assert_eq!(events(&w, PROPOSED_EVENT).len(), 1);
    assert!(
        events(&w, PAUSED_EVENT)[0]
            .reason
            .contains("pauses step 2 until you decide; every other step goes on")
    );

    // One Inbox item, with the card; made once, and nothing but its change takes it away.
    let it = items(&w.db);
    assert_eq!(it.len(), 1);
    assert_eq!(it[0].key.as_deref(), Some(key(c.id).as_str()));
    assert_eq!(it[0].title, "Plan change for step 2: confirm?");
    assert!(
        it[0].text.starts_with("Change step 2 (Save the settings)")
            && it[0].text.contains("Why: saving must be proved"),
        "{}",
        it[0].text
    );
    assert_eq!(it[0].form.as_ref().unwrap()["type"], "plan_change");
    assert_eq!(it[0].form.as_ref().unwrap()["change_id"], c.id);
    assert!(sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap().is_empty());
    assert_eq!(items(&w.db).len(), 1);
    assert_eq!(events(&w, ASKED_EVENT).len(), 1);
    assert!(!crate::inbox::remove(&w.db, &it[0].id).unwrap());
    assert!(!crate::inbox::clear(&w.db).unwrap());
    assert!(!crate::inbox::close(&w.db, &it[0].id).unwrap());
    assert_eq!(items(&w.db).len(), 1);

    // The confirm, read by its meaning: applied, the item gone at once, the timeline and the view written, resumed.
    let r = say(&ch, w.plan, None, "ja, mach das").unwrap();
    let Answer::Applied(done) = &r else {
        panic!("{r:?}")
    };
    assert!(
        done[0].starts_with("step 2 changed: goal \"2.txt says saved\", added check"),
        "{done:?}"
    );
    assert!(
        r.words().starts_with("Done: step 2 changed"),
        "{}",
        r.words()
    );
    assert!(items(&w.db).is_empty());
    assert_eq!(get(&w.db, c.id).unwrap().status, "applied");
    assert_eq!(step(&w, s2.id).goal, "2.txt says saved");
    assert_eq!(db::checks(&w.db, w.plan, Some(s2.id)).unwrap().len(), 2);
    assert!(holding(&w.db, &step(&w, s2.id)).unwrap().is_none());
    let applied = events(&w, APPLIED_EVENT);
    assert_eq!((applied.len(), applied[0].actor.as_str()), (1, "owner"));
    assert!(
        applied[0]
            .reason
            .starts_with(&format!("plan change {} confirmed: step 2 changed", c.id)),
        "{}",
        applied[0].reason
    );
    assert!(
        events(&w, RESUMED_EVENT)[0]
            .reason
            .contains("step 2 goes on"),
        "{:?}",
        events(&w, RESUMED_EVENT)
    );
    let view = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
    assert!(view.contains("2.txt says saved"), "{view}");
    // Each of the owner's words, how they were read and what was answered are in the timeline.
    assert_eq!(events(&w, OWNER_EVENT).len(), 2);
    assert_eq!(events(&w, READ_EVENT).len(), 2);
    assert_eq!(events(&w, ANSWER_EVENT).len(), 2);
    // A decided change cannot be decided again.
    assert!(confirm(&ch, c.id).unwrap_err().contains("already applied"));
    assert!(leave(&ch, c.id).unwrap_err().contains("already applied"));
}

#[test]
fn v11_unclear_or_no_model_asks_again_and_never_guesses() {
    let w = world();
    let (_, s2, _) = three_steps(&w);
    let ch = chat(&w);

    // No card waiting: a confirm or a decline is no confirm or decline; talk is answered; nothing changes.
    planner(&w, |_| Some(r#"{"meaning": "confirm"}"#.into()));
    let r = say(&ch, w.plan, None, "yes").unwrap();
    assert!(
        matches!(&r, Answer::Ask(q) if q.starts_with("What should change in the plan?")),
        "{r:?}"
    );
    planner(&w, |_| Some(r#"{"meaning": "decline"}"#.into()));
    assert!(matches!(
        say(&ch, w.plan, None, "no").unwrap(),
        Answer::Ask(_)
    ));
    planner(&w, |_| {
        Some(r#"{"meaning": "talk", "answer": "Dropping step 2 would leave step 3 waiting for it."}"#.into())
    });
    assert_eq!(
        say(&ch, w.plan, None, "what if step 2 goes?").unwrap(),
        Answer::Talk("Dropping step 2 would leave step 3 waiting for it.".into())
    );
    planner(&w, |_| Some(r#"{"meaning": "talk"}"#.into()));
    assert!(
        matches!(say(&ch, w.plan, None, "hm?").unwrap(), Answer::Ask(_)),
        "talk with no answer is asked again"
    );
    // A change that cannot be made exact: asked again with what is wrong, nothing proposed.
    planner(&w, |_| {
        Some(r#"{"meaning": "change", "edits": [{"op": "rename_everything"}]}"#.into())
    });
    let r = say(&ch, w.plan, None, "rename it all").unwrap();
    assert!(
        matches!(&r, Answer::Ask(q) if q.starts_with("I could not make that into an exact change (")),
        "{r:?}"
    );
    planner(&w, |_| {
        Some(r#"{"meaning": "change", "edits": [{"op": "drop_step", "step": 9}], "plainer": "Which step do you mean?"}"#.into())
    });
    let r = say(&ch, w.plan, None, "drop the last one").unwrap();
    assert_eq!(r, Answer::Ask("I could not make that into an exact change: the plan has no step 9. Which step do you mean?".into()));
    assert!(all(&w.db, w.plan).unwrap().is_empty());

    // A card waiting.
    planner(&w, |_| Some(STEP2_CHANGE.into()));
    assert!(matches!(
        say(&ch, w.plan, None, "step 2 must prove saving").unwrap(),
        Answer::Card(_)
    ));
    // The model cannot tell: its plainer question goes back. No word list: even a bare "yes" is what the model reads.
    planner(&w, |_| {
        Some(
            r#"{"meaning": "unclear", "plainer": "Soll Schritt 2 wirklich geändert werden?"}"#
                .into(),
        )
    });
    for said in ["yes", "hmm", "ok whatever"] {
        assert_eq!(
            say(&ch, w.plan, None, said).unwrap(),
            Answer::Ask("Soll Schritt 2 wirklich geändert werden?".into())
        );
    }
    // An answer that cannot be read, and no model at all: asked again with the card.
    planner(&w, |_| Some("I think they mean yes".into()));
    let r = say(&ch, w.plan, None, "yes").unwrap();
    assert!(
        matches!(&r, Answer::Ask(q) if q.starts_with("Should I make this change? Change step 2 (Save the settings)")),
        "{r:?}"
    );
    planner(&w, |_| None);
    let r = say(&ch, w.plan, None, "yes").unwrap();
    assert!(
        matches!(&r, Answer::Ask(q) if q.contains("Say yes to make it, no to leave the plan as it is")),
        "{r:?}"
    );
    let read = events(&w, READ_EVENT);
    assert!(
        read.last().unwrap().reason.contains("could not be read"),
        "{:?}",
        read.last()
    );
    // No count: asked again as often as it stays unclear.
    planner(&w, |_| Some(r#"{"meaning": "unclear"}"#.into()));
    for _ in 0..30 {
        assert!(matches!(
            say(&ch, w.plan, None, "maybe").unwrap(),
            Answer::Ask(_)
        ));
    }
    // Still waiting, nothing changed, one item.
    let c = pending(&w.db, w.plan).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(step(&w, s2.id).goal, "2.txt says done");
    assert_eq!(db::checks(&w.db, w.plan, Some(s2.id)).unwrap().len(), 1);
    assert_eq!(items(&w.db).len(), 1);
    assert!(events(&w, APPLIED_EVENT).is_empty() && events(&w, DECLINED_EVENT).is_empty());
}

#[test]
fn v11_a_decline_leaves_the_plan_as_it_is_and_the_steps_go_on() {
    let w = world();
    let (_, s2, _) = three_steps(&w);
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    let ch = chat(&w);
    planner(&w, |p| {
        Some(match owner_said(p).as_str() {
            "nein, lass den Plan so" => r#"{"meaning": "decline"}"#.into(),
            _ => STEP2_CHANGE.into(),
        })
    });
    say(&ch, w.plan, None, "step 2 must prove saving").unwrap();
    let c = pending(&w.db, w.plan).unwrap().pop().unwrap();
    let r = say(&ch, w.plan, None, "nein, lass den Plan so").unwrap();
    assert_eq!(
        r,
        Answer::Left("Left the plan as it is. Step 2 goes on as before.".into())
    );
    assert_eq!(get(&w.db, c.id).unwrap().status, "declined");
    assert!(items(&w.db).is_empty());
    assert_eq!(step(&w, s2.id).goal, "2.txt says done");
    assert_eq!(db::checks(&w.db, w.plan, Some(s2.id)).unwrap().len(), 1);
    assert_eq!(db::plan_get(&w.db, w.plan).unwrap().brief, brief);
    assert!(holding(&w.db, &step(&w, s2.id)).unwrap().is_none());
    let declined = events(&w, DECLINED_EVENT);
    assert_eq!((declined.len(), declined[0].actor.as_str()), (1, "owner"));
    assert!(
        events(&w, RESUMED_EVENT)[0]
            .reason
            .contains("left as it was; step 2 goes on")
    );
    assert!(events(&w, APPLIED_EVENT).is_empty());
    assert!(confirm(&ch, c.id).unwrap_err().contains("already declined"));
}

#[test]
fn v11_a_newer_change_takes_the_waiting_ones_place() {
    let w = world();
    let (s1, s2, _) = three_steps(&w);
    let ch = chat(&w);
    planner(&w, |p| {
        Some(match owner_said(p).as_str() {
            "rename step 1" => r#"{"meaning": "change", "edits": [{"op": "change_step", "step": "1", "title": "Settings form v2"}]}"#.into(),
            "no wait, leave step 1 and change step 2 instead" => {
                assert!(p.contains("Change step 1 (Settings form): title \"Settings form v2\""), "the waiting card is in the question: {p}");
                STEP2_CHANGE.into()
            }
            other => panic!("unexpected words {other}"),
        })
    });
    assert!(matches!(
        say(&ch, w.plan, None, "rename step 1").unwrap(),
        Answer::Card(_)
    ));
    let first = pending(&w.db, w.plan).unwrap().pop().unwrap();
    assert!(holding(&w.db, &s1).unwrap().is_some());
    let r = say(
        &ch,
        w.plan,
        None,
        "no wait, leave step 1 and change step 2 instead",
    )
    .unwrap();
    assert!(
        matches!(&r, Answer::Card(t) if t.starts_with("Change step 2")),
        "{r:?}"
    );
    assert_eq!(get(&w.db, first.id).unwrap().status, "superseded");
    assert_eq!(events(&w, SUPERSEDED_EVENT).len(), 1);
    let second = pending(&w.db, w.plan).unwrap();
    assert_eq!(second.len(), 1);
    assert_ne!(second[0].id, first.id);
    // Step 1 is free again, step 2 waits; the old card's item went, the new one has its own.
    assert!(holding(&w.db, &s1).unwrap().is_none());
    assert_eq!(
        holding(&w.db, &s2).unwrap().map(|c| c.id),
        Some(second[0].id)
    );
    let it = items(&w.db);
    assert_eq!(it.len(), 1);
    assert_eq!(it[0].key.as_deref(), Some(key(second[0].id).as_str()));
    assert_eq!(
        step(&w, s1.id).title,
        "Settings form",
        "the superseded change was never applied"
    );
}

#[test]
fn v11_applied_changes_add_change_split_and_drop_steps_and_brief_lines() {
    let w = world();
    let s1 = add_step(&w, "1", "Settings form", &[]);
    let s2 = add_step(&w, "2", "Save the settings", &[]);
    let s3 = add_step(&w, "3", "Settings report", &["4"]);
    let s4 = add_step(&w, "4", "Old export", &[]);
    let s4a = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "4a".into(),
            title: "Old export part".into(),
            parent_id: Some(s4.id),
            ..Default::default()
        },
    )
    .unwrap();
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    let edits: Vec<Edit> = serde_json::from_value(json!([
        {"op": "add_step", "title": "Export the settings", "goal": "5.txt says done", "after": "1", "checks": [{"kind": "command", "spec": {"command": "test -f 5.txt"}}]},
        {"op": "change_step", "step": "1", "title": "Settings form v2", "requirements": ["the form has a save button"]},
        {"op": "split_step", "step": "2", "sub_steps": [
            {"title": "Save to the table", "checks": [{"kind": "file", "spec": {"path": "2a.txt", "contains": "done"}}]},
            {"title": "Show the saved values", "checks": [{"kind": "file", "spec": {"path": "2b.txt"}}]}
        ]},
        {"op": "drop_step", "step": "4"},
        {"op": "brief", "part": "design", "remove": "WNMP serves the site", "add": "nginx serves the site", "why": "the owner moved the site", "steps": ["3"]},
        {"op": "brief", "part": "goal", "add": "A settings page with an export"},
        {"op": "brief", "part": "not_doing", "add": "no admin theme"},
        {"op": "brief", "part": "constraints", "remove": "PHP 8.2 only"},
    ]))
    .unwrap();
    assert_eq!(problems(&w.db, w.plan, &edits).unwrap(), None);
    let c = propose_edits(
        &w.db,
        w.plan,
        Some(RUN),
        "owner",
        "the owner's new export",
        edits,
    )
    .unwrap();
    // The runner gives the numbers: the next whole one for a new step, the next letters for sub-steps.
    let card = c.card.clone();
    for line in [
        "Add step 5 Export the settings after step 1: 5.txt says done (done when `test -f 5.txt` passes)",
        "Change step 1 (Settings form): title \"Settings form v2\"; requirements 1. the form has a save button",
        "Split step 2 (Save the settings) into 2 sub-steps; step 2 is done when they are:",
        "- 2a Save to the table (done when 2a.txt contains \"done\")",
        "- 2b Show the saved values (done when 2b.txt exists)",
        "Drop step 4 (Old export) and its sub-steps 4a from the plan",
        "In the brief's Design: \"WNMP serves the site\" becomes \"nginx serves the site\" (why: the owner moved the site)",
        "The brief's goal becomes \"A settings page with an export\"",
        "Add to the brief's Not doing: \"no admin theme\"",
        "Remove from the brief's Constraints: \"PHP 8.2 only\"",
    ] {
        assert!(
            card.lines().any(|l| l == line),
            "{line:?} missing in:\n{card}"
        );
    }
    // What it means: the done step is opened again, a step that needs the dropped one waits, and which steps pause.
    let paused = hold(&w.db, None, &c, Some(RUN)).unwrap();
    assert_eq!(
        paused,
        vec!["2", "4", "4a", "3"],
        "the done step is not paused, the added one touches nothing"
    );
    let shown = shown(&w.db, &c).unwrap();
    for line in [
        "Step 1 is done: it is opened again and checked against the change.",
        "Step 3 needs step 4, which this drops: it waits until its Needs change.",
        "Paused until you decide: step 2, step 4, step 4a, step 3. Every other step goes on.",
    ] {
        assert!(
            shown.lines().any(|l| l == line),
            "{line:?} missing in:\n{shown}"
        );
    }
    assert!(shown.ends_with("\nConfirm?"));
    // Nothing moved yet.
    assert_eq!(db::steps(&w.db, w.plan).unwrap().len(), 5);
    assert_eq!(
        db::plan_get(&w.db, w.plan).unwrap().brief.goal,
        "A settings page for the shop"
    );

    // The confirm's button: the same path as a confirm read in words.
    planner(&w, |_| None);
    let r = confirm(&chat(&w), c.id).unwrap();
    let Answer::Applied(done) = r else {
        panic!("{r:?}")
    };
    for line in [
        "added step 5 Export the settings",
        "step 1 changed: title \"Settings form v2\", 1 requirements",
        "step 1 reopened",
        "added sub-step 2a Save to the table",
        "added sub-step 2b Show the saved values",
        "step 4 dropped",
        "step 4a dropped",
        "brief, design, removed: WNMP serves the site",
        "brief, design: nginx serves the site",
        "brief, goal: A settings page with an export",
        "brief, not doing: no admin theme",
        "brief, constraints, removed: PHP 8.2 only",
    ] {
        assert!(
            done.iter().any(|d| d == line),
            "{line:?} missing in {done:?}"
        );
    }
    let steps = db::steps(&w.db, w.plan).unwrap();
    let numbers: Vec<&str> = steps.iter().map(|s| s.number.as_str()).collect();
    assert_eq!(
        numbers[..2],
        ["1", "5"],
        "the new step comes after step 1: {numbers:?}"
    );
    let s5 = db::step_by_number(&w.db, w.plan, "5").unwrap().unwrap();
    assert_eq!(
        (s5.title.as_str(), s5.goal.as_str(), s5.status),
        ("Export the settings", "5.txt says done", Status::Open)
    );
    assert_eq!(
        db::checks(&w.db, w.plan, Some(s5.id)).unwrap()[0].kind,
        "command"
    );
    let s1 = step(&w, s1.id);
    assert_eq!(
        (s1.title.as_str(), s1.status),
        ("Settings form v2", Status::Open)
    );
    assert_eq!(s1.requirements, vec!["the form has a save button"]);
    for (n, title) in [("2a", "Save to the table"), ("2b", "Show the saved values")] {
        let sub = db::step_by_number(&w.db, w.plan, n).unwrap().unwrap();
        assert_eq!((sub.title.as_str(), sub.parent_id), (title, Some(s2.id)));
        assert_eq!(db::checks(&w.db, w.plan, Some(sub.id)).unwrap().len(), 1);
    }
    assert_eq!(step(&w, s4.id).status, Status::Dropped);
    assert_eq!(step(&w, s4a.id).status, Status::Dropped);
    assert_eq!(step(&w, s3.id).status, Status::Open);
    let b = db::plan_get(&w.db, w.plan).unwrap().brief;
    assert_eq!(b.goal, "A settings page with an export");
    assert_eq!(
        b.design,
        vec![Decision {
            text: "nginx serves the site".into(),
            why: "the owner moved the site".into()
        }]
    );
    assert!(b.constraints.is_empty());
    assert_eq!(b.not_doing, vec!["no own web server", "no admin theme"]);
    // The timeline says what changed; the view is written from the database.
    let applied = events(&w, APPLIED_EVENT);
    assert_eq!(applied.len(), 1);
    assert_eq!(
        applied[0].data["done"].as_array().unwrap().len(),
        done.len()
    );
    let view = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
    for part in [
        "**5. Export the settings**",
        "**2a. Save to the table**",
        "**1. Settings form v2**",
        "nginx serves the site",
    ] {
        assert!(view.contains(part), "{part:?} missing in:\n{view}");
    }
    assert!(!view.contains("WNMP"), "{view}");
}

/// The doctor's split waits for the same card and is confirmed by the owner's words, the same path.
#[test]
fn v11_the_doctors_split_is_confirmed_by_meaning_like_any_change() {
    let w = world();
    let (_, s2, s3) = three_steps(&w);
    db::step_set_status(&w.db, s2.id, Status::SetAside).unwrap();
    let c = propose(
        &w.db,
        &s2,
        Some(RUN),
        "doctor",
        "the step does two things",
        Change::Split {
            sub_steps: vec![
                SubStep {
                    title: "Save".into(),
                    checks: vec![NewCheck {
                        kind: "file".into(),
                        spec: json!({"path": "2a.txt"}),
                    }],
                    ..Default::default()
                },
                SubStep {
                    title: "Show".into(),
                    checks: vec![NewCheck {
                        kind: "file".into(),
                        spec: json!({"path": "2b.txt"}),
                    }],
                    ..Default::default()
                },
            ],
        },
    )
    .unwrap();
    hold(&w.db, None, &c, Some(RUN)).unwrap();
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    let it = items(&w.db);
    assert_eq!(it.len(), 1);
    assert_eq!(
        it[0].title,
        "Plan change for step 2 (the doctor's): confirm?"
    );
    assert!(
        it[0]
            .text
            .starts_with("Split step 2 (Save the settings) into 2 sub-steps"),
        "{}",
        it[0].text
    );
    assert!(holding(&w.db, &s3).unwrap().is_none());

    planner(&w, move |p| {
        assert!(
            p.contains(&format!("(change {})", c.id)) && p.contains("- 2a Save"),
            "{p}"
        );
        Some(r#"{"meaning": "confirm"}"#.into())
    });
    let r = say(&chat(&w), w.plan, Some(c.id), "Sounds right, go ahead").unwrap();
    assert!(
        matches!(&r, Answer::Applied(d) if d.contains(&"added sub-step 2a Save".to_string()) && d.contains(&"step 2 reopened".to_string())),
        "{r:?}"
    );
    assert!(items(&w.db).is_empty());
    assert_eq!(step(&w, s2.id).status, Status::Open);
    assert_eq!(
        db::step_by_number(&w.db, w.plan, "2b")
            .unwrap()
            .unwrap()
            .parent_id,
        Some(s2.id)
    );
}

/// An outside edit of the plan file is not read: the view is written again and the timeline says so once.
#[test]
fn v11_an_outside_edit_is_not_read_and_the_view_is_written_again() {
    let w = world();
    let (s1, _, _) = three_steps(&w);
    let path = w.root.join("PLAN.md");
    super::super::view::write(&w.db, w.plan, &path, Some(RUN)).unwrap();
    let edited = format!(
        "{}\n- [ ] **9. A step added in another editor**\n",
        std::fs::read_to_string(&path)
            .unwrap()
            .replace("Settings form", "Edited form")
    );
    std::fs::write(&path, &edited).unwrap();

    // A change asked in chat and confirmed writes the view: the outside edit is replaced, not read.
    planner(&w, |p| {
        Some(match owner_said(p).as_str() {
            "yes" => r#"{"meaning": "confirm"}"#.into(),
            _ => {
                assert!(
                    !p.contains("another editor") && !p.contains("Edited form"),
                    "the plan agent reads the database, not the file: {p}"
                );
                r#"{"meaning": "change", "edits": [{"op": "change_step", "step": "3", "title": "Settings report v2"}]}"#.into()
            }
        })
    });
    let ch = chat(&w);
    say(&ch, w.plan, None, "rename step 3").unwrap();
    assert!(matches!(
        say(&ch, w.plan, None, "yes").unwrap(),
        Answer::Applied(_)
    ));
    let view = std::fs::read_to_string(&path).unwrap();
    assert!(
        view.contains("**3. Settings report v2**") && view.contains("**1. Settings form**"),
        "{view}"
    );
    assert!(
        !view.contains("another editor") && !view.contains("Edited form"),
        "{view}"
    );
    assert!(db::step_by_number(&w.db, w.plan, "9").unwrap().is_none());
    assert_eq!(step(&w, s1.id).title, "Settings form");
    let notes = events(&w, "outside_edit");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].reason.contains("changed outside Jagnar"),
        "{}",
        notes[0].reason
    );
    // The same edit again is said once only; the view is written again all the same.
    std::fs::write(&path, &edited).unwrap();
    super::super::view::write(&w.db, w.plan, &path, Some(RUN)).unwrap();
    assert_eq!(events(&w, "outside_edit").len(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), view);
}

// ---------------------------------------------------------------------------------------------------------------
// The run loop.
// ---------------------------------------------------------------------------------------------------------------

fn run_with(w: &World, run_id: &str, controls: &Controls) -> RunReport {
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        run_id,
        MODEL,
    );
    cfg.setup = test_setup();
    cfg.handover_limit = 100_000;
    run_plan(&w.db, w.plan, cfg, &w.env, controls, &mut |_| {}).unwrap()
}

/// The text after "Next action: " in a prompt.
fn next_action(prompt: &str) -> Option<String> {
    prompt
        .lines()
        .find_map(|l| l.strip_prefix("Next action: "))
        .map(|s| s.trim().to_string())
}

fn ready(t: &RunTools) {
    t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "the file says done", "proof": "check"}]})).unwrap();
}

/// The scripted world of a run: the plan agent answers `plan(owner's words)`, the runner's own small checks pass
/// (or are not read), and `work` is the step's agent (the step at work, the call, the project folder, its tools).
fn script(
    w: &World,
    plan: impl Fn(&str) -> String + Send + Sync + 'static,
    work: impl Fn(&Step, &AgentCall, &Path, &RunTools) -> AgentReply + Send + Sync + 'static,
) {
    let (db, root, plan_id) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            if call.prompt.starts_with(PLANNER_SYSTEM) {
                return AgentReply {
                    result: Some(plan(&owner_said(call.prompt))),
                    ..Default::default()
                };
            }
            return AgentReply {
                result: Some(r#"{"ok": true}"#.into()),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan_id)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        work(&step, call, &root, &t)
    });
}

/// The owner's words in the run's chat, said from inside a turn (the core's Inbox, the run's controls).
fn owner_says(
    db: &Db,
    call: &AgentCall,
    controls: Option<&Controls>,
    plan: i64,
    words: &str,
) -> Answer {
    let setup = test_setup();
    let ch = Chat {
        db,
        inbox: &EnvInbox(call.env),
        reader: Reader {
            env: call.env,
            setup: &setup,
            model: MODEL,
            judge: None,
        },
        controls,
        run_id: Some(RUN),
        view: None,
    };
    say(&ch, plan, None, words).unwrap()
}

/// V-11 in the run: a change waiting for the owner's confirm pauses only the step it touches; every other step is
/// done. The confirm resumes it, and the next run works it with the change. An outside edit of the file between the
/// runs is not read.
#[test]
fn v11_in_the_run_only_the_touched_step_waits() {
    let w = world();
    let (s1, s2, s3) = three_steps(&w);
    script(
        &w,
        |said| match said {
            "ok, mach" => r#"{"meaning": "confirm"}"#.into(),
            _ => STEP2_CHANGE.into(),
        },
        |step, _, root, t| {
            std::fs::write(root.join(format!("{}.txt", step.number)), "done saved\n").unwrap();
            ready(t);
            AgentReply::default()
        },
    );
    // Asked in the Inbox before the run (the core's Inbox, as the windows see it).
    let setup = test_setup();
    let inbox = EnvInbox(&w.env);
    let ch = Chat {
        db: &w.db,
        inbox: &inbox,
        reader: Reader {
            env: &w.env,
            setup: &setup,
            model: MODEL,
            judge: None,
        },
        controls: None,
        run_id: None,
        view: None,
    };
    assert!(matches!(
        say(&ch, w.plan, None, "step 2 must prove saving").unwrap(),
        Answer::Card(_)
    ));
    let c = pending(&w.db, w.plan).unwrap().pop().unwrap();
    assert_eq!(env_items(&w).len(), 1);

    let report = run_with(&w, RUN, &Controls::default());
    assert_eq!(
        report.done,
        vec!["1", "3"],
        "every other step goes on: {report:?}"
    );
    assert_eq!(report.status, "waiting");
    assert_eq!(
        report.waiting,
        vec![(
            "2".to_string(),
            format!("waits for plan change {} (your confirm)", c.id)
        )]
    );
    assert!(
        db::attempts(&w.db, s2.id).unwrap().is_empty(),
        "the paused step was not worked"
    );
    assert_eq!(
        (
            step(&w, s1.id).status,
            step(&w, s3.id).status,
            step(&w, s2.id).status
        ),
        (Status::Done, Status::Done, Status::Open)
    );
    let held: Vec<_> = events(&w, HELD_EVENT)
        .into_iter()
        .filter(|e| e.step_id == Some(s2.id))
        .collect();
    assert_eq!(held.len(), 1, "said once in the run");
    assert_eq!(held[0].data["handover"], json!(false));
    assert_eq!(
        env_items(&w).len(),
        1,
        "the item stays while the change waits"
    );

    // An outside edit between the runs is not read.
    let path = w.root.join("PLAN.md");
    let mut file = std::fs::read_to_string(&path).unwrap();
    file.push_str("\n- [ ] **9. A step added in another editor**\n");
    std::fs::write(&path, &file).unwrap();

    // The confirm, in the Inbox's chat: applied, the item gone at once.
    assert!(matches!(
        say(&ch, w.plan, None, "ok, mach").unwrap(),
        Answer::Applied(_)
    ));
    assert!(env_items(&w).is_empty());
    let report = run_with(&w, "run-change-2", &Controls::default());
    assert_eq!(report.done, vec!["2"]);
    assert_eq!(report.status, "finished");
    assert_eq!(
        db::checks(&w.db, w.plan, Some(s2.id)).unwrap().len(),
        2,
        "worked with the changed contract"
    );
    assert!(db::step_by_number(&w.db, w.plan, "9").unwrap().is_none());
    let view = std::fs::read_to_string(&path).unwrap();
    assert!(!view.contains("another editor"), "{view}");
    assert_eq!(events(&w, "outside_edit").len(), 1);
}

/// A change asked while the step it touches is at work: the step is told to stop at a safe point, writes its handover
/// and waits; the other step goes on. After the confirm, a new session goes on from the handover with the changed
/// contract and what came of the change.
#[test]
fn v11_a_working_step_stops_at_a_safe_point_and_goes_on_from_its_handover() {
    let w = world();
    let s1 = add_step(&w, "1", "Settings form", &[]);
    let s2 = add_step(&w, "2", "Save the settings", &[]);
    let controls = Arc::new(Controls::default());
    let ctl = controls.clone();
    let (db, plan) = (w.db.clone(), w.plan);
    script(
        &w,
        |said| {
            match said {
            "passt, bestätigt" => r#"{"meaning": "confirm"}"#.into(),
            _ => r#"{"meaning": "change", "why": "the form shows its version", "edits": [{"op": "change_step", "step": "1", "goal": "1.txt says done and names the version", "requirements": ["1.txt says done", "1.txt names the version"]}]}"#.into(),
        }
        },
        move |step, call, root, t| {
            if step.number == "2" {
                std::fs::write(root.join("2.txt"), "done\n").unwrap();
                ready(t);
                return AgentReply::default();
            }
            if call.prompt.contains(HOLD_MARK) {
                // Told to stop: the safe point, then the handover.
                assert!(
                    call.prompt.contains("Do not call step_ready")
                        && call.prompt.contains("handover_write"),
                    "{}",
                    call.prompt
                );
                t.run_tool(
                    "handover_write",
                    &json!({
                        "goal_check": "1.txt says done",
                        "done_so_far": "1.txt started (says half)",
                        "in_progress": "1.txt",
                        "next_action": "write done and the version into 1.txt",
                    }),
                )
                .unwrap();
                return AgentReply {
                    result: Some("Handed over".into()),
                    ..Default::default()
                };
            }
            if let Some(next) = next_action(call.prompt) {
                // The new session after the confirm: from the handover, with the change.
                assert_eq!(next, "write done and the version into 1.txt");
                assert!(
                    call.prompt
                        .contains("which the owner confirmed: step 1 changed"),
                    "{}",
                    call.prompt
                );
                assert!(
                    call.prompt.contains("1.txt names the version"),
                    "the changed contract: {}",
                    call.prompt
                );
                std::fs::write(root.join("1.txt"), "done, version 2\n").unwrap();
                ready(t);
                return AgentReply::default();
            }
            // The first turn: half-way, the owner asks a change to this step in the run's chat.
            std::fs::write(root.join("1.txt"), "half\n").unwrap();
            let r = owner_says(
                &db,
                call,
                Some(&ctl),
                plan,
                "step 1 should name the version too",
            );
            assert!(
                matches!(&r, Answer::Card(t) if t.contains("step 1 (at work now: it stops at a safe point and writes its handover)")),
                "{r:?}"
            );
            AgentReply::default()
        },
    );
    let report = run_with(&w, RUN, &controls);
    let c = all(&w.db, w.plan).unwrap().pop().unwrap();
    assert_eq!(c.status, "proposed");
    assert_eq!(
        report.done,
        vec!["2"],
        "the untouched step goes on: {report:?}"
    );
    assert_eq!(
        report.waiting,
        vec![(
            "1".to_string(),
            format!("waits for plan change {} (your confirm)", c.id)
        )]
    );
    assert_eq!(step(&w, s1.id).status, Status::Open);
    assert_eq!(step(&w, s2.id).status, Status::Done);
    // Told into the running turn, stopped at the end of its turn, handover kept, its session closed.
    assert!(
        w.env.sent().iter().any(|(_, t)| t.starts_with(HOLD_MARK)),
        "{:?}",
        w.env.sent()
    );
    let asked = events(&w, HOLD_ASKED_EVENT);
    assert_eq!(
        (asked.len(), asked[0].data["told"].clone()),
        (1, json!(true))
    );
    let held: Vec<_> = events(&w, HELD_EVENT)
        .into_iter()
        .filter(|e| e.step_id == Some(s1.id))
        .collect();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].data["handover"], json!(true));
    let (_, body) = db::handover_latest(&w.db, s1.id).unwrap().unwrap();
    assert_eq!(body["next_action"], "write done and the version into 1.txt");
    let first = db::attempts(&w.db, s1.id).unwrap();
    assert!(first.iter().all(|a| a.outcome != "done"), "{first:?}");
    assert_eq!(first.last().unwrap().outcome, "handed_over");
    assert!(
        w.env.stopped().contains(&first[0].session_id),
        "the held step's session is closed"
    );
    assert_eq!(
        std::fs::read_to_string(w.root.join("1.txt")).unwrap(),
        "half\n",
        "nothing is undone at the safe point"
    );
    assert_eq!(env_items(&w).len(), 1);

    // The owner confirms; the next run goes on from the handover with what came of the change.
    let setup = test_setup();
    let inbox = EnvInbox(&w.env);
    let ch = Chat {
        db: &w.db,
        inbox: &inbox,
        reader: Reader {
            env: &w.env,
            setup: &setup,
            model: MODEL,
            judge: None,
        },
        controls: None,
        run_id: None,
        view: None,
    };
    assert!(matches!(
        say(&ch, w.plan, Some(c.id), "passt, bestätigt").unwrap(),
        Answer::Applied(_)
    ));
    assert!(env_items(&w).is_empty());
    let report = run_with(&w, "run-change-2", &Controls::default());
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(report.status, "finished");
    let taken = events(&w, "handover_taken");
    assert!(
        taken.last().unwrap().reason.contains(&format!(
            "it stopped at a safe point for plan change {}, which the owner confirmed",
            c.id
        )),
        "{taken:?}"
    );
    let sessions: std::collections::HashSet<String> = db::attempts(&w.db, s1.id)
        .unwrap()
        .into_iter()
        .map(|a| a.session_id)
        .collect();
    assert_eq!(sessions.len(), 2, "a new session goes on");
}

/// A change asked and then left as it was while the step it touched worked: the step goes on in the same session
/// from where it stopped.
#[test]
fn v11_a_change_left_as_it_was_lets_the_working_step_go_on_in_its_session() {
    let w = world();
    let s1 = add_step(&w, "1", "Settings form", &[]);
    let (db, plan) = (w.db.clone(), w.plan);
    script(
        &w,
        |said| {
            match said {
            "no, leave it" => r#"{"meaning": "decline"}"#.into(),
            _ => r#"{"meaning": "change", "edits": [{"op": "change_step", "step": "1", "title": "Settings form v2"}]}"#.into(),
        }
        },
        move |_, call, root, t| {
            if call.prompt.contains("was left as it was") {
                assert!(
                    call.prompt
                        .contains("Go on with step 1 from where you stopped, in this session"),
                    "{}",
                    call.prompt
                );
                std::fs::write(root.join("1.txt"), "done\n").unwrap();
                ready(t);
                return AgentReply::default();
            }
            std::fs::write(root.join("1.txt"), "half\n").unwrap();
            assert!(matches!(
                owner_says(&db, call, None, plan, "rename step 1"),
                Answer::Card(_)
            ));
            assert!(matches!(
                owner_says(&db, call, None, plan, "no, leave it"),
                Answer::Left(_)
            ));
            AgentReply::default()
        },
    );
    let report = run_with(&w, RUN, &Controls::default());
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(report.status, "finished");
    assert_eq!(step(&w, s1.id).title, "Settings form");
    let attempts = db::attempts(&w.db, s1.id).unwrap();
    let outcomes: Vec<&str> = attempts.iter().map(|a| a.outcome.as_str()).collect();
    assert_eq!(outcomes, vec!["held", "done"]);
    assert_eq!(
        attempts[0].session_id, attempts[1].session_id,
        "the same session goes on"
    );
    assert!(
        events(&w, RESUMED_EVENT)
            .iter()
            .any(|e| e.step_id == Some(s1.id) && e.reason.contains("goes on in the same session"))
    );
    assert!(events(&w, HELD_EVENT).is_empty());
}

/// A retro's lesson (a brief line about a step) waits for the owner's confirm but holds no step; it closes by itself,
/// with its Inbox item, once no step of the plan is left to run. A lesson about the whole plan stays; a change from
/// anyone else still holds its steps. (Windows live proof, step 32: a retro line about step 12's check paused the
/// already-fixed step once more.)
#[test]
fn a_retro_lesson_holds_no_step_and_closes_once_its_steps_are_done() {
    let w = world();
    let s1 = add_step(&w, "1", "Settings form", &[]);
    let s2 = add_step(&w, "2", "Save the settings", &["1"]);
    let lesson = |steps: Vec<String>, add: &str| {
        propose_edits(
            &w.db,
            w.plan,
            Some(RUN),
            crate::plan::v2::retro::PROPOSED_BY,
            "the run's retro: it would have saved work",
            vec![Edit::Brief {
                part: "constraints".into(),
                add: add.into(),
                remove: String::new(),
                why: "it would have saved work".into(),
                steps,
            }],
        )
        .unwrap()
    };
    let about_1 = lesson(vec!["1".into()], "the form posts to settings.php");
    let whole = lesson(vec![], "every page loads config.php first");
    assert!(is_lesson(&about_1) && is_lesson(&whole));
    assert!(
        holding(&w.db, &s1).unwrap().is_none(),
        "a lesson holds no step"
    );
    assert!(
        impacts(&w.db, &about_1)
            .unwrap()
            .iter()
            .any(|l| l.contains("no step waits for it"))
    );
    // Anyone else's change still holds what it touches.
    let owners = propose_edits(
        &w.db,
        w.plan,
        Some(RUN),
        "owner",
        "the owner asked",
        vec![Edit::Brief {
            part: "constraints".into(),
            add: "saving is logged".into(),
            remove: String::new(),
            why: "the owner asked".into(),
            steps: vec!["2".into()],
        }],
    )
    .unwrap();
    assert_eq!(holding(&w.db, &s2).unwrap().map(|c| c.id), Some(owners.id));

    let inbox = EnvInbox(&w.env);
    assert!(sync(&w.db, &inbox, w.plan, Some(RUN)).unwrap().is_empty());
    assert_eq!(env_items(&w).len(), 3, "each waits in the Inbox");
    // Nothing is stale while step 1 is open.
    assert!(
        close_stale_lessons(&w.db, w.plan, Some(RUN))
            .unwrap()
            .is_empty()
    );

    // Step 1 done, step 2 still to run: the brief line still bears on it.
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    assert!(
        close_stale_lessons(&w.db, w.plan, Some(RUN))
            .unwrap()
            .is_empty()
    );
    assert_eq!(get(&w.db, about_1.id).unwrap().status, "proposed");

    db::step_set_status(&w.db, s2.id, Status::Done).unwrap();
    assert!(sync(&w.db, &inbox, w.plan, Some(RUN)).unwrap().is_empty());
    assert_eq!(get(&w.db, about_1.id).unwrap().status, "superseded");
    assert_eq!(
        get(&w.db, whole.id).unwrap().status,
        "proposed",
        "a lesson about the whole plan stays"
    );
    assert_eq!(get(&w.db, owners.id).unwrap().status, "proposed");
    let gone = events(&w, SUPERSEDED_EVENT);
    assert_eq!(gone.len(), 1);
    assert!(
        gone[0].reason.contains("no longer needed"),
        "{}",
        gone[0].reason
    );
    let left: Vec<_> = env_items(&w).into_iter().filter_map(|i| i.key).collect();
    assert_eq!(left.len(), 2);
    assert!(!left.contains(&key(about_1.id)), "its Inbox item went");
}

/// What the plan's judge answers when it reads the owner's run-chat words: they ask a plan change (a step added) or
/// answer the plan change card that waits, so they go to the plan agent.
const CHAT_IS_PLAN_CHANGE: &str = r#"{"verdict": "decided", "answer": "the owner asks a plan change", "overturns": [], "pass_on": "", "plan_change": true}"#;

/// The step's agent in the run tests below: the owner says `said(step number)` in the run chat while the step works
/// (none: nothing), then the step writes its file and is ready.
fn work_saying(
    w: &World,
    controls: &Arc<Controls>,
    planner: impl Fn(&str) -> String + Send + Sync + 'static,
    said: impl Fn(&str) -> Option<&'static str> + Send + Sync + 'static,
) {
    let ctl = controls.clone();
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            let result = if call.prompt.starts_with(PLANNER_SYSTEM) {
                planner(&owner_said(call.prompt))
            } else if call.prompt.contains("QUESTION (owner_chat)") {
                CHAT_IS_PLAN_CHANGE.to_string()
            } else {
                r#"{"ok": true}"#.to_string()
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
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        if let Some(words) = said(&step.number) {
            ctl.owner_message(words);
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(&t);
        AgentReply {
            ticks: 2,
            result: Some("Done.".into()),
            ..Default::default()
        }
    });
}

const ASK_STEP: &str = "Please add one more step to the plan: 3. A /health route that answers 200 with {\"ok\": true}, with a test.";
const ADD_HEALTH: &str = r#"{"meaning": "change", "why": "the owner wants a health route", "edits": [{"op": "add_step", "title": "Health route", "goal": "GET /health answers 200 with {\"ok\": true}", "requirements": ["a test for /health"], "checks": [{"kind": "file", "spec": {"path": "3.txt", "contains": "done"}}]}]}"#;

/// Live on the Mac (plan "Short links"): while a step ran, the owner asked in the run chat for one more step. It never
/// ran as a step: the words were only passed on as a fact, the plan's rows never got it and the report did not count
/// it. Now the owner's words reach the plan agent: a card for the added step waits, the owner's yes in the run chat
/// applies it, and the added step runs in this run as a real step (its own check), counted in the report and ticked
/// in the view.
#[test]
fn a_step_asked_in_the_run_chat_is_a_card_and_once_confirmed_runs_as_a_step_of_this_run() {
    let w = world();
    add_step(&w, "1", "Short links", &[]);
    add_step(&w, "2", "Redirects", &[]);
    let controls = Arc::new(Controls::default());
    work_saying(
        &w,
        &controls,
        |said| match said {
            ASK_STEP => ADD_HEALTH.into(),
            "yes, add it" => r#"{"meaning": "confirm"}"#.into(),
            other => panic!("the plan agent read unexpected words: {other}"),
        },
        |n| match n {
            "1" => Some(ASK_STEP),
            "2" => Some("yes, add it"),
            _ => None,
        },
    );
    let report = run_with(&w, RUN, &controls);

    // The owner's words were read as a plan change: a card, then the yes applied it.
    assert_eq!(
        events(&w, PROPOSED_EVENT).len(),
        1,
        "one card for the asked step"
    );
    assert_eq!(
        events(&w, APPLIED_EVENT).len(),
        1,
        "applied on the owner's yes"
    );
    assert!(
        env_items(&w).is_empty(),
        "the card's item went with the yes"
    );
    // The added step is a real step of the plan, with its own check, worked and done in this run.
    let s3 = db::step_by_number(&w.db, w.plan, "3")
        .unwrap()
        .expect("step 3 is in the plan's rows");
    assert_eq!(s3.title, "Health route");
    assert_eq!(db::checks(&w.db, w.plan, Some(s3.id)).unwrap().len(), 1);
    assert_eq!(s3.status, Status::Done);
    assert!(!db::attempts(&w.db, s3.id).unwrap().is_empty());
    assert_eq!(report.done, vec!["1", "2", "3"], "{report:?}");
    assert_eq!(report.status, "finished");
    assert!(report.waiting.is_empty(), "{report:?}");
    let view = std::fs::read_to_string(w.root.join("PLAN.md")).unwrap();
    assert!(view.contains("- [x] **3. Health route**"), "{view}");
    // The step at work was not told to write the asked step into the plan file (it is only a view).
    let told: Vec<String> = w
        .env
        .sent()
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| t.contains(ASK_STEP))
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("do not write it into the plan file")
            && !told[0].contains("add it to the plan file"),
        "{}",
        told[0]
    );
}

/// The owner asked for a step in the run chat and the run went through its other steps before he answered the card:
/// the run does not end as finished. It waits for the card, which the report names, and the plan's last verdict waits
/// for the run that works the added step.
#[test]
fn a_step_asked_in_the_run_chat_and_not_yet_confirmed_keeps_the_run_waiting() {
    let w = world();
    add_step(&w, "1", "Short links", &[]);
    add_step(&w, "2", "Redirects", &[]);
    let controls = Arc::new(Controls::default());
    work_saying(
        &w,
        &controls,
        |said| {
            assert_eq!(said, ASK_STEP);
            ADD_HEALTH.into()
        },
        |n| (n == "2").then_some(ASK_STEP),
    );
    let report = run_with(&w, RUN, &controls);
    let c = pending(&w.db, w.plan)
        .unwrap()
        .pop()
        .expect("the card waits");
    assert_eq!(report.done, vec!["1", "2"]);
    assert_eq!(report.status, "waiting", "{report:?}");
    assert_eq!(report.waiting.len(), 1, "{report:?}");
    assert!(
        report.waiting[0]
            .1
            .contains(&format!("plan change {}", c.id))
            && report.waiting[0].1.contains("Health route"),
        "{report:?}"
    );
    assert_eq!(env_items(&w).len(), 1, "the card waits in the Inbox");
    assert!(
        events(&w, crate::plan::v2::run::PLAN_VERDICT_EVENT).is_empty(),
        "no last verdict while a step the owner asked for waits"
    );
}

/// A brief line holds for every step still to run, whatever step the retro saw it in: a run stopped after step 1 with
/// step 2 waiting keeps its lessons about step 1 waiting for the owner; they close only once no step is left to run.
/// (Zorin 2026-12-10, plan "Word frequency": changes 6 and 7, about step 1, were closed as "no longer needed" at the
/// stop, before step 2 ran.)
#[test]
fn a_retro_lesson_stays_while_a_step_still_waits_to_run() {
    let w = world();
    let s1 = add_step(&w, "1", "Count the words", &[]);
    let s2 = add_step(&w, "2", "Show the top ten", &["1"]);
    let lesson = propose_edits(
        &w.db,
        w.plan,
        Some(RUN),
        crate::plan::v2::retro::PROPOSED_BY,
        "the run's retro: it would have saved work",
        vec![Edit::Brief {
            part: "constraints".into(),
            add: "Existing tests outside this step's goal are not edited".into(),
            remove: String::new(),
            why: "it would have saved work".into(),
            steps: vec!["1".into()],
        }],
    )
    .unwrap();

    // The run was stopped: step 1 is done, step 2 waits.
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    assert!(
        close_stale_lessons(&w.db, w.plan, Some(RUN))
            .unwrap()
            .is_empty(),
        "step 2 still waits to run"
    );
    assert_eq!(get(&w.db, lesson.id).unwrap().status, "proposed");
    assert!(events(&w, SUPERSEDED_EVENT).is_empty());

    // Once step 2 is done too, nothing is left for it to bear on.
    db::step_set_status(&w.db, s2.id, Status::Done).unwrap();
    assert_eq!(
        close_stale_lessons(&w.db, w.plan, Some(RUN)).unwrap(),
        vec![lesson.id]
    );
    assert_eq!(get(&w.db, lesson.id).unwrap().status, "superseded");
}

// ---------------------------------------------------------------------------------------------------------------
// F54: words typed in a run's session after the run ended.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_session_of_the_plans_run_is_found_by_its_attempt_handover_or_judge_and_only_for_its_project() {
    let w = world();
    let (s1, s2, _s3) = three_steps(&w);
    let project = db::plan_get(&w.db, w.plan).unwrap().project_id;
    db::attempt_start(&w.db, s1.id, RUN, "sonnet", "sess-step-1", "", 0).unwrap();
    db::handover_add(&w.db, s2.id, "sess-handover-2", &json!({})).unwrap();
    w.db.conn()
        .execute(
            "INSERT INTO v2_judge (plan_id, session_id) VALUES (?1, 'sess-judge')",
            [w.plan],
        )
        .unwrap();

    for session in ["sess-step-1", "sess-handover-2", "sess-judge"] {
        let found = db::plan_of_session(&w.db, &project, session).unwrap();
        assert_eq!(found.map(|p| p.id), Some(w.plan), "{session}");
    }
    assert!(
        db::plan_of_session(&w.db, &project, "sess-other")
            .unwrap()
            .is_none()
    );
    assert!(db::plan_of_session(&w.db, &project, "").unwrap().is_none());
    assert!(
        db::plan_of_session(&w.db, "another-project", "sess-step-1")
            .unwrap()
            .is_none(),
        "a session of another project is not this plan's"
    );
    // A plan that is gone leaves its sessions plain.
    w.db.conn()
        .execute("DELETE FROM v2_plans WHERE id = ?1", [w.plan])
        .unwrap();
    assert!(
        db::plan_of_session(&w.db, &project, "sess-step-1")
            .unwrap()
            .is_none()
    );
}

#[test]
fn after_the_run_a_step_added_in_a_session_is_a_card_and_a_yes_there_applies_it() {
    let w = world();
    let (_s1, _s2, _s3) = three_steps(&w);
    planner(&w, |p| {
        Some(match owner_said(p).as_str() {
            "add a step 4" => {
                assert!(p.contains("No plan change card is waiting"), "{p}");
                STEP2_CHANGE.into()
            }
            "Yes" => {
                assert!(
                    p.contains("The plan change card waiting for the owner's confirm"),
                    "the yes reads the waiting card: {p}"
                );
                "{\"meaning\": \"confirm\"}".into()
            }
            other => panic!("unexpected words {other}"),
        })
    });
    // No run is going (no controls) and the words belong to no run (no run id): the chat of a finished run's session.
    let ch = Chat {
        controls: None,
        run_id: None,
        ..chat(&w)
    };
    let r = say(&ch, w.plan, None, "add a step 4").unwrap();
    assert!(matches!(r, Answer::Card(_)), "{r:?}");
    let c = pending(&w.db, w.plan)
        .unwrap()
        .pop()
        .expect("its card waits");
    assert_eq!(items(&w.db).len(), 1, "the card reaches the Inbox");

    let r = say(&ch, w.plan, None, "Yes").unwrap();
    assert!(matches!(r, Answer::Applied(_)), "{r:?}");
    assert_eq!(get(&w.db, c.id).unwrap().status, "applied");
    assert!(pending(&w.db, w.plan).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// F54: words typed in the chat of a step the run stopped at.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn in_a_stopped_steps_chat_only_a_plan_change_goes_to_the_plans_chat() {
    let w = world();
    let (_s1, _s2, _s3) = three_steps(&w);
    let ch = Chat {
        controls: None,
        run_id: None,
        ..chat(&w)
    };
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = asked.clone();
    planner(&w, move |p| {
        assert!(
            p.contains("typed in the chat of a step that the run stopped at"),
            "the plan agent is told where the words were typed: {p}"
        );
        log.lock().unwrap().push(owner_said(p));
        Some(match owner_said(p).as_str() {
            "why did it stop?" | "fix the login and try again" => "{\"meaning\": \"step\"}".into(),
            "add a step 4" => STEP2_CHANGE.into(),
            "Yes" => "{\"meaning\": \"confirm\"}".into(),
            "maybe" => "{\"meaning\": \"unclear\", \"plainer\": \"What?\"}".into(),
            other => panic!("unexpected words {other}"),
        })
    });
    // The step's own words (read by meaning, no word list) stay in its session: nothing is answered, nothing recorded.
    for said in ["why did it stop?", "fix the login and try again", "maybe"] {
        assert_eq!(
            say_for_stopped_step(&ch, w.plan, said).unwrap(),
            None,
            "{said}"
        );
    }
    assert!(pending(&w.db, w.plan).unwrap().is_empty());
    assert!(items(&w.db).is_empty());
    assert!(
        db::timeline(&w.db, w.plan, 0)
            .unwrap()
            .iter()
            .all(|e| e.event != OWNER_EVENT),
        "words passed on to the step are not the plan chat's"
    );
    // A plan change becomes its card, and a yes then answers it, as in a live run.
    let r = say_for_stopped_step(&ch, w.plan, "add a step 4").unwrap();
    assert!(matches!(r, Some(Answer::Card(_))), "{r:?}");
    assert_eq!(pending(&w.db, w.plan).unwrap().len(), 1);
    let r = say_for_stopped_step(&ch, w.plan, "Yes").unwrap();
    assert!(matches!(r, Some(Answer::Applied(_))), "{r:?}");
    assert!(pending(&w.db, w.plan).unwrap().is_empty());
}

#[test]
fn in_a_stopped_steps_chat_a_yes_with_no_card_waiting_and_an_unreadable_answer_stay_the_steps() {
    let w = world();
    let (_s1, _s2, _s3) = three_steps(&w);
    let ch = Chat {
        controls: None,
        run_id: None,
        ..chat(&w)
    };
    // A "confirm" reading with no card waiting is no plan answer: the words stay with the step.
    planner(&w, |_| Some("{\"meaning\": \"confirm\"}".into()));
    assert_eq!(say_for_stopped_step(&ch, w.plan, "yes").unwrap(), None);
    // The plan agent's answer cannot be read, or no model answers: the step's chat keeps its own way.
    planner(&w, |_| Some("no idea".into()));
    assert_eq!(
        say_for_stopped_step(&ch, w.plan, "add a step 4").unwrap(),
        None
    );
    planner(&w, |_| None);
    assert_eq!(
        say_for_stopped_step(&ch, w.plan, "add a step 4").unwrap(),
        None
    );
    assert!(pending(&w.db, w.plan).unwrap().is_empty());
}

/// quranapp 2026-12-28: "change all plan" failed on `invalid type: string "247", expected i64`; a model writes
/// numbers as text and step numbers as plain numbers now and then, and both are read.
#[test]
fn numbers_written_as_text_and_steps_as_numbers_are_read() {
    let edits: Vec<Edit> = serde_json::from_value(json!([
        {"op": "change_step", "step": 3, "remove_checks": ["247", 12]},
        {"op": "forget", "id": "9"},
        {"op": "drop_step", "step": 4},
    ]))
    .unwrap();
    assert!(
        matches!(&edits[0], Edit::ChangeStep { step, remove_checks, .. } if step == "3" && remove_checks == &vec![247, 12])
    );
    assert!(matches!(&edits[1], Edit::Forget { id: 9, .. }));
    assert!(matches!(&edits[2], Edit::DropStep { step } if step == "4"));
    let c: Change = serde_json::from_value(
        json!({"kind": "check", "check_id": "5", "why": "x", "replace": null}),
    )
    .unwrap();
    assert!(matches!(c, Change::Check { check_id: 5, .. }));
}

// ---------------------------------------------------------------------------------------------------------------
// A rule said once (PLAN-JUDGE-CHAT step 1).
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_rule_is_read_with_its_line() {
    let r = parse_reading(r#"{"meaning": "Rule", "rule": " aloelo.dev is localhost "}"#).unwrap();
    assert_eq!(
        (r.meaning.as_str(), r.rule.as_str()),
        ("rule", "aloelo.dev is localhost")
    );
}

#[test]
fn a_rule_said_once_is_saved_for_the_whole_plan_and_told_to_the_running_step() {
    let w = world();
    let (s1, s2, _) = three_steps(&w);
    db::step_set_status(&w.db, s1.id, Status::Working).unwrap();
    planner(&w, |p| {
        Some(match owner_said(p).as_str() {
            "aloelo.dev c'est localhost, toujours" => {
                r#"{"meaning": "rule", "rule": "aloelo.dev is localhost"}"#.into()
            }
            "ALOELO.DEV is localhost" => {
                r#"{"meaning": "rule", "rule": "aloelo.dev is localhost "}"#.into()
            }
            _ => STEP2_CHANGE.into(),
        })
    });
    let controls = Controls::default();
    let ch = Chat {
        controls: Some(&controls),
        ..chat(&w)
    };

    // Saved at once, no card: the reply names it.
    let a = say(&ch, w.plan, None, "aloelo.dev c'est localhost, toujours").unwrap();
    assert_eq!(
        a,
        Answer::Saved("Saved for this plan: aloelo.dev is localhost".into())
    );
    assert_eq!(a.words(), "Saved for this plan: aloelo.dev is localhost");
    let owner: Vec<_> = db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .filter(|f| f.kind == crate::plan::v2::runjudge::OWNER_FACT)
        .collect();
    assert_eq!(owner.len(), 1);
    assert_eq!(owner[0].text, "aloelo.dev is localhost");
    assert!(pending(&w.db, w.plan).unwrap().is_empty());
    assert!(items(&w.db).is_empty());
    assert_eq!(events(&w, RULE_EVENT).len(), 1);

    // The step at work is told at once; the next step's packet holds it as settled.
    let told = controls.take_told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("aloelo.dev is localhost"), "{}", told[0]);
    let p = super::super::handover::packet(&w.db, s2.id).unwrap();
    assert!(
        p.contains("the owner's own words for the whole plan")
            && p.contains("aloelo.dev is localhost"),
        "{p}"
    );

    // Said again: one fact still, said as saved all the same.
    let a = say(&ch, w.plan, None, "ALOELO.DEV is localhost").unwrap();
    assert_eq!(
        a,
        Answer::Saved("Saved for this plan: aloelo.dev is localhost".into())
    );
    let n = db::facts(&w.db, w.plan)
        .unwrap()
        .iter()
        .filter(|f| f.kind == crate::plan::v2::runjudge::OWNER_FACT)
        .count();
    assert_eq!(n, 1);

    // A change word still makes a change card.
    let a = say(&ch, w.plan, None, "step 2 must prove saving").unwrap();
    assert!(matches!(a, Answer::Card(_)), "{a:?}");
}

#[test]
fn a_rule_with_no_run_going_is_saved_and_nobody_is_told() {
    let w = world();
    three_steps(&w);
    planner(&w, |_| {
        Some(r#"{"meaning": "rule", "rule": "never touch the live database"}"#.into())
    });
    let a = say(&chat(&w), w.plan, None, "never touch the live database").unwrap();
    assert_eq!(
        a,
        Answer::Saved("Saved for this plan: never touch the live database".into())
    );
    let e = events(&w, RULE_EVENT);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].data["told"], false);
    // A rule with no line is asked again, never saved empty.
    planner(&w, |_| {
        Some(
            r#"{"meaning": "rule", "rule": "", "plainer": "What should every step follow?"}"#
                .into(),
        )
    });
    let a = say(&chat(&w), w.plan, None, "remember that").unwrap();
    assert_eq!(a, Answer::Ask("What should every step follow?".into()));
}

// ---------------------------------------------------------------------------------------------------------------
// One yes covers every check with the same fault (PLAN-JUDGE-CHAT step 3).
// ---------------------------------------------------------------------------------------------------------------

const LIVE_DB: &str = "check runs on the live database";
const BACKSLASHES: &str = "PHP backslashes unquoted";

/// The doctor's card: the step's own check is replaced, for a fault said in short.
fn check_card(w: &World, s: &Step, fault: &str) -> PlanChange {
    let check_id = db::checks(&w.db, w.plan, Some(s.id)).unwrap()[0].id;
    db::step_set_status(&w.db, s.id, Status::SetAside).unwrap();
    let c = propose(
        &w.db,
        s,
        Some(RUN),
        "doctor",
        "the check itself is wrong",
        Change::Check {
            check_id,
            why: format!("the check is wrong ({fault})"),
            replace: Some(NewCheck {
                kind: "command".into(),
                spec: json!({"command": format!("echo fixed {}", s.number)}),
            }),
            fault: fault.into(),
        },
    )
    .unwrap();
    hold(&w.db, None, &c, Some(RUN)).unwrap();
    c
}

fn yes_for_all_facts(w: &World) -> Vec<db::Fact> {
    db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .filter(|f| {
            f.kind == crate::plan::v2::runjudge::OWNER_FACT && f.text.starts_with(SAME_FAULT_LEAD)
        })
        .collect()
}

#[test]
fn a_check_card_carries_its_fault_and_an_old_card_reads_without_one() {
    let w = world();
    let (s1, _, _) = three_steps(&w);
    let c = check_card(&w, &s1, LIVE_DB);
    assert!(c.card.contains(&format!("Fault: {LIVE_DB}")), "{}", c.card);
    assert_eq!(
        fault_of(&get(&w.db, c.id).unwrap()),
        Some(LIVE_DB.to_string())
    );
    let old: Change = serde_json::from_value(
        json!({"kind": "check", "check_id": 5, "why": "x", "replace": null}),
    )
    .unwrap();
    assert!(matches!(old, Change::Check { ref fault, .. } if fault.is_empty()));
}

#[test]
fn a_yes_for_all_confirms_every_open_card_with_the_same_fault_and_is_saved_for_the_plan() {
    let w = world();
    let (s1, s2, s3) = three_steps(&w);
    let c1 = check_card(&w, &s1, LIVE_DB);
    let c2 = check_card(&w, &s2, "the db check runs against the live database");
    let c3 = check_card(&w, &s3, BACKSLASHES);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert_eq!(items(&w.db).len(), 3);
    let (id2, id3) = (c2.id, c3.id);
    planner(&w, move |p| {
        // The other open check cards are listed with their faults, for the plan agent to match by meaning.
        assert!(
            p.contains(&format!(
                "change {id2} (step 2): fault: the db check runs against the live database"
            )) && p.contains(&format!("change {id3} (step 3): fault: {BACKSLASHES}")),
            "{p}"
        );
        Some(format!(
            r#"{{"meaning": "confirm", "all": true, "same": [{id2}]}}"#
        ))
    });
    let a = say(
        &chat(&w),
        w.plan,
        Some(c1.id),
        "oui, pour tous les cas pareils",
    )
    .unwrap();
    assert!(
        matches!(&a, Answer::Applied(d) if d.iter().any(|l| l.contains("step 1 reopened")) && d.iter().any(|l| l.contains("step 2 reopened"))),
        "{a:?}"
    );
    assert_eq!(get(&w.db, c1.id).unwrap().status, "applied");
    assert_eq!(get(&w.db, c2.id).unwrap().status, "applied");
    assert_eq!(get(&w.db, c3.id).unwrap().status, "proposed");
    assert_eq!(step(&w, s3.id).status, Status::SetAside);
    let left = items(&w.db);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].key.as_deref(), Some(key(c3.id).as_str()));
    let f = yes_for_all_facts(&w);
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(
        f[0].text.contains(LIVE_DB) && f[0].text.contains("oui, pour tous les cas pareils"),
        "{}",
        f[0].text
    );
}

#[test]
fn a_plain_yes_confirms_only_its_card_and_saves_nothing() {
    let w = world();
    let (s1, s2, _) = three_steps(&w);
    let c1 = check_card(&w, &s1, LIVE_DB);
    let c2 = check_card(&w, &s2, LIVE_DB);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    planner(&w, |_| Some(r#"{"meaning": "confirm"}"#.into()));
    let a = say(&chat(&w), w.plan, Some(c1.id), "yes").unwrap();
    assert!(matches!(a, Answer::Applied(_)), "{a:?}");
    assert_eq!(get(&w.db, c1.id).unwrap().status, "applied");
    assert_eq!(get(&w.db, c2.id).unwrap().status, "proposed");
    assert_eq!(items(&w.db).len(), 1);
    assert!(yes_for_all_facts(&w).is_empty());
}

fn reader(w: &World) -> Reader<'_> {
    Reader {
        env: &w.env,
        setup: &w.setup,
        model: MODEL,
        judge: None,
    }
}

#[test]
fn a_later_card_with_a_fault_the_owner_said_yes_for_all_to_is_settled_without_him() {
    let w = world();
    let (s1, s2, s3) = three_steps(&w);
    // No yes for all saved: nothing is asked, the card waits for the owner.
    w.env
        .set_agent(|call| panic!("nobody is asked: {}", call.prompt));
    let c0 = check_card(&w, &s3, LIVE_DB);
    assert_eq!(
        settle_same_fault(&w.db, &reader(&w), &c0, Some(RUN)).unwrap(),
        None
    );
    end_unapplied(
        &w.db,
        c0.id,
        Some(RUN),
        "declined",
        DECLINED_EVENT,
        "owner",
        "test",
    )
    .unwrap();

    let c1 = check_card(&w, &s1, LIVE_DB);
    planner(&w, |_| {
        Some(r#"{"meaning": "confirm", "all": true}"#.into())
    });
    say(
        &chat(&w),
        w.plan,
        Some(c1.id),
        "yes, for every one like this",
    )
    .unwrap();
    let fact = yes_for_all_facts(&w).pop().expect("saved");

    // The same fault in other words: the model reads it as the saved one; applied with no Inbox item.
    let fid = fact.id;
    w.env.set_agent(move |call| {
        assert!(
            call.prompt.starts_with(SAME_FAULT_SYSTEM),
            "{}",
            call.prompt
        );
        let same = if call
            .prompt
            .contains("the db check is pointed at the production database")
        {
            fid
        } else {
            0
        };
        AgentReply {
            result: Some(format!(r#"{{"same": {same}}}"#)),
            ..Default::default()
        }
    });
    let c2 = check_card(
        &w,
        &s2,
        "the db check is pointed at the production database",
    );
    let done = settle_same_fault(&w.db, &reader(&w), &c2, Some(RUN)).unwrap();
    assert!(done.is_some_and(|d| d.iter().any(|l| l.contains("step 2 reopened"))));
    assert_eq!(get(&w.db, c2.id).unwrap().status, "applied");
    assert_eq!(step(&w, s2.id).status, Status::Open);
    let e = events(&w, SETTLED_EVENT);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].data["change_id"], c2.id);
    sync(&w.db, &w.db, w.plan, Some(RUN)).unwrap();
    assert!(items(&w.db).is_empty());

    // Another fault still waits for the owner.
    db::step_set_status(&w.db, s3.id, Status::Open).unwrap();
    let c3 = check_card(&w, &s3, BACKSLASHES);
    assert_eq!(
        settle_same_fault(&w.db, &reader(&w), &c3, Some(RUN)).unwrap(),
        None
    );
    assert_eq!(get(&w.db, c3.id).unwrap().status, "proposed");
}
