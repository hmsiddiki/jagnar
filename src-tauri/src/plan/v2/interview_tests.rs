//! The brief interview (V-20): the plan agent reads the project, and what the project answers (proved in its files) is
//! never asked; each open branch is one plain question, read by its meaning in any language (unclear, unreadable or no
//! model: asked again, never guessed, with no count); each answer is a brief line with its reason; the owner agrees the
//! brief in parts, once, and only then is it the plan's brief. A fake project (files in the fake env) holds the answers.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::TurnSetup;
use std::sync::{Arc, Mutex};

const MODEL: &str = "test-model";
const REQUEST: &str = "A settings page for the shop";

struct World {
    db: Db,
    plan: i64,
    env: FakeEnv,
    setup: TurnSetup,
}

fn world() -> World {
    let env = FakeEnv::new();
    env.put("docs/SERVER.md", "# Server\nAll site PHP runs under   WNMP on the Windows PC.\nThere is no own web server in this project.\n");
    env.put("includes/settings.php", "<?php\n// Shop settings live in the qc_settings table; the other tools read them from there.\n");
    env.put(
        "docs/TESTING.md",
        "Test only on the scratch copy at scratch.test, never on the live shop.\n",
    );
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Settings").unwrap().id;
    World {
        db,
        plan,
        env,
        setup: TurnSetup {
            provider: "codex".into(),
            ruled: true,
            ..Default::default()
        },
    }
}

fn iv(w: &World) -> Interviewer<'_> {
    Interviewer {
        db: &w.db,
        env: &w.env,
        setup: &w.setup,
        model: MODEL,
        reader: MODEL,
    }
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn after<'a>(prompt: &'a str, mark: &str) -> &'a str {
    prompt.split(mark).nth(1).unwrap_or("").trim()
}

/// The naive plan agent's look at the project: it asks where PHP runs (the project answers that) and proves where the
/// settings live; scope and "done" are open.
const OPEN: &str = r#"Here is what I found:
```json
{"goal": "A settings page where the shop owner changes the shop's settings",
 "branches": [
  {"part": "design", "topic": "where the PHP runs", "question": "Where should the PHP run?", "options": ["WNMP", "its own server"]},
  {"part": "design", "topic": "where settings are saved", "question": "Where are the settings saved?", "answer": "Settings saved in the qc_settings table", "why": "the other tools read them from there", "source": "includes/settings.php", "quote": "Shop settings live in the qc_settings table"},
  {"part": "not doing", "topic": "what is out of scope", "question": "Is a new login system part of this?"},
  {"part": "done_when", "topic": "what done means", "question": "How do we know it is done?"}
 ]}
```"#;

/// The plan agent's look-up: it really reads the fake project and answers only what a file says.
fn honest_lookup(prompt: &str, env: &FakeEnv) -> String {
    let q = after(prompt, "The question for the owner (").to_lowercase();
    if q.contains("php") && env.text("docs/SERVER.md").contains("WNMP") {
        return r#"{"answered": true, "answer": "PHP under WNMP, no own server", "why": "the owner tests all site PHP there", "source": "docs/SERVER.md", "quote": "All site PHP runs under WNMP on the Windows PC."}"#.into();
    }
    if q.contains("which site") && env.text("docs/TESTING.md").contains("scratch") {
        return r#"{"answered": true, "answer": "Scratch copy only", "source": "./docs/TESTING.md", "quote": "Test only on the scratch copy at scratch.test"}"#.into();
    }
    r#"{"answered": false}"#.into()
}

type Reader = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// The agents: the plan agent's look (`open`), its look-up, and the reader (`reader(system, owner's words)`; None: no
/// answer at all). Every question asked of a model is kept.
fn agents(
    w: &World,
    open: &'static str,
    reader: impl Fn(&str, &str) -> Option<String> + Send + Sync + 'static,
) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    let reader: Reader = Arc::new(reader);
    w.env.set_agent(move |call| {
        assert_eq!(call.mode, "plan", "the interview's sessions are read-only");
        kept.lock().unwrap().push(call.prompt.to_string());
        let p = call.prompt;
        let result = if p.starts_with(OPEN_SYSTEM) {
            Some(open.to_string())
        } else if p.starts_with(LOOKUP_SYSTEM) {
            Some(honest_lookup(p, call.env))
        } else if p.starts_with(READER_SYSTEM) {
            reader(READER_SYSTEM, after(p, "The owner's reply:\n"))
        } else if p.starts_with(PART_SYSTEM) {
            reader(PART_SYSTEM, after(p, "The owner's reply:\n"))
        } else {
            panic!("an unexpected question: {p}")
        };
        match result {
            Some(r) => AgentReply {
                result: Some(r),
                ..Default::default()
            },
            None => AgentReply {
                result: Some("the model is down".into()),
                is_error: true,
                ..Default::default()
            },
        }
    });
    asked
}

/// The owner's replies as the reader reads them.
fn owner_reader(system: &str, said: &str) -> Option<String> {
    Some(
        match (system == PART_SYSTEM, said) {
            (false, "Nein, kein neues Login-System, das alte bleibt.") => {
                r#"{"meaning": "answer", "line": "No new login system", "why": "the shop's login stays as it is"}"#
            }
            (false, "When a saved value shows again after reload") => {
                r#"{"meaning": "answer", "line": "A value saved on the settings page shows again after a reload", "opens": [{"part": "constraints", "topic": "where it is tested", "question": "Which site do we test on?"}]}"#
            }
            (true, "ja") | (true, "ok, passt") => r#"{"meaning": "confirm"}"#,
            (true, "Add that PHP is 8.2") => {
                r#"{"meaning": "change", "lines": [{"text": "PHP under WNMP, no own server", "why": "the owner tests all site PHP there"}, {"text": "Settings saved in the qc_settings table", "why": "the other tools read them from there"}, {"text": "PHP 8.2"}]}"#
            }
            _ => r#"{"meaning": "unclear"}"#,
        }
        .to_string(),
    )
}

fn question_text(t: &Turn) -> String {
    match t {
        Turn::Question(q) => q.clone(),
        other => panic!("a question was expected: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// V-20: never ask what the project answers.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v20_the_interview_never_asks_what_the_project_answers() {
    let w = world();
    let asked = agents(&w, OPEN, owner_reader);
    let t = start(&iv(&w), w.plan, REQUEST).unwrap();
    // Where PHP runs was looked up in the project and settled there; where the settings live was proved at once.
    assert_eq!(question_text(&t), "Is a new login system part of this?");
    let project = events(&w, PROJECT_EVENT);
    assert_eq!(project.len(), 2, "{project:?}");
    assert!(project.iter().any(|e| e.reason.contains("where the PHP runs") && e.reason.contains("docs/SERVER.md")), "{project:?}");
    assert!(
        project
            .iter()
            .any(|e| e.reason.contains("where settings are saved")
                && e.reason.contains("includes/settings.php")),
        "{project:?}"
    );
    // The plan agent read the project with its memory, read-only, and was told never to ask what the project answers.
    let first = asked.lock().unwrap()[0].clone();
    assert!(
        first.contains(REQUEST)
            && first.contains("The project memory")
            && first.contains("never asked what the project answers"),
        "{first}"
    );

    // One plain question at a time; an answer in another language is a line with its reason.
    let t = say(
        &iv(&w),
        w.plan,
        "Nein, kein neues Login-System, das alte bleibt.",
    )
    .unwrap();
    assert_eq!(question_text(&t), "How do we know it is done?");
    // The answer opens a branch; the project answers it, so it is not asked.
    let t = say(
        &iv(&w),
        w.plan,
        "When a saved value shows again after reload",
    )
    .unwrap();
    let Turn::Part(goal) = &t else {
        panic!("{t:?}")
    };
    assert!(
        goal.contains("part 1 of 5: Goal") && goal.contains("A settings page where the shop owner"),
        "{goal}"
    );

    let questions: Vec<String> = events(&w, ASKED_EVENT)
        .into_iter()
        .map(|e| e.reason)
        .collect();
    assert_eq!(
        questions,
        vec![
            "Is a new login system part of this?",
            "How do we know it is done?"
        ]
    );
    assert!(questions.iter().all(|q| !q.to_lowercase().contains("php")
        && !q.contains("saved")
        && !q.contains("Which site")));
    assert_eq!(
        events(&w, PROJECT_EVENT).len(),
        3,
        "the opened branch was settled by docs/TESTING.md"
    );
    // The questions the owner saw are exactly the Jagnar lines of the interview.
    let shown = transcript(&w.db, w.plan).unwrap();
    assert!(
        !shown.contains("Where should the PHP run") && !shown.contains("Which site do we test on"),
        "{shown}"
    );

    // Agreed in parts: the design part carries the project's lines with their reasons and where they come from.
    let t = say(&iv(&w), w.plan, "ja").unwrap();
    let Turn::Part(design) = &t else {
        panic!("{t:?}")
    };
    assert!(design.contains("part 2 of 5: Design"), "{design}");
    assert!(design.contains("PHP under WNMP, no own server Why: the owner tests all site PHP there (the project says so: docs/SERVER.md"), "{design}");
    assert!(
        design.contains(
            "Settings saved in the qc_settings table Why: the other tools read them from there"
        ),
        "{design}"
    );
    for _ in 0..3 {
        assert!(matches!(
            say(&iv(&w), w.plan, "ok, passt").unwrap(),
            Turn::Part(_)
        ));
    }
    let t = say(&iv(&w), w.plan, "ja").unwrap();
    let Turn::Agreed(text) = &t else {
        panic!("{t:?}")
    };
    assert!(text.starts_with("Goal: A settings page"), "{text}");
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    assert_eq!(brief.design.len(), 2);
    assert_eq!(brief.design[0].text, "PHP under WNMP, no own server");
    assert!(
        brief.design[0]
            .why
            .contains("docs/SERVER.md: \"All site PHP runs under WNMP on the Windows PC.\""),
        "{:?}",
        brief.design
    );
    assert_eq!(brief.not_doing, vec!["No new login system"]);
    assert_eq!(
        brief.done_when,
        vec!["A value saved on the settings page shows again after a reload"]
    );
    assert_eq!(brief.constraints, vec!["Scratch copy only"]);
    assert_eq!(events(&w, AGREED_EVENT).len(), 1);
}

#[test]
fn a_claim_the_project_does_not_prove_is_not_taken_and_is_asked() {
    let w = world();
    agents(
        &w,
        r#"{"goal": "g", "branches": [
            {"part": "design", "topic": "the database", "question": "Which database?", "answer": "Postgres", "source": "includes/settings.php", "quote": "uses Postgres"},
            {"part": "design", "topic": "the cache", "question": "Which cache?", "answer": "Redis", "source": "docs/CACHE.md", "quote": "Redis is the cache"},
            {"part": "design", "topic": "the host", "question": "Which host?", "answer": "basevm1", "source": "../other/hosts.txt", "quote": "basevm1 serves it"},
            {"part": "design", "topic": "the queue", "question": "Which queue?", "answer": "none", "source": "docs/SERVER.md", "quote": "PHP"}
        ]}"#,
        |_, _| Some(r#"{"meaning": "unclear"}"#.into()),
    );
    let t = start(&iv(&w), w.plan, REQUEST).unwrap();
    assert_eq!(question_text(&t), "Which database?");
    let not: Vec<String> = events(&w, NOT_PROVEN_EVENT)
        .into_iter()
        .map(|e| e.reason)
        .collect();
    assert_eq!(not.len(), 4, "{not:?}");
    assert!(
        not[0].contains("includes/settings.php does not say \"uses Postgres\""),
        "{not:?}"
    );
    assert!(not[1].contains("docs/CACHE.md cannot be read"), "{not:?}");
    assert!(not[2].contains("is outside the project"), "{not:?}");
    assert!(not[3].contains("quotes no words"), "{not:?}");
    assert!(events(&w, PROJECT_EVENT).is_empty());
    let (_, s) = get(&w.db, w.plan).unwrap().unwrap();
    assert!(
        s.branches.iter().all(|b| b.status == "open"),
        "{:?}",
        s.branches
    );
}

#[test]
fn proof_reads_the_file_with_any_spacing_and_case() {
    let w = world();
    assert_eq!(
        proven(&w.env, "docs/SERVER.md", "\"all site php runs under wnmp\""),
        Ok(())
    );
    assert_eq!(
        proven(&w.env, "./docs/SERVER.md", "There is no own\nweb server"),
        Ok(())
    );
    assert!(
        proven(&w.env, "", "anything at all")
            .unwrap_err()
            .contains("names no file")
    );
    assert!(
        proven(&w.env, "/etc/hosts", "localhost here")
            .unwrap_err()
            .contains("outside the project")
    );
    assert!(
        proven(&w.env, "memory", "the scratch site is scratch.test")
            .unwrap_err()
            .contains("memory does not say it")
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The owner's words: by meaning, never guessed.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn unclear_unreadable_and_no_model_ask_again_and_never_guess() {
    let w = world();
    let n = Arc::new(Mutex::new(0usize));
    let m = n.clone();
    agents(&w, OPEN, move |_, _| {
        let mut n = m.lock().unwrap();
        *n += 1;
        match *n % 4 {
            0 => Some(r#"{"meaning": "unclear", "plainer": "Should a new login system be built, yes or no?"}"#.into()),
            1 => Some("I think they mean yes".into()),
            2 => None,
            _ => Some(r#"{"meaning": "answer", "line": ""}"#.into()),
        }
    });
    start(&iv(&w), w.plan, REQUEST).unwrap();
    for i in 0..30 {
        let t = say(&iv(&w), w.plan, "hmm").unwrap();
        let Turn::Ask(text) = &t else {
            panic!("{i}: {t:?}")
        };
        assert!(text.contains("login system"), "{text}");
    }
    let (_, s) = get(&w.db, w.plan).unwrap().unwrap();
    assert_eq!(s.stage, "questions");
    assert!(
        s.branches
            .iter()
            .find(|b| b.topic == "what is out of scope")
            .is_some_and(|b| b.status == "open")
    );
    assert!(events(&w, SETTLED_EVENT).is_empty());
    assert_eq!(
        events(&w, ASKED_EVENT).len(),
        1,
        "asking again is not a new question"
    );
    let reads = events(&w, READ_EVENT);
    assert_eq!(reads.len(), 30);
    assert!(
        reads
            .iter()
            .any(|e| e.reason.contains("could not be read (by no model")),
        "{reads:?}"
    );
    assert_eq!(
        current(&w.db, w.plan).unwrap(),
        Some(Turn::Question("Is a new login system part of this?".into()))
    );
}

#[test]
fn a_question_is_answered_and_the_question_stands() {
    let w = world();
    agents(&w, OPEN, |_, said| {
        Some(match said {
            "What would a new login system mean?" => {
                r#"{"meaning": "talk", "answer": "A new sign-in page and its own user table."}"#
                    .into()
            }
            _ => owner_reader(READER_SYSTEM, said)?,
        })
    });
    start(&iv(&w), w.plan, REQUEST).unwrap();
    let t = say(&iv(&w), w.plan, "What would a new login system mean?").unwrap();
    assert_eq!(t, Turn::Talk("A new sign-in page and its own user table.\n\nStill open: Is a new login system part of this?".into()));
    let shown = transcript(&w.db, w.plan).unwrap();
    assert!(
        shown.contains("Owner: What would a new login system mean?")
            && shown.contains("Jagnar: A new sign-in page"),
        "{shown}"
    );
    let t = say(
        &iv(&w),
        w.plan,
        "Nein, kein neues Login-System, das alte bleibt.",
    )
    .unwrap();
    assert_eq!(question_text(&t), "How do we know it is done?");
    let settled = events(&w, SETTLED_EVENT);
    assert_eq!(settled.len(), 1);
    assert!(
        settled[0]
            .reason
            .contains("No new login system (why: the shop's login stays as it is)"),
        "{settled:?}"
    );
    assert_eq!(settled[0].actor, "owner");
}

// ---------------------------------------------------------------------------------------------------------------
// The brief, agreed in parts, once.
// ---------------------------------------------------------------------------------------------------------------

fn to_the_parts(w: &World) {
    start(&iv(w), w.plan, REQUEST).unwrap();
    say(
        &iv(w),
        w.plan,
        "Nein, kein neues Login-System, das alte bleibt.",
    )
    .unwrap();
    assert!(matches!(
        say(
            &iv(w),
            w.plan,
            "When a saved value shows again after reload"
        )
        .unwrap(),
        Turn::Part(_)
    ));
}

#[test]
fn the_brief_is_agreed_in_parts_once_and_a_changed_part_is_shown_again() {
    let w = world();
    agents(&w, OPEN, owner_reader);
    to_the_parts(&w);
    assert_eq!(
        db::plan_get(&w.db, w.plan).unwrap().brief,
        Brief::default(),
        "nothing is the plan's brief before it is agreed"
    );
    say(&iv(&w), w.plan, "ja").unwrap();
    let t = say(&iv(&w), w.plan, "Add that PHP is 8.2").unwrap();
    let Turn::Part(card) = &t else {
        panic!("{t:?}")
    };
    assert!(
        card.contains("part 2 of 5: Design")
            && card.contains("- PHP 8.2 Why: the owner's words: \"Add that PHP is 8.2\""),
        "{card}"
    );
    assert_eq!(events(&w, PART_CHANGED_EVENT).len(), 1);
    // Unclear words at a part ask again and agree nothing.
    assert!(matches!(say(&iv(&w), w.plan, "hmm").unwrap(), Turn::Ask(_)));
    for _ in 0..4 {
        say(&iv(&w), w.plan, "ok, passt").unwrap();
    }
    let agreed: Vec<String> = events(&w, PART_AGREED_EVENT)
        .into_iter()
        .map(|e| e.data["part"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        agreed,
        vec!["goal", "design", "constraints", "not_doing", "done_when"],
        "each part once, in order"
    );
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    assert_eq!(
        brief
            .design
            .iter()
            .map(|d| d.text.as_str())
            .collect::<Vec<_>>(),
        vec![
            "PHP under WNMP, no own server",
            "Settings saved in the qc_settings table",
            "PHP 8.2"
        ]
    );
    // Agreed once: the interview does not open again; a change goes through the plan's chat.
    assert!(
        say(&iv(&w), w.plan, "ja")
            .unwrap_err()
            .contains("plan's chat")
    );
    assert!(
        start(&iv(&w), w.plan, REQUEST)
            .unwrap_err()
            .contains("plan's chat")
    );
    assert!(matches!(
        current(&w.db, w.plan).unwrap(),
        Some(Turn::Agreed(_))
    ));
}

#[test]
fn the_steps_are_written_within_the_agreed_brief() {
    let w = world();
    agents(&w, OPEN, owner_reader);
    let models = vec![AgentModel {
        id: MODEL.into(),
        label: String::new(),
        price: None,
    }];
    assert!(
        steps_prompt(&w.db, w.plan, &models)
            .unwrap_err()
            .contains("No brief interview")
    );
    to_the_parts(&w);
    assert!(
        steps_prompt(&w.db, w.plan, &models)
            .unwrap_err()
            .contains("not agreed yet")
    );
    for _ in 0..5 {
        say(&iv(&w), w.plan, "ja").unwrap();
    }
    let p = steps_prompt(&w.db, w.plan, &models).unwrap();
    assert!(
        p.starts_with("Plan the following work"),
        "the planner's own prompt: {p}"
    );
    assert!(
        p.contains(REQUEST)
            && p.contains("The brief the owner agreed")
            && p.contains("- PHP under WNMP, no own server Why:"),
        "{p}"
    );
    assert!(p.contains("Not doing:\n- No new login system"), "{p}");
}

// ---------------------------------------------------------------------------------------------------------------
// The plan agent and its answers.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_plan_agent_unable_to_read_the_project_keeps_nothing() {
    let w = world();
    agents(&w, "no json here", |_, _| None);
    assert!(
        start(&iv(&w), w.plan, REQUEST)
            .unwrap_err()
            .contains("could not be read")
    );
    assert_eq!(get(&w.db, w.plan).unwrap(), None);
    w.env.set_agent(|_| AgentReply {
        result: Some("down".into()),
        is_error: true,
        ..Default::default()
    });
    assert!(
        start(&iv(&w), w.plan, REQUEST)
            .unwrap_err()
            .contains("could not read the project")
    );
    assert_eq!(get(&w.db, w.plan).unwrap(), None);
    assert!(
        say(&iv(&w), w.plan, "ja")
            .unwrap_err()
            .contains("No brief interview")
    );
}

#[test]
fn the_models_answers_are_read() {
    let (goal, b) = parse_open("```json\n{\"goal\": \" G \", \"branches\": [{\"part\": \"Not Doing\", \"topic\": \"t\", \"question\": \"q?\"}]}\n```").unwrap();
    assert_eq!(
        (goal.as_str(), b[0].part.as_str(), b[0].question.as_str()),
        ("G", "not_doing", "q?")
    );
    assert_eq!(parse_open("nothing"), None);
    assert_eq!(parse_lookup(r#"{"answered": false}"#), Ok(None));
    assert_eq!(
        parse_lookup(r#"{"answered": true, "answer": "a", "source": "s", "quote": "q"}"#)
            .unwrap()
            .unwrap()
            .source,
        "s"
    );
    assert!(parse_lookup(r#"{"answered": "maybe"}"#).is_err());
    let r = parse_reading(
        r#"{"meaning": "Change", "lines": ["one", {"text": "two", "why": "w"}, {"text": " "}]}"#,
        &["change"],
    )
    .unwrap();
    assert_eq!(
        r.lines,
        vec![
            Decision {
                text: "one".into(),
                why: String::new()
            },
            Decision {
                text: "two".into(),
                why: "w".into()
            }
        ]
    );
    assert_eq!(
        parse_reading(r#"{"meaning": "confirm"}"#, &["answer", "talk", "unclear"]),
        None,
        "a meaning the question cannot have"
    );
    assert_eq!(parse_reading("they said yes", &["confirm"]), None);
}
