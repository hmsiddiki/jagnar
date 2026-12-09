//! Step 51: the judge reads the owner's memory and Jagnar's knowledge, and learns how the owner decides across a
//! project's plans.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::TurnSetup;
use crate::plan::v2::import;
use crate::plan::v2::runjudge::{Verdict, rests_from};
use std::path::PathBuf;

const PLAN: &str = "# Fruit plan\n\nGoal: small files the owner's answers fill.\n\n## Work\n\n\
- [ ] **1. The owner's fruit**\n  - Write `fruit.txt` holding the owner's fruit.\n";

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    env: FakeEnv,
    setup: TurnSetup,
}

/// The value after `head` up to the end of its line.
fn after_text<'a>(text: &'a str, head: &str) -> Option<&'a str> {
    let i = text.find(head)? + head.len();
    Some(text[i..].lines().next().unwrap_or("").trim())
}

/// A scripted judge: a "learn" question is read as the fruit the owner picked (the same way when a learned fruit way
/// says the same); anything else is decided, resting on the memory entry when the prompt shows it.
fn scripted(c: &AgentCall) -> AgentReply {
    let p = c.prompt;
    let text = if p.contains("QUESTION (learn)") {
        let said = after_text(p, "The owner's answer: ").unwrap_or("");
        let fruit = said.split_whitespace().next().unwrap_or("");
        let known = p.lines().find_map(|l| {
            let rest = l.strip_prefix('W')?;
            let (id, rest) = rest.split_once(": the owner's fruit: ")?;
            Some((
                id.parse::<i64>().ok()?,
                rest.split(" (").next()?.to_string(),
            ))
        });
        let (m, same) = match known {
            Some((id, d)) => (id, d == fruit),
            None => (0, false),
        };
        json!({"verdict": "decided", "answer": "learned", "why": "a way", "rests_on": "owner",
            "way": {"topic": "the owner's fruit", "decision": fruit, "match": m, "same": same}})
        .to_string()
    } else if p.contains("Local server: WNMP") {
        json!({"verdict": "decided", "answer": "use WNMP", "why": "the owner's memory says so",
            "rests_on": "memory: Local server"})
        .to_string()
    } else {
        json!({"verdict": "ask_owner", "problem": "which server?", "options": ["WNMP", "XAMPP"],
            "recommended": 1})
        .to_string()
    };
    AgentReply {
        result: Some(text),
        ..Default::default()
    }
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let env = FakeEnv::new();
    env.set_agent(scripted);
    World {
        root: dir.path().to_path_buf(),
        _dir: dir,
        db: Db::open_in_memory().unwrap(),
        env,
        setup: TurnSetup {
            provider: "codex".into(),
            ..Default::default()
        },
    }
}

fn plan(w: &World, file: &str) -> i64 {
    import::import_v1(&w.db, "p1", file, PLAN, None).unwrap().id
}

fn judge(w: &World, plan_id: i64) -> Judge<'_> {
    Judge {
        db: &w.db,
        env: &w.env,
        setup: &w.setup,
        plan_id,
        model: "m-big".into(),
        root: w.root.clone(),
        log_file: None,
    }
}

/// The owner settles the fruit question in a plan, and the run learns from it.
fn settle(w: &World, plan_id: i64, fruit: &str) -> Vec<Learned> {
    runjudge::owner_word(
        &w.db,
        plan_id,
        Some("run"),
        None,
        "which fruit goes in fruit.txt?",
        &format!("{fruit} (fruit.txt holds {fruit})"),
    )
    .unwrap();
    learn(&judge(w, plan_id), Some("run"), DEFAULT_AFTER).unwrap()
}

fn keep_items(w: &World) -> Vec<InboxItem> {
    w.env
        .inbox()
        .into_iter()
        .filter(|i| i.source.as_ref().is_some_and(|s| s["kind"] == SOURCE))
        .collect()
}

/// The owner answers the keep question in the Inbox.
fn answer_keep(w: &World, choice: &str) {
    let item = keep_items(w)
        .into_iter()
        .find(|i| i.status == "open")
        .expect("an open keep question");
    let key = item.key.clone().unwrap();
    w.env.answer(&key, json!({"choice": choice}));
    let item = w
        .env
        .inbox()
        .into_iter()
        .find(|i| i.key.as_deref() == Some(key.as_str()))
        .unwrap();
    assert!(answered(&w.db, &item));
}

#[test]
fn a_memory_entry_lets_the_judge_answer_without_the_owner_and_cites_it() {
    let w = world();
    let p = plan(&w, "PLAN.md");
    crate::memory::save(
        &w.db,
        &crate::memory::Entry {
            id: String::new(),
            kind: "fact".into(),
            part: "project".into(),
            scope: "p1".into(),
            title: "Local server".into(),
            body: "WNMP on Windows".into(),
            tags: String::new(),
            status: "active".into(),
            source: "user".into(),
            created_at: 0,
            updated_at: 0,
            uses: 0,
        },
    )
    .unwrap();
    let a = judge(&w, p)
        .ask(
            Some("run"),
            None,
            "agent_question",
            "which local server do I test on?",
            "",
        )
        .unwrap();
    assert!(
        matches!(&a.verdict, Verdict::Decided { answer, .. } if answer == "use WNMP"),
        "{:?}",
        a.verdict
    );
    let prompt = &w.env.requests()[0].prompt;
    assert!(
        prompt.contains("The owner's memory (suggestions, never rules"),
        "{prompt}"
    );
    assert!(prompt.contains("- [This project, fact] Local server: WNMP on Windows"));
    let entry = runjudge::log(&w.db, p).unwrap().pop().unwrap();
    assert_eq!(entry.data["from"], "memory");
    assert!(keep_items(&w).is_empty());
}

#[test]
fn three_plans_with_the_same_decision_bring_the_keep_question_once_and_a_fourth_passes_it_through()
{
    let w = world();
    let (a, b, c, d) = (
        plan(&w, "A-PLAN.md"),
        plan(&w, "B-PLAN.md"),
        plan(&w, "C-PLAN.md"),
        plan(&w, "D-PLAN.md"),
    );
    assert_eq!(settle(&w, a, "mango"), vec![Learned::Counted(1, 1)]);
    assert_eq!(settle(&w, b, "mango"), vec![Learned::Counted(1, 2)]);
    assert!(keep_items(&w).is_empty(), "not before the third plan");
    assert_eq!(settle(&w, c, "mango"), vec![Learned::Asked(1)]);
    let items = keep_items(&w);
    assert_eq!(items.len(), 1);
    assert!(items[0].text.contains("in 3 plans"), "{}", items[0].text);
    // A fourth plan before the owner answered: counted, never asked twice.
    assert_eq!(settle(&w, d, "mango"), vec![Learned::Counted(1, 4)]);
    assert_eq!(keep_items(&w).len(), 1);
    answer_keep(&w, "keep");
    let way = get(&w.db, 1).unwrap();
    assert_eq!(way.status, "kept");
    let m = crate::memory::get(&w.db, &way.memory_id).unwrap();
    assert_eq!((m.status.as_str(), m.part.as_str()), ("active", "project"));
    // A later plan's judge reads the kept way in its memory and in how the owner decides: it passes it through.
    let e = plan(&w, "E-PLAN.md");
    judge(&w, e)
        .ask(Some("run"), None, "agent_question", "which fruit?", "")
        .unwrap();
    let prompt = w.env.requests().last().unwrap().prompt.clone();
    assert!(
        prompt.contains("the owner's fruit: mango (kept in memory by the owner)"),
        "{prompt}"
    );
    assert!(
        prompt.contains("[This project, decision] the owner's fruit: mango"),
        "{prompt}"
    );
}

#[test]
fn repeats_in_one_plan_count_once_and_a_different_decision_starts_again() {
    let w = world();
    let (a, b) = (plan(&w, "A-PLAN.md"), plan(&w, "B-PLAN.md"));
    settle(&w, a, "mango");
    assert_eq!(settle(&w, a, "mango"), vec![Learned::Counted(1, 1)]);
    assert_eq!(settle(&w, b, "apple"), vec![Learned::Reset(1)]);
    let way = get(&w.db, 1).unwrap();
    assert_eq!(
        (way.decision.as_str(), way.plans.clone()),
        ("apple", vec![b])
    );
    // Each answer is learned once: a second learning finds nothing new.
    assert!(
        learn(&judge(&w, b), None, DEFAULT_AFTER)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_overturn_of_a_kept_way_brings_the_question_back_and_keeping_it_replaces_the_entry() {
    let w = world();
    let plans: Vec<i64> = ["A", "B", "C", "D"]
        .iter()
        .map(|n| plan(&w, &format!("{n}-PLAN.md")))
        .collect();
    for p in &plans[..3] {
        settle(&w, *p, "mango");
    }
    answer_keep(&w, "keep");
    let old = get(&w.db, 1).unwrap().memory_id;
    assert_eq!(settle(&w, plans[3], "apple"), vec![Learned::Asked(1)]);
    let open: Vec<_> = keep_items(&w)
        .into_iter()
        .filter(|i| i.status == "open")
        .collect();
    assert_eq!(open.len(), 1);
    assert!(open[0].text.contains("differently"), "{}", open[0].text);
    answer_keep(&w, "keep");
    let way = get(&w.db, 1).unwrap();
    assert_eq!(
        (way.status.as_str(), way.decision.as_str()),
        ("kept", "apple")
    );
    assert!(
        crate::memory::get(&w.db, &old).is_err(),
        "the old way is gone from memory"
    );
    assert_eq!(
        crate::memory::get(&w.db, &way.memory_id).unwrap().body,
        "apple"
    );
}

#[test]
fn about_me_only_when_the_owner_says_so_and_not_now_is_asked_once() {
    let w = world();
    let plans: Vec<i64> = (0..4).map(|n| plan(&w, &format!("{n}-PLAN.md"))).collect();
    for p in &plans[..3] {
        settle(&w, *p, "mango");
    }
    answer_keep(&w, "me");
    let m = crate::memory::get(&w.db, &get(&w.db, 1).unwrap().memory_id).unwrap();
    assert_eq!(
        (m.part.as_str(), m.scope.as_str(), m.status.as_str()),
        ("me", "", "active")
    );

    let w = world();
    let plans: Vec<i64> = (0..4).map(|n| plan(&w, &format!("{n}-PLAN.md"))).collect();
    for p in &plans[..3] {
        settle(&w, *p, "mango");
    }
    let suggested = get(&w.db, 1).unwrap().memory_id;
    answer_keep(&w, "later");
    assert_eq!(get(&w.db, 1).unwrap().status, "declined");
    assert!(crate::memory::get(&w.db, &suggested).is_err());
    settle(&w, plans[3], "mango");
    assert_eq!(keep_items(&w).len(), 1, "not now is asked once");
}

#[test]
fn with_no_judge_the_answers_are_matched_word_for_word() {
    let w = world();
    w.env.set_agent(|_| AgentReply {
        is_error: true,
        result: Some("down".into()),
        ..Default::default()
    });
    let (a, b) = (plan(&w, "A-PLAN.md"), plan(&w, "B-PLAN.md"));
    assert_eq!(settle(&w, a, "mango"), vec![Learned::Counted(1, 1)]);
    assert_eq!(settle(&w, b, "mango"), vec![Learned::Counted(1, 2)]);
    let way = get(&w.db, 1).unwrap();
    assert_eq!(way.topic, "which fruit goes in fruit.txt?");
}

#[test]
fn the_setting_and_what_a_verdict_rests_on() {
    assert_eq!(after(&Map::new()), 3);
    let mut s = Map::new();
    s.insert(SETTING.into(), json!(5));
    assert_eq!(after(&s), 5);
    s.insert(SETTING.into(), json!(1));
    assert_eq!(after(&s), 2);
    assert_eq!(rests_from("memory: Local server"), "memory");
    assert_eq!(rests_from("Knowledge: m-big skips tests"), "knowledge");
    assert_eq!(rests_from("plan: Design: WNMP"), "plan");
    assert_eq!(rests_from("the owner's memory: x"), "memory");
    assert_eq!(rests_from("check 3 failed"), "evidence");
    assert_eq!(rests_from("planned output"), "evidence");
    assert_eq!(rests_from(""), "");
}

#[test]
fn jagnar_knowledge_for_the_plans_models_reaches_the_judge() {
    let w = world();
    let p = plan(&w, "PLAN.md");
    let mut parts = Map::new();
    parts.insert(
        "modelNotes".into(),
        json!({"items": [
            {"model": "m-big", "good": "careful reviews", "problems": "slow on long logs"},
            {"model": "gpt-9*", "tools": "unreliable"},
            {"model": "other", "good": "nothing here"}
        ]}),
    );
    let pack = crate::knowledge_pack::Pack {
        version: 1,
        parts,
        ..Default::default()
    };
    let k = runjudge::knowledge_for(&w.db, p, "openai/gpt-9-mini", &pack).unwrap();
    assert_eq!(k, "- model gpt-9*: tool calls: unreliable\n");
    let k = runjudge::knowledge_for(&w.db, p, "m-big", &pack).unwrap();
    assert!(
        k.contains("good at: careful reviews; watch for: slow on long logs"),
        "{k}"
    );
    assert!(!k.contains("other"));
}
