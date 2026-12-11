//! Steps as slices with requirements and checks (V-18): the planner writes the step contract within the agreed brief;
//! the code checks what it can prove (numbered requirements, a check the runner runs, Needs on earlier steps), a model
//! reads layers by meaning and only suggests (a finding must name steps of the plan); a plan with any problem is written
//! again before it is shown, with no count; only a plan with none is kept.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::TurnSetup;
use crate::plan::v2::view;
use rusqlite::params;
use std::sync::{Arc, Mutex};

const MODEL: &str = "test-model";

struct World {
    db: Db,
    plan: i64,
    env: FakeEnv,
    setup: TurnSetup,
}

fn world() -> World {
    let env = FakeEnv::new();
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

/// The brief as the interview leaves it: agreed and written to the plan.
fn agree_brief(w: &World) {
    let brief = db::Brief {
        goal: "A settings page for the shop".into(),
        design: vec![db::Decision {
            text: "PHP under WNMP, no own server".into(),
            why: "the owner tests all site PHP there".into(),
        }],
        not_doing: vec!["No new login system".into()],
        ..Default::default()
    };
    db::plan_set_brief(&w.db, w.plan, &brief).unwrap();
    let state = json!({"goal": brief.goal, "branches": [], "stage": "agreed", "draft": brief, "agreed": ["goal", "design", "constraints", "not_doing", "done_when"]});
    w.db.conn()
        .execute(
            "INSERT INTO v2_interviews (plan_id, request, state, created_at, updated_at) VALUES (?1, ?2, ?3, 1, 1)",
            params![w.plan, "A settings page for the shop", state.to_string()],
        )
        .unwrap();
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

fn models() -> Vec<AgentModel> {
    vec![AgentModel {
        id: MODEL.into(),
        label: String::new(),
        price: None,
    }]
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

/// The naive planner's plan: by layer, all the forms, then all the storage, then all the tests.
const LAYERED: &str = "Here is the plan:\n```tasklist\n- [ ] **1. All the forms**\n  - Goal: every form of the settings page is built.\n    1. the general form exists\n    2. the payment form exists\n  - Done when: file `src/forms/general.php` exists\n  - Model: test-model\n- [ ] **2. All the storage**\n  - Goal: every setting is stored.\n    1. the qc_settings table has a row per setting\n  - Done when: `php vendor/bin/phpunit tests/StorageTest.php` passes with at least 2 tests\n  - Needs: 1\n  - Model: test-model\n- [ ] **3. All the tests**\n  - Goal: the settings page is tested.\n    1. every form has a test\n  - Done when: `php vendor/bin/phpunit tests` passes with at least 6 tests\n  - Needs: 2\n  - Model: test-model\n```";

/// The same work as thin end-to-end slices, each with its numbered requirements and its own checks.
const SLICED: &str = "```tasklist\n- [ ] **1. Save the general settings** (settings page)\n  - Goal: the general form stores its values in qc_settings and shows them after a reload.\n    1. the general form saves its values to qc_settings\n    2. a saved value shows again after a reload\n  - Done when: `php vendor/bin/phpunit tests/GeneralSettingsTest.php` passes with at least 3 tests\n  - Done when: GET http://scratch.test/admin/settings contains \"Saved values\"\n  - Design: the form posts to the settings page itself\n  - Allowed: host scratch.test (read and write)\n  - Edit includes/settings.php\n  - Model: test-model\n- [ ] **2. Save the payment settings**\n  - Goal: the payment form stores its values the same way.\n    1. the payment form saves to qc_settings\n  - Done when: `php vendor/bin/phpunit tests/PaymentSettingsTest.php` passes with at least 2 tests\n  - Done when: eyes: the payment form reads well\n  - Needs: 1\n  - Model: test-model\n- [ ] **2a. Help text for the payment form**\n  - Goal: the payment form explains each field.\n    1. each payment field has one plain help line\n  - Done when: eyes: the help lines are plain\n  - Needs: 2\n  - Model: test-model\n```";

/// The reader: by the plan's meaning (here, the fake knows which plan it was shown).
fn reader(prompt: &str) -> String {
    if prompt.contains("All the forms") {
        r#"{"layers": [
            {"steps": ["1", "2", "3"], "layer": "one layer per kind of part", "why": "no step works until all three are built", "slices": "one step per settings form, with its storage and its test"},
            {"steps": ["9"], "layer": "the help pages", "why": "they come last"}
        ]}"#
        .into()
    } else {
        r#"{"layers": []}"#.into()
    }
}

/// The agents: the planner (`planner(prompt, how many times asked)`) and the reader (None: no answer at all). Every
/// question asked of a model is kept.
fn agents(
    w: &World,
    planner: impl Fn(&str, usize) -> Option<String> + Send + Sync + 'static,
    read: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    let n = Arc::new(Mutex::new(0usize));
    w.env.set_agent(move |call| {
        assert_eq!(
            call.mode, "plan",
            "the planner and the reader are read-only"
        );
        kept.lock().unwrap().push(call.prompt.to_string());
        let result = if call.prompt.starts_with(LAYERS_SYSTEM) {
            read(call.prompt)
        } else if call.prompt.starts_with("Plan the following work") {
            let mut n = n.lock().unwrap();
            *n += 1;
            planner(call.prompt, *n)
        } else {
            panic!("an unexpected question: {}", call.prompt)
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

// ---------------------------------------------------------------------------------------------------------------
// V-18: a plan written by layer is rewritten as slices before it is shown.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn v18_a_plan_written_by_layer_is_rewritten_as_slices_before_it_is_shown() {
    let w = world();
    agree_brief(&w);
    let asked = agents(
        &w,
        |p, _| {
            Some(
                if p.contains("Your plan before was not taken") {
                    SLICED
                } else {
                    LAYERED
                }
                .to_string(),
            )
        },
        |p| Some(reader(p)),
    );
    let steps = write(&iv(&w), w.plan, &models()).unwrap();

    // The layer plan was read by meaning, sent back with the finding named, and written again as slices.
    let asked = asked.lock().unwrap().clone();
    assert_eq!(
        asked.len(),
        4,
        "planner, reader, planner again, reader again: {asked:#?}"
    );
    assert!(
        asked[0].contains("The brief the owner agreed") && asked[0].contains("PHP under WNMP"),
        "{}",
        asked[0]
    );
    assert!(asked[1].starts_with(LAYERS_SYSTEM) && asked[1].contains("All the forms"));
    let again = &asked[2];
    assert!(
        again.contains("Your plan before was not taken") && again.contains("**1. All the forms**"),
        "{again}"
    );
    assert!(
        again.contains("- steps 1, 2, 3 build a layer (one layer per kind of part), not a slice: no step works until all three are built; write them as thin end-to-end slices instead: one step per settings form"),
        "{again}"
    );
    assert!(
        !again.contains("help pages"),
        "a finding naming no step of the plan is not taken: {again}"
    );
    let not_taken = events(&w, NOT_TAKEN_EVENT);
    assert_eq!(not_taken.len(), 1);
    assert!(
        not_taken[0].reason.contains("the plan has no step 9"),
        "{not_taken:?}"
    );
    assert_eq!(events(&w, LAYER_EVENT).len(), 1);
    assert_eq!(events(&w, REWRITE_EVENT).len(), 1);

    // Only the slices were kept: the layer plan never reached the plan's rows or its view.
    let titles: Vec<&str> = steps.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "Save the general settings",
            "Save the payment settings",
            "Help text for the payment form"
        ]
    );
    let shown = view::render(&w.db, w.plan).unwrap();
    assert!(
        !shown.contains("All the forms") && !shown.contains("All the storage"),
        "{shown}"
    );
    assert!(shown.contains("- [ ] **1. Save the general settings** (settings page)\n  - Goal: the general form stores its values in qc_settings and shows them after a reload.\n    1. the general form saves its values to qc_settings\n    2. a saved value shows again after a reload"), "{shown}");
    assert!(
        shown.contains(
            "  - Done when: GET http://scratch.test/admin/settings contains \"Saved values\""
        ),
        "{shown}"
    );
    assert!(
        shown.contains("  - Allowed: host scratch.test (read and write)"),
        "{shown}"
    );
    let written = events(&w, WRITTEN_EVENT);
    assert_eq!(written.len(), 1);
    assert!(written[0].reason.ends_with("1, 2, 2a"), "{written:?}");

    // Each step keeps its contract: numbered requirements, checks the runner runs, design, Needs, Model.
    let s1 = &steps[0];
    assert_eq!(
        s1.requirements,
        vec![
            "the general form saves its values to qc_settings",
            "a saved value shows again after a reload"
        ]
    );
    assert_eq!(s1.design, "the form posts to the settings page itself");
    assert_eq!(s1.details, vec!["- Edit includes/settings.php"]);
    assert_eq!((s1.model.as_str(), s1.status), (MODEL, Status::Open));
    let kinds = |s: &Step| {
        db::checks(&w.db, w.plan, Some(s.id))
            .unwrap()
            .into_iter()
            .map(|c| c.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(s1), vec!["tests", "url"]);
    assert_eq!(
        db::checks(&w.db, w.plan, Some(s1.id)).unwrap()[0].spec["min"],
        3
    );
    assert_eq!(kinds(&steps[1]), vec!["tests", "eyes"]);
    assert_eq!(steps[1].needs, vec!["1"]);
    // A step whose only check is eyes is allowed (section 3) and goes to the review list; a lettered step is a plain step of its own.
    assert_eq!(kinds(&steps[2]), vec!["eyes"]);
    assert_eq!(steps[2].parent_id, None);
    let g = db::grants_for(&w.db, w.plan, Some(s1.id)).unwrap();
    assert_eq!(
        (
            g[0].target_kind.as_str(),
            g[0].target.as_str(),
            g[0].step_id
        ),
        ("words", "host scratch.test (read and write)", Some(s1.id))
    );
}

// ---------------------------------------------------------------------------------------------------------------
// What the code proves.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_code_names_every_step_without_requirements_or_a_runnable_check() {
    let (_, steps) = parse(
        "```tasklist\n- [ ] **1. Form**\n  - Goal: the form saves.\n  - Done when: the page looks right\n- [ ] **2. Storage**\n  - Done when: `cargo test settings`\n  - Needs: 5\n- [ ] **2. Again**\n  - Goal: g\n    1. r\n  - Done when: file `a.txt` exists\n  - Needs: 2\n- [ ] Unnumbered\n  - Goal: g\n    1. r\n  - Done when: `make check`\n  - Needs: 7a\n```",
    );
    let p = problems(&steps);
    let expected = [
        "step 1 has no numbered requirements (lines \"1. ...\", \"2. ...\" under its Goal)",
        "step 1 has no Done when check the runner can run itself (a command in backticks, a test command with at least <n> tests, a URL or a file)",
        "step 1: \"Done when: the page looks right\" names nothing the runner can run",
        "step 2 has no Goal line",
        "step 2 has no numbered requirements (lines \"1. ...\", \"2. ...\" under its Goal)",
        "step 2 needs 5, which is not an earlier step of the plan",
        "step 2 has the number of an earlier step",
        "step 2 needs itself",
        "step \"Unnumbered\" has no number",
        "step \"Unnumbered\" needs 7a, which is not an earlier step of the plan",
    ];
    assert_eq!(p, expected.map(String::from).to_vec());
    assert_eq!(
        problems(&[]),
        vec!["the answer has no steps in a ```tasklist block"]
    );
    assert!(problems(&parse(SLICED).1).is_empty());
}

#[test]
fn every_problem_goes_back_to_the_planner_with_no_count() {
    let w = world();
    agree_brief(&w);
    // Thirty plans, each different and each missing its requirements and runnable checks, then a good one.
    let asked = agents(
        &w,
        |_, n| {
            Some(if n <= 30 {
                format!(
                    "```tasklist\n- [ ] **1. Draft {n}**\n  - Goal: the form saves.\n  - Done when: it works\n```"
                )
            } else {
                SLICED.to_string()
            })
        },
        |_| Some(r#"{"layers": []}"#.into()),
    );
    let steps = write(&iv(&w), w.plan, &models()).unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(events(&w, REWRITE_EVENT).len(), 30);
    let asked = asked.lock().unwrap().clone();
    let last = asked
        .iter()
        .rev()
        .find(|p| p.contains("Your plan before was not taken"))
        .unwrap();
    assert!(last.contains("**1. Draft 30**"), "{last}");
    assert!(
        last.contains("- step 1 has no numbered requirements")
            && last.contains("- step 1: \"Done when: it works\" names nothing the runner can run"),
        "{last}"
    );
    assert!(events(&w, SAME_EVENT).is_empty());
}

#[test]
fn a_large_plan_is_not_cut_by_a_count() {
    let w = world();
    agree_brief(&w);
    let mut plan = String::from("```tasklist\n");
    for i in 1..=40 {
        plan.push_str(&format!("- [ ] **{i}. Slice {i}**\n  - Goal: slice {i} works end to end.\n    1. slice {i} saves and shows\n  - Done when: `cargo test slice_{i}`\n"));
    }
    plan.push_str("```");
    agents(
        &w,
        move |_, _| Some(plan.clone()),
        |_| Some(r#"{"layers": []}"#.into()),
    );
    assert_eq!(write(&iv(&w), w.plan, &models()).unwrap().len(), 40);
}

// ---------------------------------------------------------------------------------------------------------------
// Never guessed, never shown half-checked.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_plan_already_refused_again_is_no_progress_and_nothing_is_kept() {
    let w = world();
    agree_brief(&w);
    agents(&w, |_, _| Some(LAYERED.into()), |p| Some(reader(p)));
    let err = write(&iv(&w), w.plan, &models()).unwrap_err();
    assert!(err.contains("already refused"), "{err}");
    assert!(db::steps(&w.db, w.plan).unwrap().is_empty());
    assert_eq!(events(&w, SAME_EVENT).len(), 1);
    assert_eq!(events(&w, REWRITE_EVENT).len(), 1);
    assert!(events(&w, WRITTEN_EVENT).is_empty());
}

#[test]
fn layers_that_cannot_be_read_are_never_guessed() {
    for read in [
        None,
        Some("the steps look fine to me"),
        Some(r#"{"layers": "none"}"#),
    ] {
        let w = world();
        agree_brief(&w);
        let read = read.map(String::from);
        agents(&w, |_, _| Some(SLICED.into()), move |_| read.clone());
        let err = write(&iv(&w), w.plan, &models()).unwrap_err();
        assert!(
            err.contains("could not be read for slices") && err.contains("nothing is shown"),
            "{err}"
        );
        assert!(
            db::steps(&w.db, w.plan).unwrap().is_empty(),
            "nothing is kept"
        );
        assert!(events(&w, WRITTEN_EVENT).is_empty());
    }
}

#[test]
fn nothing_is_written_before_the_brief_or_over_steps_or_when_the_planner_is_down() {
    let w = world();
    agents(
        &w,
        |_, _| Some(SLICED.into()),
        |_| Some(r#"{"layers": []}"#.into()),
    );
    assert!(
        write(&iv(&w), w.plan, &models())
            .unwrap_err()
            .contains("No brief interview")
    );
    agree_brief(&w);
    let stage = |from: &str, to: &str| {
        let sql = "UPDATE v2_interviews SET state = replace(state, ?2, ?3) WHERE plan_id = ?1";
        w.db.conn()
            .execute(
                sql,
                params![
                    w.plan,
                    format!(r#""stage":"{from}""#),
                    format!(r#""stage":"{to}""#)
                ],
            )
            .unwrap();
    };
    stage("agreed", "agree");
    assert!(
        write(&iv(&w), w.plan, &models())
            .unwrap_err()
            .contains("not agreed yet")
    );
    stage("agree", "agreed");

    agents(&w, |_, _| None, |_| None);
    assert!(
        write(&iv(&w), w.plan, &models())
            .unwrap_err()
            .contains("The planner could not write the steps")
    );
    assert!(db::steps(&w.db, w.plan).unwrap().is_empty());

    agents(
        &w,
        |_, _| Some(SLICED.into()),
        |_| Some(r#"{"layers": []}"#.into()),
    );
    assert_eq!(write(&iv(&w), w.plan, &models()).unwrap().len(), 3);
    assert!(
        write(&iv(&w), w.plan, &models())
            .unwrap_err()
            .contains("plan's chat"),
        "the steps are written once"
    );
    assert_eq!(db::steps(&w.db, w.plan).unwrap().len(), 3);
}

// ---------------------------------------------------------------------------------------------------------------
// The prompt and the answers.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_prompt_asks_for_slices_requirements_and_checks_with_no_count() {
    let p = planner_prompt("A settings page", &models());
    assert!(
        p.starts_with("Plan the following work")
            && p.contains("A settings page")
            && p.contains("Do not change any file")
    );
    assert!(
        p.contains("Thin end-to-end slices")
            && p.contains("never a layer (\"all the forms\", then \"all the storage\")"),
        "{p}"
    );
    assert!(
        p.contains("numbered list of requirements") && p.contains("    1. One requirement"),
        "{p}"
    );
    assert!(
        p.contains("at least one Done when line the runner runs itself"),
        "{p}"
    );
    assert!(
        p.contains("There is no limit on the number of steps") && !p.contains("2 to 15"),
        "{p}"
    );
    assert!(p.contains(MODEL));
}

#[test]
fn checks_and_layer_readings_are_read() {
    assert_eq!(check_of("eyes: the logo looks right").0, "eyes");
    assert_eq!(check_of("Eyes:").0, "words");
    assert_eq!(check_of("`cargo test plan::v2`").0, "tests");
    assert_eq!(check_of("the page looks right").0, "words");
    let l = parse_layers(r#"{"layers": [{"steps": [1, "2a", ""], "layer": "forms", "why": "w"}]}"#)
        .unwrap();
    assert_eq!(
        l,
        vec![Layer {
            steps: vec!["1".into(), "2a".into()],
            layer: "forms".into(),
            why: "w".into(),
            slices: String::new()
        }]
    );
    assert_eq!(parse_layers(r#"{"layers": []}"#), Some(vec![]));
    assert_eq!(parse_layers(r#"{"slices": true}"#), None);
    assert_eq!(parse_layers("all good"), None);
}
