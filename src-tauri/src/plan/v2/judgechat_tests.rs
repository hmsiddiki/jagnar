//! The plan's judge tab (PLAN-JUDGE-CHAT step 5): a talk turn on the plan's own chat with the whole plan record, rules,
//! words for a running step, change cards, a finished plan, the judge's question as one Inbox item, and the tab's
//! judge-level timeline. The plan agent is a scripted reader.

use super::*;
use crate::inbox::InboxItem;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::{Controls, TurnSetup};
use crate::plan::v2::blockers::Reader;
use crate::plan::v2::db::{Brief, NewStep, Step};
use crate::store::Db;
use std::path::PathBuf;

const RUN: &str = "run-judge-chat-1";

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
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Shop plan").unwrap().id;
    let brief = Brief {
        goal: "A settings page for the shop".into(),
        ..Default::default()
    };
    db::plan_set_brief(&db, plan, &brief).unwrap();
    for (n, t) in [
        ("1", "Settings form"),
        ("2", "Save the settings"),
        ("3", "Settings report"),
    ] {
        let s = db::step_add(
            &db,
            plan,
            &NewStep {
                number: n.into(),
                title: t.into(),
                goal: format!("{n}.txt says done"),
                ..Default::default()
            },
        )
        .unwrap();
        db::check_add(
            &db,
            plan,
            Some(s.id),
            "file",
            &json!({"path": format!("{n}.txt"), "contains": "done"}),
        )
        .unwrap();
    }
    World {
        _dir: dir,
        root,
        db,
        plan,
        env: FakeEnv::new(),
        setup: TurnSetup {
            provider: "codex".into(),
            ruled: true,
            ..Default::default()
        },
    }
}

fn step(w: &World, n: &str) -> Step {
    db::steps(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .find(|s| s.number == n)
        .unwrap()
}

fn chat<'a>(w: &'a World, controls: Option<&'a Controls>, run: Option<&'a str>) -> Chat<'a> {
    Chat {
        db: &w.db,
        inbox: &w.db,
        reader: Reader {
            env: &w.env,
            setup: &w.setup,
            model: "test-model",
            judge: None,
        },
        controls,
        run_id: run,
        view: Some(w.root.join("PLAN.md")),
    }
}

/// The plan agent answers by the owner's words; every question it got is kept.
fn reader(
    w: &World,
    f: impl Fn(&str) -> String + Send + Sync + 'static,
) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = asked.clone();
    w.env.set_agent(move |call| {
        assert!(call.prompt.starts_with(change::PLANNER_SYSTEM));
        keep.lock().unwrap().push(call.prompt.to_string());
        let said = call
            .prompt
            .rsplit("The owner says:\n")
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        AgentReply {
            result: Some(f(&said)),
            ..Default::default()
        }
    });
    asked
}

fn events(w: &World, name: &str) -> Vec<Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn judge_items(w: &World) -> Vec<InboxItem> {
    crate::inbox::list(&w.db)
        .unwrap()
        .into_iter()
        .filter(|i| {
            i.status == "open"
                && i.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with(QUESTION_KEY))
        })
        .collect()
}

#[test]
fn a_talk_turn_reads_the_whole_record_and_keeps_both_lines() {
    let w = world();
    db::fact_add(
        &w.db,
        w.plan,
        None,
        runjudge::OWNER_FACT,
        "aloelo.dev is localhost",
        "",
    )
    .unwrap();
    runjudge::note(
        &w.db,
        w.plan,
        None,
        None,
        "event",
        "step 1 was sent back once: the form had no label",
    )
    .unwrap();
    db::step_set_status(&w.db, step(&w, "2").id, Status::Working).unwrap();
    let asked = reader(&w, |_| {
        r#"{"meaning": "talk", "answer": "Step 2 is at work; step 1 was sent back once for a missing label."}"#.into()
    });
    let a = say(&chat(&w, None, None), w.plan, "how is it going?").unwrap();
    assert_eq!(
        a,
        Answer::Talk("Step 2 is at work; step 1 was sent back once for a missing label.".into())
    );
    let p = asked.lock().unwrap()[0].clone();
    assert!(p.contains(TALK_SYSTEM), "the judge tab's role");
    for part in [
        "A settings page for the shop",
        "2 Save the settings [working]",
        "aloelo.dev is localhost",
        "the form had no label",
        "- step 2: Save the settings",
    ] {
        assert!(p.contains(part), "{part} missing in:\n{p}");
    }
    // The owner's words and the reply are kept per plan and come back as the tab's chat lines.
    let page = timeline(&w.db, w.plan, 0).unwrap();
    let chat_lines: Vec<(&str, &str)> = page
        .lines
        .iter()
        .filter(|l| l.kind == "chat")
        .map(|l| (l.state, l.text.as_str()))
        .collect();
    assert_eq!(
        chat_lines,
        vec![
            ("owner", "how is it going?"),
            (
                "judge",
                "Step 2 is at work; step 1 was sent back once for a missing label."
            ),
        ]
    );
}

#[test]
fn a_rule_said_in_the_judge_tab_is_saved_and_told_to_the_step_at_work() {
    let w = world();
    db::step_set_status(&w.db, step(&w, "1").id, Status::Working).unwrap();
    reader(&w, |_| {
        r#"{"meaning": "rule", "rule": "never touch the live database"}"#.into()
    });
    let controls = Controls::default();
    let a = say(
        &chat(&w, Some(&controls), Some(RUN)),
        w.plan,
        "the live db is off limits, always",
    )
    .unwrap();
    assert_eq!(
        a,
        Answer::Saved("Saved for this plan: never touch the live database".into())
    );
    assert!(
        db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.kind == runjudge::OWNER_FACT && f.text == "never touch the live database")
    );
    assert_eq!(controls.take_told().len(), 1);
    let page = timeline(&w.db, w.plan, 0).unwrap();
    assert!(
        page.lines
            .iter()
            .any(|l| l.kind == "rule_saved" && l.state == "saved")
    );
    // The judge's reply is the rule line itself: the tab shows it once.
    let saved = page
        .lines
        .iter()
        .filter(|l| l.text == "Saved for this plan: never touch the live database")
        .count();
    assert_eq!(saved, 1, "{:?}", page.lines);
}

#[test]
fn a_rule_that_goes_against_a_check_changes_that_check_with_no_card() {
    let w = world();
    db::step_set_status(&w.db, step(&w, "1").id, Status::Done).unwrap();
    db::step_set_status(&w.db, step(&w, "3").id, Status::Working).unwrap();
    let old3 = db::checks(&w.db, w.plan, Some(step(&w, "3").id)).unwrap()[0].id;
    let old1 = db::checks(&w.db, w.plan, Some(step(&w, "1").id)).unwrap()[0].id;
    reader(&w, move |_| {
        json!({"meaning": "rule", "rule": "every report goes in out/", "edits": [
            {"op": "change_step", "step": "3", "remove_checks": [old3],
             "add_checks": [{"kind": "file", "spec": {"path": "out/3.txt", "contains": "done"}}]},
            {"op": "change_step", "step": "1", "remove_checks": [old1],
             "add_checks": [{"kind": "file", "spec": {"path": "out/1.txt", "contains": "done"}}]},
            {"op": "change_step", "step": "2", "title": "Not a check edit"}
        ]})
        .to_string()
    });
    let controls = Controls::default();
    let a = say(
        &chat(&w, Some(&controls), Some(RUN)),
        w.plan,
        "reports always go in the out folder",
    )
    .unwrap();
    let Answer::Saved(text) = &a else {
        panic!("{a:?}")
    };
    assert!(
        text.starts_with("Saved for this plan: every report goes in out/"),
        "{text}"
    );
    assert!(text.contains("step 3 changed"), "{text}");
    // Step 3 (not done) now checks out/3.txt; done step 1 and the title edit are left alone.
    let c3 = db::checks(&w.db, w.plan, Some(step(&w, "3").id)).unwrap();
    assert_eq!(c3.len(), 1);
    assert_eq!(c3[0].spec["path"], "out/3.txt");
    let c1 = db::checks(&w.db, w.plan, Some(step(&w, "1").id)).unwrap();
    assert_eq!(c1[0].id, old1);
    assert_eq!(step(&w, "2").title, "Save the settings");
    // No card waits, and the step at work hears the changed checks with the rule.
    assert!(change::pending(&w.db, w.plan).unwrap().is_empty());
    let told = controls.take_told();
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("out/3.txt"), "{told:?}");
}

#[test]
fn a_step_added_on_the_same_model_as_the_others_gets_that_model() {
    let w = world();
    for n in ["1", "2", "3"] {
        let s = step(&w, n);
        let mut new = NewStep {
            number: s.number.clone(),
            title: s.title.clone(),
            goal: s.goal.clone(),
            model: "claude-haiku-5-5".into(),
            ..Default::default()
        };
        new.status = Some(s.status);
        db::step_update(&w.db, s.id, &new).unwrap();
    }
    let text = change::plan_text(&w.db, w.plan).unwrap();
    assert!(
        text.contains("- 1 Settings form [open] (model claude-haiku-5-5)"),
        "{text}"
    );
    let added = change::Edit::AddStep {
        number: String::new(),
        title: "Settings export".into(),
        goal: String::new(),
        requirements: vec![],
        needs: vec![],
        after: String::new(),
        checks: vec![],
        model: " claude-haiku-5-5 ".into(),
    };
    let parsed: Vec<change::Edit> = serde_json::from_value(json!([
        {"op": "add_step", "title": "Settings export", "model": " claude-haiku-5-5 "}
    ]))
    .unwrap();
    assert_eq!(parsed, vec![added]);
    let mut done = Vec::new();
    change::apply_edit(&w.db, w.plan, &parsed[0], &mut done).unwrap();
    assert_eq!(step(&w, "4").model, "claude-haiku-5-5");
}

#[test]
fn words_about_a_running_step_reach_its_agent_and_nothing_reaches_a_step_not_at_work() {
    let w = world();
    let s2 = step(&w, "2");
    db::step_set_status(&w.db, s2.id, Status::Working).unwrap();
    reader(&w, |said| {
        match said {
        "step 3: use port 8080" => {
            r#"{"meaning": "tell", "tell": [{"step": "3", "words": "use port 8080"}]}"#.into()
        }
        _ => r#"{"meaning": "tell", "tell": [{"step": 2, "words": "save to settings.json, not the db"}]}"#.into(),
    }
    });
    let controls = Controls::default();
    let ch = chat(&w, Some(&controls), Some(RUN));
    let a = say(&ch, w.plan, "the saving one should write settings.json").unwrap();
    assert!(
        matches!(&a, Answer::Told(t) if t.starts_with("Told step 2")),
        "{a:?}"
    );
    let told = controls.take_told();
    assert_eq!(told.len(), 1);
    assert!(
        told[0].contains("save to settings.json, not the db"),
        "{}",
        told[0]
    );
    let e = events(&w, runjudge::TOLD_STEP_EVENT);
    assert_eq!((e.len(), e[0].step_id), (1, Some(s2.id)));
    // Step 3 is not at work: it is told nothing, and the judge asks which step.
    let a = say(&ch, w.plan, "step 3: use port 8080").unwrap();
    assert_eq!(
        a,
        Answer::Ask("Which step is it for? At work now: step 2.".into())
    );
    assert!(controls.take_told().is_empty());
    // No run going: nothing is passed on, and the reply says so.
    let a = say(
        &chat(&w, None, None),
        w.plan,
        "the saving one should write settings.json",
    )
    .unwrap();
    assert!(
        matches!(&a, Answer::Talk(t) if t.starts_with("No step is at work now")),
        "{a:?}"
    );
    let page = timeline(&w.db, w.plan, 0).unwrap();
    let told: Vec<_> = page.lines.iter().filter(|l| l.kind == "told").collect();
    assert_eq!(told.len(), 1);
    assert_eq!(
        (told[0].state, told[0].step.as_deref()),
        ("told", Some("2"))
    );
}

#[test]
fn a_change_word_in_the_judge_tab_makes_a_card_and_a_finished_plan_still_answers() {
    let w = world();
    for n in ["1", "2", "3"] {
        db::step_set_status(&w.db, step(&w, n).id, Status::Done).unwrap();
    }
    reader(&w, |said| {
        match said {
        "add a step that writes the docs" => r#"{"meaning": "change", "why": "docs are wanted", "edits": [{"op": "add_step", "title": "Docs", "goal": "docs.txt says done", "checks": [{"kind": "file", "spec": {"path": "docs.txt", "contains": "done"}}]}]}"#.into(),
        "yes" => r#"{"meaning": "confirm"}"#.into(),
        _ => r#"{"meaning": "talk", "answer": "All three steps are done."}"#.into(),
    }
    });
    let ch = chat(&w, None, None);
    assert_eq!(
        say(&ch, w.plan, "is it all done?").unwrap(),
        Answer::Talk("All three steps are done.".into())
    );
    let a = say(&ch, w.plan, "add a step that writes the docs").unwrap();
    assert!(matches!(a, Answer::Card(_)), "{a:?}");
    assert_eq!(change::pending(&w.db, w.plan).unwrap().len(), 1);
    let a = say(&ch, w.plan, "yes").unwrap();
    assert!(matches!(a, Answer::Applied(_)), "{a:?}");
    assert!(
        db::steps(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|s| s.title == "Docs")
    );
    let page = timeline(&w.db, w.plan, 0).unwrap();
    let states: Vec<&str> = page
        .lines
        .iter()
        .filter(|l| l.kind == "change")
        .map(|l| l.state)
        .collect();
    assert_eq!(states, vec!["proposed", "confirmed"]);
}

#[test]
fn the_judges_question_is_one_inbox_item_answered_in_either_place() {
    let w = world();
    db::step_set_status(&w.db, step(&w, "2").id, Status::Working).unwrap();
    let asked = reader(&w, |said| {
        if said.starts_with("My answer to your question") {
            r#"{"meaning": "rule", "rule": "the shop's currency is EUR"}"#.into()
        } else if said == "port 8080" {
            r#"{"meaning": "talk", "answer": "Noted: port 8080.", "answers_question": true}"#.into()
        } else if said == "which port?" {
            r#"{"meaning": "ask", "question": "Which port should the page use?", "options": ["8080", "3000"]}"#.into()
        } else {
            r#"{"meaning": "ask", "question": "Which currency does the shop use?", "options": []}"#
                .into()
        }
    });
    let ch = chat(&w, None, None);
    let a = say(&ch, w.plan, "which port?").unwrap();
    assert_eq!(
        a,
        Answer::Asked("Which port should the page use? (8080 / 3000)".into())
    );
    let items = judge_items(&w);
    assert_eq!(items.len(), 1, "one Inbox item at once");
    let form = items[0].form.clone().unwrap();
    assert_eq!(form["type"], "chat-question");
    assert_eq!(
        form["questions"][0]["question"],
        "Which port should the page use?"
    );
    assert_eq!(form["questions"][0]["options"][1]["label"], "3000");
    // The record the next turn reads names the open question.
    assert!(open_question(&ch, w.plan).unwrap().is_some());
    // Answered in the tab: the item is gone from the Inbox too.
    say(&ch, w.plan, "port 8080").unwrap();
    assert!(
        asked.lock().unwrap()[1]
            .contains("Your question to the owner, still open: Which port should the page use?")
    );
    assert!(judge_items(&w).is_empty());
    assert!(open_question(&ch, w.plan).unwrap().is_none());

    // A newer question while one is open: still one item.
    say(&ch, w.plan, "what else?").unwrap();
    say(&ch, w.plan, "which port?").unwrap();
    assert_eq!(judge_items(&w).len(), 1);
    // Answered in the Inbox: the item is answered there, the tab gets the answer line and the judge reads it.
    say(&ch, w.plan, "currency?").unwrap();
    let item = judge_items(&w).pop().unwrap();
    crate::inbox::answer(&w.db, &item.id, &json!({"text": "EUR"}), "desktop").unwrap();
    let a = answer_from_inbox(&ch, w.plan, item.key.as_deref().unwrap(), "EUR").unwrap();
    assert_eq!(
        a,
        Answer::Saved("Saved for this plan: the shop's currency is EUR".into())
    );
    assert!(judge_items(&w).is_empty());
    let page = timeline(&w.db, w.plan, 0).unwrap();
    let q: Vec<_> = page.lines.iter().filter(|l| l.kind == "question").collect();
    assert_eq!(
        q.iter().map(|l| l.state).collect::<Vec<_>>(),
        // Answered in the tab; replaced twice by a newer question; answered in the Inbox.
        vec![
            "open", "answered", "open", "answered", "open", "answered", "open", "answered"
        ]
    );
    assert_eq!(
        q[3].text,
        "The judge's question was replaced by a newer one."
    );
    assert_eq!(q[6].item_id.as_deref(), Some(item.id.as_str()));
    assert_eq!(q[7].text, "Answered in the Inbox: EUR");
    // Answered once only.
    assert!(answer_from_inbox(&ch, w.plan, item.key.as_deref().unwrap(), "EUR").is_err());
}

#[test]
fn the_tab_timeline_holds_only_judge_level_lines_after_an_id() {
    let w = world();
    let s1 = step(&w, "1");
    let add = |event: &str, reason: &str, data: Value| {
        db::timeline_add(
            &w.db,
            w.plan,
            Some(RUN),
            Some(s1.id),
            "runner",
            event,
            reason,
            &data,
        )
        .unwrap()
    };
    add("run_started", "run started", json!({}));
    let first = add("step_started", "step 1 started", json!({}));
    add("agent_tool", "Edit 1.txt", json!({}));
    add("claim_proved", "1.txt says done", json!({}));
    add("check_ran", "file check passed", json!({}));
    add("step_blocked", "step 1 needs a grant", json!({}));
    add(
        "judge_asked",
        "step 1 asked the judge: which label?",
        json!({}),
    );
    add(
        "judge_answered",
        "step 1: \"which label?\": decided: Name",
        json!({}),
    );
    add("quality_reviewed", "review passed", json!({}));
    let mid = add("step_done", "step 1 done", json!({}));
    add("agent_message", "I am done", json!({}));
    let last = add(runjudge::TOLD_STEP_EVENT, "Told step 1: use EUR", json!({}));
    add("handover_note_asked", "note asked", json!({}));

    let page = timeline(&w.db, w.plan, 0).unwrap();
    let kinds: Vec<(&str, &str)> = page.lines.iter().map(|l| (l.kind, l.state)).collect();
    assert_eq!(
        kinds,
        vec![
            ("step_started", "started"),
            ("blocked", "blocked"),
            ("asked", "asked"),
            ("asked", "answered"),
            ("step_done", "done"),
            ("told", "told"),
        ]
    );
    assert_eq!(page.lines[0].id, first);
    assert_eq!(page.lines[0].step.as_deref(), Some("1"));
    assert!(
        page.last_id > last,
        "the last id read covers the step work after it"
    );
    let after = timeline(&w.db, w.plan, mid).unwrap();
    assert_eq!(
        after.lines.iter().map(|l| l.id).collect::<Vec<_>>(),
        vec![last]
    );
    let none = timeline(&w.db, w.plan, page.last_id).unwrap();
    assert!(none.lines.is_empty());
    assert_eq!(none.last_id, page.last_id);
    // Every kind the tab may show is a judge-level one.
    for e in [
        "agent_tool",
        "agent_message",
        "claim_proved",
        "check_ran",
        "quality_reviewed",
        "run_started",
    ] {
        assert!(kind_of(e).is_none(), "{e}");
    }
}
