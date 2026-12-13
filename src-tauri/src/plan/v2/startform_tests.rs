//! The start form (V-1, V-13): the check before the run proposes structured grants, logins, secret names and checks
//! (the code takes only what it can: the gate reads every grant, known secrets and steps with checks are not asked);
//! the owner signs one form once; every answer is a row, a secret only in the credential store; nothing in it is asked
//! again, and a proposed form holds the run until it is signed.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::{Controls, TurnSetup};
use crate::plan::v2::db::NewStep;
use crate::plan::v2::run::{RunConfig, run_plan};
use crate::plan::v2::tools::RunTools;
use std::sync::{Arc, Mutex};

const MODEL: &str = "test-model";
const SECRET: &str = "sk_test_value_never_kept";
const PASSWORD: &str = "pw-never-kept-9";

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
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Theme release")
        .unwrap()
        .id;
    let brief = db::Brief {
        goal: "Ship the new theme to the test site".into(),
        ..Default::default()
    };
    db::plan_set_brief(&db, plan, &brief).unwrap();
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

fn step(w: &World, number: &str, title: &str, goal: &str) -> Step {
    db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: title.into(),
            goal: goal.into(),
            ..Default::default()
        },
    )
    .unwrap()
}

/// The plan as the planner left it: step 1 with an Allowed line (words, waiting for the form), step 2 that deploys,
/// step 3 imported with a check no runner can run.
fn plan(w: &World) -> (Step, Step, Step) {
    let s1 = step(
        w,
        "1",
        "Restart the site's PHP",
        "php-fpm picks up the new settings",
    );
    db::check_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "file",
        &json!({"path": "1.txt", "exists": true}),
    )
    .unwrap();
    db::grant_add(
        &w.db,
        w.plan,
        &NewGrant {
            step_id: Some(s1.id),
            target_kind: "words",
            target: "restart php-fpm on basevm376",
            action: "",
            granted_by: slices::PROPOSED_BY,
            why: "Allowed line the planner proposed",
        },
    )
    .unwrap();
    let s2 = step(
        w,
        "2",
        "Deploy the theme",
        "the theme is on basevm376 and the admin settings page shows it",
    );
    db::check_add(
        &w.db,
        w.plan,
        Some(s2.id),
        "command",
        &json!({"text": "`npm run build`", "command": "npm run build"}),
    )
    .unwrap();
    let s3 = step(
        w,
        "3",
        "Settings page reads well",
        "the settings page explains every field",
    );
    db::check_add(
        &w.db,
        w.plan,
        Some(s3.id),
        "words",
        &json!({"text": "the page looks right"}),
    )
    .unwrap();
    (s1, s2, s3)
}

fn known(w: &World) -> Known {
    Known {
        root: w.root.clone(),
        secrets: vec!["DB_PASSWORD".into()],
        memory: vec!["The test site is scratch.test".into()],
    }
}

const ANSWER: &str = r#"Here is what the run needs:
```json
{"grants": [
  {"step": "1", "kind": "service", "target": "php-fpm", "host": "basevm376", "action": "restart", "why": "the new settings"},
  {"step": "2", "kind": "path", "target": "/var/www/site", "host": "basevm376", "action": "write", "why": "the theme is deployed there"},
  {"step": "2", "kind": "path", "target": "src/theme", "action": "write", "why": "inside the project"},
  {"step": "2", "kind": "repo", "target": "origin", "action": "rewrite", "why": "a clean history"},
  {"step": "9", "kind": "host", "target": "othervm", "action": "write", "why": "no such step"},
  {"step": "2", "kind": "spaceship", "target": "x", "action": "write", "why": "no such kind"}
],
"logins": [{"name": "shop_admin", "site": "scratch.test admin", "what": "the test admin login", "steps": ["2"], "why": "to see the settings page"}],
"secrets": [
  {"name": "STRIPE_TEST_KEY", "what": "the payment test key", "example": "sk_test_123", "steps": ["2"], "why": "payments in test mode"},
  {"name": "DB_PASSWORD", "what": "the database password", "steps": []},
  {"name": "bad name!", "what": "x"}
],
"checks": [
  {"step": "3", "check": "`npm test` passes with at least 4 tests", "why": "the page's own tests"},
  {"step": "1", "check": "`true`", "why": "step 1 has one"},
  {"step": "3", "check": "it looks right", "why": "nothing to run"}
]}
```"#;

/// The plan agent: answers `answer` (None: the model is down); every question is kept.
fn planner(w: &World, answer: Option<&'static str>) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    w.env.set_agent(move |call| {
        assert_eq!(
            call.mode, "plan",
            "the start form's plan agent is read-only"
        );
        kept.lock().unwrap().push(call.prompt.to_string());
        match answer {
            Some(a) => AgentReply {
                result: Some(a.into()),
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

fn item<'a>(f: &'a Form, kind: &str, words: &str) -> &'a Item {
    f.items
        .iter()
        .find(|i| i.kind == kind && i.words.contains(words))
        .unwrap_or_else(|| panic!("no {kind} item \"{words}\": {:#?}", f.items))
}

fn yes(i: &Item) -> Answer {
    Answer {
        id: i.id,
        answer: "yes".into(),
        values: BTreeMap::new(),
        mode: None,
    }
}

fn no(i: &Item) -> Answer {
    Answer {
        id: i.id,
        answer: "no".into(),
        values: BTreeMap::new(),
        mode: None,
    }
}

fn given(i: &Item, values: &[(&str, &str)]) -> Answer {
    Answer {
        id: i.id,
        answer: "given".into(),
        values: values
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        mode: None,
    }
}

fn skip(i: &Item) -> Answer {
    Answer {
        id: i.id,
        answer: "skip".into(),
        values: BTreeMap::new(),
        mode: None,
    }
}

type Store = Arc<Mutex<Vec<(String, String, String)>>>;

fn store() -> (Store, impl Fn(&str, &str, &str) -> Result<(), String>) {
    let kept: Store = Arc::new(Mutex::new(Vec::new()));
    let k = kept.clone();
    (kept, move |p: &str, n: &str, v: &str| {
        k.lock().unwrap().push((p.into(), n.into(), v.into()));
        Ok(())
    })
}

/// Every text the database keeps, to prove a secret's value is nowhere in it.
fn all_text(db: &Db) -> String {
    let c = db.conn();
    let mut out = String::new();
    for (table, cols) in [
        ("v2_grants", "target || ' ' || why"),
        ("v2_facts", "text"),
        ("v2_timeline", "reason || ' ' || data"),
        ("v2_start_items", "body || ' ' || why || ' ' || answer"),
        ("v2_checks", "spec"),
    ] {
        let mut st = c.prepare(&format!("SELECT {cols} FROM {table}")).unwrap();
        for r in st.query_map([], |r| r.get::<_, String>(0)).unwrap() {
            out.push_str(&r.unwrap());
            out.push('\n');
        }
    }
    out
}

#[test]
fn the_plan_agent_reads_the_brief_every_open_step_and_what_is_known() {
    let w = world();
    plan(&w);
    let asked = planner(&w, Some(ANSWER));
    propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    let p = &asked[0];
    assert!(p.starts_with(SYSTEM), "{p}");
    for want in [
        "Goal: Ship the new theme to the test site",
        "- 1. Restart the site's PHP",
        "  Allowed: restart php-fpm on basevm376",
        "- 2. Deploy the theme",
        "- 3. Settings page reads well",
        "Steps with no check the runner can run (propose one real check each): 3.",
        "already has (names only; never asked again): DB_PASSWORD.",
        "The test site is scratch.test",
    ] {
        assert!(p.contains(want), "{want} not in:\n{p}");
    }
}

/// The proposals: structured grants read by the gate first, logins, secret names and checks; nothing is a grant yet.
#[test]
fn proposes_structured_grants_logins_secrets_and_checks_and_grants_nothing_yet() {
    let w = world();
    let (s1, s2, s3) = plan(&w);
    planner(&w, Some(ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    assert_eq!(f.status, "proposed");

    // The step's Allowed line, read by code, and the plan agent's same grant are one item.
    let restart = item(&f, "grant", "restart service php-fpm on basevm376");
    assert_eq!(
        (
            restart.source.as_str(),
            restart.step.as_str(),
            restart.steps.clone()
        ),
        ("allowed", "1", vec!["1".to_string()])
    );
    assert_eq!(
        f.items
            .iter()
            .filter(|i| i.words.contains("php-fpm"))
            .count(),
        1,
        "{:#?}",
        f.items
    );
    let deploy = item(&f, "grant", "write path /var/www/site on basevm376");
    assert_eq!(
        (
            deploy.step.as_str(),
            deploy.body["target_kind"].as_str(),
            deploy.body["host"].as_str()
        ),
        ("2", Some("path"), Some("basevm376"))
    );
    // What no grant can open is shown, never asked.
    let never = item(&f, "never", "rewrite repo origin");
    assert!(
        never.words.contains("never during a run"),
        "{}",
        never.words
    );
    // Inside the project: always allowed, not asked.
    assert!(
        !f.items.iter().any(|i| i.words.contains("src/theme")),
        "{:#?}",
        f.items
    );
    assert!(
        events(&w, ALLOWED_EVENT)
            .iter()
            .any(|e| e.reason.contains("src/theme"))
    );
    // A login: its user and password names; a secret by name; the one the project has is not asked.
    let login = item(&f, "login", "scratch.test admin");
    assert_eq!(
        login.secrets,
        vec![
            "SHOP_ADMIN_USER".to_string(),
            "SHOP_ADMIN_PASSWORD".to_string()
        ]
    );
    let secret = item(&f, "secret", "STRIPE_TEST_KEY");
    assert_eq!(
        (secret.secrets.clone(), secret.step_id),
        (vec!["STRIPE_TEST_KEY".to_string()], Some(s2.id))
    );
    assert!(
        !f.items
            .iter()
            .any(|i| i.secrets.contains(&"DB_PASSWORD".to_string()))
    );
    assert_eq!(events(&w, KNOWN_EVENT).len(), 1);
    // A real check for the step that had none; not for a step with one, not one the runner cannot run.
    let check = item(
        &f,
        "check",
        "step 3: Done when `npm test` passes with at least 4 tests",
    );
    assert_eq!(
        (check.step_id, check.body["check_kind"].as_str()),
        (Some(s3.id), Some("tests"))
    );
    assert_eq!(f.items.iter().filter(|i| i.kind == "check").count(), 1);
    // Each proposal the code did not take is named with why, in the timeline.
    let not_taken: Vec<String> = events(&w, NOT_TAKEN_EVENT)
        .into_iter()
        .map(|e| e.reason)
        .collect();
    for why in [
        "the plan has no open step 9",
        "its kind is none the gate knows",
        "cannot be kept as a secret",
        "step 1 has a check already",
        "names nothing the runner can run",
    ] {
        assert!(
            not_taken.iter().any(|r| r.contains(why)),
            "{why}: {not_taken:#?}"
        );
    }
    assert_eq!(events(&w, PROPOSED_EVENT).len(), 1);

    // The form shows each step's parts.
    let v3 = f.steps.iter().find(|s| s.number == "3").unwrap();
    assert!(!v3.runnable);
    assert_eq!(
        f.steps.iter().find(|s| s.number == "1").unwrap().allowed,
        vec!["restart php-fpm on basevm376".to_string()]
    );

    // Nothing is a grant before the owner signs: the planner's Allowed line is not read as one by the gate.
    let structured: Vec<Grant> = db::grants_for(&w.db, w.plan, Some(s1.id))
        .unwrap()
        .into_iter()
        .filter(|g| g.target_kind != "words")
        .collect();
    assert!(structured.is_empty(), "{structured:?}");
    let mut gate =
        Gate::for_step(&w.db, w.plan, Some(s1.id), &w.root, &w.root.join("PLAN.md")).unwrap();
    assert!(matches!(
        gate.command("ssh basevm376 'systemctl restart php-fpm'", None),
        Decision::Need(_)
    ));
    assert!(
        db::checks(&w.db, w.plan, Some(s3.id))
            .unwrap()
            .iter()
            .all(|c| c.kind == "words")
    );

    // Proposed again before signing: the form is replaced, not added to.
    let again = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    assert_eq!(again.items.len(), f.items.len());
}

#[test]
fn an_answer_that_cannot_be_read_or_no_model_keeps_nothing() {
    let w = world();
    plan(&w);
    planner(
        &w,
        Some("I think the run needs a few things, mostly access to the server."),
    );
    let err = propose(&iv(&w), w.plan, &known(&w)).unwrap_err();
    assert!(err.contains("could not be read"), "{err}");
    assert!(form(&w.db, w.plan).unwrap().is_none());
    planner(&w, None);
    let err = propose(&iv(&w), w.plan, &known(&w)).unwrap_err();
    assert!(err.contains("nothing was kept"), "{err}");
    assert!(form(&w.db, w.plan).unwrap().is_none());
    assert_eq!(events(&w, UNREADABLE_EVENT).len(), 2);

    // A form proposed before stays as it was when a later answer cannot be read.
    planner(&w, Some(ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    planner(&w, Some("no JSON here"));
    assert!(propose(&iv(&w), w.plan, &known(&w)).is_err());
    assert_eq!(form(&w.db, w.plan).unwrap().unwrap().items, f.items);
}

/// V-1 and the signature: every item answered or nothing is written; every answer a row; the secret only in the
/// credential store; signed once.
#[test]
fn v1_signed_once_every_answer_is_a_row_and_a_secret_only_in_the_store() {
    let w = world();
    let (s1, _s2, s3) = plan(&w);
    planner(&w, Some(ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let (restart, deploy) = (
        item(&f, "grant", "php-fpm"),
        item(&f, "grant", "/var/www/site"),
    );
    let (login, secret, check) = (
        item(&f, "login", "admin"),
        item(&f, "secret", "STRIPE"),
        item(&f, "check", "npm test"),
    );
    let (kept, put) = store();

    // An item with no answer, or a given login with a part left empty: nothing is written.
    let err = sign(
        &w.db,
        w.plan,
        &[yes(restart), no(deploy), skip(login), yes(check)],
        &put,
    )
    .unwrap_err();
    assert!(
        err.contains("STRIPE_TEST_KEY")
            && err.contains("has no answer")
            && err.contains("nothing was written"),
        "{err}"
    );
    let err = sign(
        &w.db,
        w.plan,
        &[
            yes(restart),
            no(deploy),
            given(login, &[("SHOP_ADMIN_USER", "tester")]),
            given(secret, &[("STRIPE_TEST_KEY", SECRET)]),
            yes(check),
        ],
        &put,
    )
    .unwrap_err();
    assert!(err.contains("enter SHOP_ADMIN_PASSWORD"), "{err}");
    let err = sign(
        &w.db,
        w.plan,
        &[Answer {
            id: restart.id,
            answer: "maybe".into(),
            values: BTreeMap::new(),
            mode: None,
        }],
        &put,
    )
    .unwrap_err();
    assert!(err.contains("yes or no"), "{err}");
    assert!(kept.lock().unwrap().is_empty());
    assert!(!signed(&w.db, w.plan).unwrap());
    assert!(db::grants_for(&w.db, w.plan, None).unwrap().is_empty());

    let answers = [
        yes(restart),
        no(deploy),
        given(
            login,
            &[
                ("SHOP_ADMIN_USER", "tester"),
                ("SHOP_ADMIN_PASSWORD", PASSWORD),
            ],
        ),
        given(secret, &[("STRIPE_TEST_KEY", SECRET)]),
        yes(check),
    ];
    let signed_form = sign(&w.db, w.plan, &answers, &put).unwrap();
    assert_eq!(signed_form.status, "signed");
    assert!(signed_form.signed_at.is_some());
    assert_eq!(item(&signed_form, "grant", "php-fpm").answer, "yes");
    assert_eq!(item(&signed_form, "grant", "/var/www/site").answer, "no");

    // The grant is a row for the whole plan (its whole kind), by the owner; the gate reads exactly it (V-1).
    let g = db::grants_for(&w.db, w.plan, None).unwrap();
    assert_eq!(g.len(), 1, "{g:?}");
    assert_eq!(
        (
            g[0].target_kind.as_str(),
            g[0].target.as_str(),
            g[0].action.as_str(),
            g[0].granted_by.as_str(),
            g[0].step_id
        ),
        ("service", "php-fpm on basevm376", "restart", "owner", None)
    );
    let mut gate =
        Gate::for_step(&w.db, w.plan, Some(s1.id), &w.root, &w.root.join("PLAN.md")).unwrap();
    assert!(
        gate.command("ssh basevm376 'systemctl restart php-fpm'", None)
            .allowed()
    );
    assert!(
        gate.command("ssh basevm376 'sudo systemctl reload php8.3-fpm'", None)
            .allowed(),
        "the whole kind"
    );
    let mut gate3 =
        Gate::for_step(&w.db, w.plan, Some(s3.id), &w.root, &w.root.join("PLAN.md")).unwrap();
    assert!(
        gate3
            .command("ssh basevm376 'systemctl restart php-fpm'", None)
            .allowed(),
        "for the whole plan"
    );
    assert!(
        !gate
            .command("rsync -az theme/ basevm376:/var/www/site/theme/", None)
            .allowed(),
        "said no"
    );

    // The check is a row of its step.
    assert!(
        db::checks(&w.db, w.plan, Some(s3.id))
            .unwrap()
            .iter()
            .any(|c| c.kind == "tests" && c.spec["command"] == "npm test" && c.spec["min"] == 4)
    );

    // The secrets went to the credential store only; their names are facts; their values are nowhere else.
    let kept = kept.lock().unwrap().clone();
    assert_eq!(
        kept,
        vec![
            (
                "p1".to_string(),
                "SHOP_ADMIN_USER".to_string(),
                "tester".to_string()
            ),
            ("p1".into(), "SHOP_ADMIN_PASSWORD".into(), PASSWORD.into()),
            ("p1".into(), "STRIPE_TEST_KEY".into(), SECRET.into()),
        ]
    );
    let refs: Vec<String> = db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .filter(|f| f.kind == "secret-ref")
        .map(|f| f.text)
        .collect();
    assert_eq!(refs.len(), 3, "{refs:?}");
    assert!(
        refs.iter()
            .any(|r| r.starts_with("STRIPE_TEST_KEY: the payment test key")),
        "{refs:?}"
    );
    let text = all_text(&w.db);
    assert!(
        !text.contains(SECRET) && !text.contains(PASSWORD),
        "a secret's value reached the database"
    );

    // The timeline says what the owner signed.
    let s = events(&w, SIGNED_EVENT);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].actor, "owner");
    for want in [
        "granted: restart service php-fpm on basevm376 (form item #",
        "restart service php-fpm on basevm376",
        "said no to: write path /var/www/site on basevm376",
        "given: SHOP_ADMIN_USER, SHOP_ADMIN_PASSWORD, STRIPE_TEST_KEY",
        "checks added",
    ] {
        assert!(s[0].reason.contains(want), "{want}: {}", s[0].reason);
    }

    // Signed once: not again, and not proposed again.
    let (_, put2) = store();
    assert!(
        sign(&w.db, w.plan, &answers, &put2)
            .unwrap_err()
            .contains("signed already")
    );
    assert!(
        prompt(&w.db, w.plan, &known(&w))
            .unwrap_err()
            .contains("nothing in it is asked again")
    );
    assert!(take(&w.db, w.plan, &known(&w), ANSWER).is_err());
    assert_eq!(db::grants_for(&w.db, w.plan, None).unwrap().len(), 1);
}

#[test]
fn a_secret_that_cannot_be_kept_signs_nothing() {
    let w = world();
    plan(&w);
    planner(&w, Some(ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let answers: Vec<Answer> = f
        .items
        .iter()
        .filter(|i| i.kind != "never")
        .map(|i| match i.kind.as_str() {
            "secret" => given(i, &[("STRIPE_TEST_KEY", SECRET)]),
            "login" => skip(i),
            _ => yes(i),
        })
        .collect();
    let err = sign(&w.db, w.plan, &answers, &|_, _, _| {
        Err("the store is locked".into())
    })
    .unwrap_err();
    assert!(
        err.contains("could not be kept") && err.contains("not signed"),
        "{err}"
    );
    assert!(!signed(&w.db, w.plan).unwrap());
    assert!(db::grants_for(&w.db, w.plan, None).unwrap().is_empty());
}

fn tools(w: &World, s: &Step) -> RunTools {
    RunTools::new(w.db.clone(), &w.root, "run-form-1", s.id, "session-form-1").unwrap()
}

fn blockers(w: &World) -> Vec<db::Blocker> {
    db::blockers_open(&w.db, w.plan).unwrap()
}

/// V-13: what the form answered is never asked again; only something truly new is.
#[test]
fn v13_nothing_in_the_form_is_asked_again() {
    let w = world();
    let (_s1, s2, _s3) = plan(&w);
    planner(&w, Some(ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let answers = [
        yes(item(&f, "grant", "php-fpm")),
        no(item(&f, "grant", "/var/www/site")),
        skip(item(&f, "login", "admin")),
        given(item(&f, "secret", "STRIPE"), &[("STRIPE_TEST_KEY", SECRET)]),
        yes(item(&f, "check", "npm test")),
    ];
    let (_, put) = store();
    sign(&w.db, w.plan, &answers, &put).unwrap();
    let t = tools(&w, &s2);

    // Granted: the same kind goes ahead with no question.
    let r = t.run_tool("grant_request", &json!({"kind": "service", "target": "php-fpm", "host": "basevm376", "action": "restart", "why": "reload the settings"})).unwrap();
    assert!(r.contains("Already allowed"), "{r}");
    // Said no to: a folder under it is answered from the form, again and again, never an Inbox question.
    for _ in 0..3 {
        let err = t
            .run_tool("grant_request", &json!({"kind": "path", "target": "/var/www/site/theme", "host": "basevm376", "action": "write", "why": "deploy"}))
            .unwrap_err();
        assert!(
            err.contains("said no to write path /var/www/site on basevm376 in the start form"),
            "{err}"
        );
    }
    let err = t
        .run_tool("step_blocked", &json!({"kind": "grant", "need": "deploy the theme", "tried": "rsync", "target_kind": "path", "target": "/var/www/site", "host": "basevm376", "action": "write"}))
        .unwrap_err();
    assert!(err.contains("not asked again"), "{err}");
    // A secret given, and a login skipped: answered from the form.
    let err = t
        .run_tool(
            "step_blocked",
            &json!({"kind": "secret", "need": "the payment test key", "name": "STRIPE_TEST_KEY"}),
        )
        .unwrap_err();
    assert!(
        err.contains("was given in the start form") && err.contains("$STRIPE_TEST_KEY"),
        "{err}"
    );
    let err = t
        .run_tool(
            "step_blocked",
            &json!({"kind": "secret", "need": "the admin password", "name": "SHOP_ADMIN_PASSWORD"}),
        )
        .unwrap_err();
    assert!(
        err.contains("chose not to give SHOP_ADMIN_PASSWORD"),
        "{err}"
    );
    assert!(
        blockers(&w).is_empty(),
        "nothing the form answered is asked: {:?}",
        blockers(&w)
    );
    assert_eq!(events(&w, ANSWERED_BEFORE_EVENT).len(), 6);

    // Something truly new (a host the plan never named) is asked once, in the Inbox.
    let r = t.run_tool("grant_request", &json!({"kind": "path", "target": "/srv/app", "host": "othervm", "action": "write", "why": "a new server"})).unwrap();
    assert!(r.contains("Asked once"), "{r}");
    assert_eq!(blockers(&w).len(), 1);
}

#[test]
fn an_unsigned_form_holds_the_run_and_a_signed_one_lets_it_go() {
    let w = world();
    let s = step(&w, "1", "Write the file", "write 1.txt");
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": "1.txt", "exists": true}),
    )
    .unwrap();
    planner(
        &w,
        Some(r#"{"grants": [], "logins": [], "secrets": [], "checks": []}"#),
    );
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    assert!(f.items.is_empty());
    assert!(waits(&w.db, w.plan).unwrap().is_some());

    let worked = Arc::new(Mutex::new(0usize));
    let (db, root, n, plan) = (w.db.clone(), w.root.clone(), worked.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply { cost: Some(0.0), ..Default::default() };
        }
        *n.lock().unwrap() += 1;
        let step = db::steps(&db, plan).unwrap().into_iter().find(|s| s.status == Status::Working).unwrap();
        std::fs::write(root.join("1.txt"), "done").unwrap();
        let t = RunTools::new(db.clone(), &root, "run-form-go", step.id, call.session_id).unwrap();
        let _ = t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}));
        AgentReply::default()
    });
    let run = |id: &str| {
        let cfg = RunConfig::new(
            &w.root,
            &w.root.join("jagnar.db"),
            Path::new("/bin/jagnar"),
            id,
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
    };
    let r = run("run-form-wait");
    assert_eq!(r.status, "waiting");
    assert!(
        r.message.contains("start form is not signed"),
        "{}",
        r.message
    );
    assert_eq!(*worked.lock().unwrap(), 0, "no step was worked");
    assert_eq!(events(&w, WAITS_EVENT).len(), 1);
    assert!(events(&w, "run_started").is_empty());
    let key = crate::plan::v2::run::start_form_key(w.plan);
    let told = crate::plan::env::RunEnv::inbox_by_key(&w.env, &key)
        .unwrap()
        .expect("the owner hears the run waits");
    assert_eq!(told.kind_of, "problem");
    assert!(
        told.title.contains("needs its start form"),
        "{}",
        told.title
    );

    let (_, put) = store();
    sign(&w.db, w.plan, &[], &put).unwrap();
    assert!(waits(&w.db, w.plan).unwrap().is_none());
    let r = run("run-form-go");
    assert_eq!(r.done, vec!["1".to_string()], "{r:?}");
    assert!(
        crate::plan::env::RunEnv::inbox_by_key(&w.env, &key)
            .unwrap()
            .is_none(),
        "signed: the alert went"
    );
}

/// Step 64 (owner on Windows 2026-12-10: the start form asked about a PHP server and stopping its own processes): what
/// the run does by itself is never put to the owner; a real service restart still is.
#[test]
fn the_form_never_asks_about_the_runs_own_test_servers_or_processes() {
    let w = world();
    plan(&w);
    planner(
        &w,
        Some(
            r#"{"grants": [
                {"step": "1", "kind": "process", "target": "php -S 127.0.0.1:8765", "action": "run", "why": "a test server for the check"},
                {"step": "1", "kind": "process", "target": "php", "action": "stop", "why": "stop the built-in server the step started"},
                {"step": "1", "kind": "url", "target": "http://localhost:8765/login.php", "action": "write", "why": "post the login form to the test server"},
                {"step": "1", "kind": "service", "target": "nginx", "action": "restart", "why": "the new site config"}
            ], "logins": [], "secrets": [], "checks": []}"#,
        ),
    );
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();

    let grants: Vec<&str> = f
        .items
        .iter()
        .filter(|i| i.kind == "grant")
        .map(|i| i.words.as_str())
        .collect();
    assert!(
        !grants
            .iter()
            .any(|g| g.contains("8765") || g.contains("stop process") || g.contains("localhost")),
        "{grants:#?}"
    );
    assert!(grants.iter().any(|g| g.contains("nginx")), "{grants:#?}");
    let not_taken = events(&w, NOT_TAKEN_EVENT);
    assert_eq!(
        not_taken
            .iter()
            .filter(|e| e.reason.contains("the run does this itself"))
            .count(),
        3,
        "{not_taken:#?}"
    );
}

/// Step 65 (owner on Windows 2026-12-10: the form asked to type the theme's SMS key that the project already held): a
/// value the project holds is an answer to pick, "Use the one found in <file>"; a file outside the project is not.
#[test]
fn a_value_the_project_already_holds_is_offered_as_the_found_one() {
    let w = world();
    plan(&w);
    std::fs::create_dir_all(w.root.join("theme")).unwrap();
    std::fs::write(
        w.root.join("theme/config.php"),
        "<?php define('SMS_KEY', 'x');\n",
    )
    .unwrap();
    planner(
        &w,
        Some(
            r#"{"grants": [], "logins": [], "checks": [], "secrets": [
                {"name": "SMS_KEY", "what": "the SMS gateway key", "steps": ["1"], "why": "step 1 sends the login code by SMS", "found_in": "theme/config.php"},
                {"name": "MAIL_KEY", "what": "the mail key", "steps": ["1"], "why": "step 1 mails the code", "found_in": "../outside.php"}
            ]}"#,
        ),
    );
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let sms = item(&f, "secret", "SMS_KEY");
    assert_eq!(sms.body["found_in"], json!("theme/config.php"));
    let mail = item(&f, "secret", "MAIL_KEY");
    assert_eq!(mail.body["found_in"], json!(""), "outside the project");

    let (kept, put) = store();
    // "found" is no answer for an item without a found file.
    let err = sign(
        &w.db,
        w.plan,
        &[
            Answer {
                id: sms.id,
                answer: "found".into(),
                ..Default::default()
            },
            Answer {
                id: mail.id,
                answer: "found".into(),
                ..Default::default()
            },
        ],
        &put,
    )
    .err()
    .unwrap();
    assert!(err.contains("MAIL_KEY"), "{err}");
    let answers: Vec<Answer> = f
        .items
        .iter()
        .filter(|i| i.kind != "never")
        .map(|i| Answer {
            id: i.id,
            answer: if i.id == sms.id {
                "found"
            } else if i.id == mail.id {
                "skip"
            } else {
                "no"
            }
            .into(),
            ..Default::default()
        })
        .collect();
    sign(&w.db, w.plan, &answers, &put).unwrap();
    assert!(
        kept.lock().unwrap().is_empty(),
        "nothing typed, nothing stored"
    );
    let told = secret_answered(&w.db, w.plan, "SMS_KEY").unwrap().unwrap();
    assert!(told.contains("already holds in theme/config.php"), "{told}");
    let signed = events(&w, SIGNED_EVENT);
    assert!(
        signed[0].reason.contains("the project's own: SMS_KEY"),
        "{}",
        signed[0].reason
    );
}

// --- step 66: the chat on the start form -----------------------------------------------------------------------------

/// The plan agent in the chat: answers `replies` in turn; every question is kept.
fn chat_agent(w: &World, replies: Vec<String>) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    let left = Arc::new(Mutex::new(std::collections::VecDeque::from(replies)));
    w.env.set_agent(move |call| {
        assert_eq!(call.mode, "plan", "the chat's plan agent is read-only");
        kept.lock().unwrap().push(call.prompt.to_string());
        AgentReply {
            result: Some(
                left.lock()
                    .unwrap()
                    .pop_front()
                    .expect("one reply per message"),
            ),
            ..Default::default()
        }
    });
    asked
}

fn proposed(w: &World) -> Form {
    planner(w, Some(ANSWER));
    propose(&iv(w), w.plan, &known(w)).unwrap()
}

/// The owner talks about the form; the agent proposes a reword, a drop and an add; nothing shows in the form until
/// the owner agrees in the chat. A message that is neither yes nor no keeps them held and the agent asks again. The
/// owner's words are judged by the model (its "agreed"), in any language.
#[test]
fn a_change_from_the_chat_shows_in_the_form_only_after_the_owners_yes() {
    let w = world();
    plan(&w);
    let f = proposed(&w);
    let deploy = item(&f, "grant", "/var/www/site").clone();
    let check = item(&f, "check", "npm test").clone();
    let first = json!({
        "reply": "The deploy grant reads better as the site folder; the step 3 check is covered by step 2's build; step 2 also mails the order, so it needs the mail key. Shall I change these?",
        "agreed": "none",
        "changes": [
            {"op": "reword", "id": deploy.id, "words": "write the theme into the test site's folder on basevm376", "why": ""},
            {"op": "drop", "id": check.id},
            {"op": "add", "item": "secret", "name": "MAIL_KEY", "what": "the mail service key", "steps": ["2"], "why": "step 2 mails the order"},
            {"op": "drop", "id": 99999}
        ]
    });
    let unclear = json!({"reply": "Do you want these three changes in the form, or not?", "agreed": "unclear", "changes": []});
    let agreed = json!({"reply": "Done.", "agreed": "yes", "changes": []});
    let asked = chat_agent(
        &w,
        vec![first.to_string(), unclear.to_string(), agreed.to_string()],
    );

    let said =
        "The deploy item is hard to read; is the step 3 check needed? Step 2 mails the order too.";
    let f1 = chat(&iv(&w), w.plan, &known(&w), said).unwrap();
    assert_eq!(f1.items, f.items, "nothing changes before the owner's yes");
    assert_eq!(f1.held.len(), 3, "{:#?}", f1.held);
    assert!(f1.held[0].starts_with("reword \""), "{:#?}", f1.held);
    assert!(f1.held[1].starts_with("drop \"step 3"), "{:#?}", f1.held);
    assert_eq!(f1.held[2], "add a secret: MAIL_KEY");
    assert_eq!(f1.chat.len(), 2);
    assert_eq!(f1.chat[0].who, "owner");
    assert_eq!(f1.chat[0].words, said);
    assert_eq!(f1.chat[1].who, "agent");
    assert!(
        f1.chat[1]
            .words
            .contains("Not taken: drop: the form has no item 99999"),
        "{}",
        f1.chat[1].words
    );

    // Neither yes nor no: still held, asked again.
    let f2 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "Hmm, what was the mail key for again?",
    )
    .unwrap();
    assert_eq!(f2.items, f.items);
    assert_eq!(f2.held, f1.held);
    assert!(f2.chat[3].words.contains("or not?"));

    // Yes, in the owner's own language: the model judged it; the changes are made.
    let f3 = chat(&iv(&w), w.plan, &known(&w), "ja, mach das so").unwrap();
    assert!(f3.held.is_empty());
    let reworded = f3.items.iter().find(|i| i.id == deploy.id).unwrap();
    assert_eq!(
        reworded.words,
        "write the theme into the test site's folder on basevm376"
    );
    assert_eq!(reworded.why, deploy.why, "an empty why keeps the old one");
    assert!(
        !f3.items.iter().any(|i| i.kind == "check"),
        "dropped: {:#?}",
        f3.items
    );
    let mail = item(&f3, "secret", "MAIL_KEY");
    assert_eq!(mail.secrets, vec!["MAIL_KEY".to_string()]);
    assert_eq!(mail.steps, vec!["2".to_string()]);
    assert_eq!(events(&w, CHANGED_EVENT).len(), 1);
    assert!(
        f3.chat[5].words.contains("Changed in the form:"),
        "{}",
        f3.chat[5].words
    );

    // What the agent read: the form with its ids, the chat so far, the held changes and the owner's message.
    let asked = asked.lock().unwrap().clone();
    assert!(asked[0].starts_with(CHAT_SYSTEM));
    assert!(
        asked[0].contains(&format!("- item {} (check, step 3)", check.id)),
        "{}",
        asked[0]
    );
    assert!(asked[0].contains("No changes wait for the owner's yes."));
    assert!(
        asked[2].contains("Owner: Hmm, what was the mail key for again?"),
        "{}",
        asked[2]
    );
    assert!(
        asked[2].contains("- add a secret: MAIL_KEY"),
        "{}",
        asked[2]
    );
    assert!(
        asked[2].ends_with("The owner now says: ja, mach das so"),
        "{}",
        asked[2]
    );

    // The changed form signs as any other; a signed form has no chat.
    let (_, put) = store();
    let answers: Vec<Answer> = f3
        .items
        .iter()
        .filter(|i| i.kind != "never")
        .map(|i| {
            if matches!(i.kind.as_str(), "login" | "secret") {
                skip(i)
            } else {
                no(i)
            }
        })
        .collect();
    sign(&w.db, w.plan, &answers, &put).unwrap();
    assert!(chat_prompt(&w.db, w.plan, &known(&w), "one more thing", &[]).is_err());
}

/// A no drops the held changes; changed answers (the picked one, the file that holds a value) show after a yes; an
/// answer that cannot be read changes nothing; reading the plan again starts a new chat.
#[test]
fn a_no_drops_the_held_changes_and_changed_answers_show_after_a_yes() {
    let w = world();
    plan(&w);
    std::fs::write(
        w.root.join("keys.php"),
        "<?php define('STRIPE_TEST_KEY', 'x');\n",
    )
    .unwrap();
    let f = proposed(&w);
    let deploy = item(&f, "grant", "/var/www/site").clone();
    let stripe = item(&f, "secret", "STRIPE_TEST_KEY").clone();
    let first = json!({
        "reply": "keys.php holds the Stripe test key; pick that one. The deploy is yours to allow.",
        "agreed": "none",
        "changes": [
            {"op": "answers", "id": stripe.id, "found_in": "keys.php", "pick": "found"},
            {"op": "answers", "id": deploy.id, "pick": "given"}
        ]
    });
    let declined =
        json!({"reply": "Fine, I leave the form as it is.", "agreed": "no", "changes": []});
    let again = json!({"reply": "Shall I?", "agreed": "none", "changes": [{"op": "answers", "id": stripe.id, "found_in": "keys.php", "pick": "found"}]});
    let agreed = json!({"reply": "Changed.", "agreed": "yes", "changes": []});
    chat_agent(
        &w,
        vec![
            first.to_string(),
            declined.to_string(),
            "no JSON here".to_string(),
            again.to_string(),
            agreed.to_string(),
        ],
    );

    let f1 = chat(&iv(&w), w.plan, &known(&w), "Where is the Stripe key?").unwrap();
    assert_eq!(
        f1.held,
        vec![format!(
            "\"{}\": offer the one found in keys.php and pick \"Use the one found in keys.php\" for you",
            stripe.words
        )]
    );
    assert!(
        f1.chat[1].words.contains("has no answer given"),
        "a grant has no given: {}",
        f1.chat[1].words
    );

    let f2 = chat(&iv(&w), w.plan, &known(&w), "nein").unwrap();
    assert!(f2.held.is_empty());
    assert_eq!(f2.items, f.items, "a no changes nothing");

    let err = chat(&iv(&w), w.plan, &known(&w), "and now?").err().unwrap();
    assert!(err.contains("nothing in the form changed"), "{err}");
    assert_eq!(
        form(&w.db, w.plan).unwrap().unwrap().chat.len(),
        4,
        "an answer that cannot be read adds no line"
    );

    chat(&iv(&w), w.plan, &known(&w), "Use the one in keys.php").unwrap();
    let f3 = chat(&iv(&w), w.plan, &known(&w), "yes").unwrap();
    let s = f3.items.iter().find(|i| i.id == stripe.id).unwrap();
    assert_eq!(s.body["found_in"], json!("keys.php"));
    assert_eq!(s.body["picked"], json!("found"));

    // Reading the plan again proposes a new form, and its chat starts empty.
    planner(&w, Some(ANSWER));
    let f4 = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    assert!(f4.chat.is_empty() && f4.held.is_empty());
}

/// Live 2026-12-10 (the Mac test window): the owner asked in the chat for a check on step 1, agreed to the agent's
/// wording, and the change was "not taken: step 1 has a check already". A check the owner asks for joins the step's
/// own; only the plan agent's first proposal keeps to steps without one.
#[test]
fn a_check_the_owner_asks_for_joins_a_step_that_has_one() {
    let w = world();
    plan(&w);
    let _ = proposed(&w);
    let first = json!({
        "reply": "I can add a check to step 1 that the second file is there. Shall I?",
        "agreed": "none",
        "changes": [
            {"op": "add", "item": "check", "step": "1", "check": "file `2.txt` exists", "why": "the owner asked"}
        ]
    });
    let agreed = json!({"reply": "Added.", "agreed": "yes", "changes": []});
    let _asked = chat_agent(&w, vec![first.to_string(), agreed.to_string()]);
    let f1 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "Please also check that 2.txt is made in step 1.",
    )
    .unwrap();
    assert_eq!(f1.held.len(), 1, "{:#?}", f1.chat);
    let f2 = chat(&iv(&w), w.plan, &known(&w), "Yes, add it.").unwrap();
    assert!(
        f2.items
            .iter()
            .any(|i| i.kind == "check" && i.words.contains("2.txt")),
        "{:#?}\n{:#?}",
        f2.items,
        f2.chat
    );
    assert!(
        !f2.chat
            .iter()
            .any(|c| c.words.contains("has a check already")),
        "{:#?}",
        f2.chat
    );
}

const CURRENCY_ANSWER: &str = r#"```json
{"grants": [], "logins": [],
"secrets": [
  {"name": "CURRENCY_SIGN", "what": "the sign the totals use", "example": "$", "steps": ["2"], "why": "step 2 asks the owner"},
  {"name": "CURRENCY_SIGN_POSITION", "what": "before or after the number", "example": "before", "steps": ["2"], "why": "step 2 asks the owner"}
],
"checks": []}
```"#;

const TOTAL_CHECK: &str = "python3 invoice.py sample.csv | tail -n 1 | grep -Fx 'Total: ৳42.50'";
const HTML_CHECK: &str =
    "python3 invoice.py sample.csv --html report.html && grep -F '৳42.50' report.html";

/// The form with the two currency items the plan agent took for secrets, and the chat agent's proposal: drop both,
/// add a check on steps 2 and 3 with `checks` as the agent wrote them.
fn currency_form(w: &World, checks: [&str; 2]) -> (Form, Value) {
    plan(w);
    planner(w, Some(CURRENCY_ANSWER));
    let f = propose(&iv(w), w.plan, &known(w)).unwrap();
    let sign = item(&f, "secret", "CURRENCY_SIGN:").clone();
    let pos = item(&f, "secret", "CURRENCY_SIGN_POSITION").clone();
    let first = json!({
        "reply": "These are your choices, not secrets: I drop items 3 and 4 and add a check on steps 2 and 3. Shall I?",
        "agreed": "none",
        "changes": [
            {"op": "drop", "id": sign.id},
            {"op": "drop", "id": pos.id},
            {"op": "add", "item": "check", "step": "2", "check": checks[0], "why": "the owner's sign, before the number"},
            {"op": "add", "item": "check", "step": "3", "check": checks[1], "why": "the report shows it too"}
        ]
    });
    (f, first)
}

/// Live 2026-12-10 (Mac test build, "Invoice totals"): the owner said the currency sign is not a secret but a choice
/// (৳, before the number); the agent proposed dropping both secret items and adding two checks as plain shell commands
/// (no backticks); after the owner's yes the drops were made and both checks were refused as "naming nothing the
/// runner can run", while the reply said they were added. A plain command the owner agreed to is a command check.
#[test]
fn an_agreed_check_written_as_a_plain_command_is_taken_as_a_command() {
    let w = world();
    let (_, first) = currency_form(&w, [TOTAL_CHECK, HTML_CHECK]);
    let agreed = json!({"reply": "Step 2 gets a check that the last line printed is exactly `Total: ৳42.50`, and step 3 gets a check that report.html holds ৳42.50.", "agreed": "yes", "changes": []});
    chat_agent(&w, vec![first.to_string(), agreed.to_string()]);
    let said = "These two are not secrets, just my choice: the sign is ৳ (Taka) and it goes before the number. Put them straight in the code.";
    let f1 = chat(&iv(&w), w.plan, &known(&w), said).unwrap();
    assert_eq!(
        f1.held,
        vec![
            "drop \"CURRENCY_SIGN: the sign the totals use\"".to_string(),
            "drop \"CURRENCY_SIGN_POSITION: before or after the number\"".to_string(),
            format!("add a check: step 2: Done when {TOTAL_CHECK}"),
            format!("add a check: step 3: Done when {HTML_CHECK}"),
        ]
    );
    let f2 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "Yes, agreed. No space is fine.",
    )
    .unwrap();
    assert!(f2.held.is_empty(), "{:#?}", f2.held);
    assert!(
        events(&w, NOT_TAKEN_EVENT).is_empty(),
        "{:#?}",
        events(&w, NOT_TAKEN_EVENT)
    );
    assert!(
        !f2.items.iter().any(|i| i.kind == "secret"),
        "{:#?}",
        f2.items
    );
    for (step, command) in [("2", TOTAL_CHECK), ("3", HTML_CHECK)] {
        let c = f2
            .items
            .iter()
            .find(|i| i.kind == "check" && i.steps == vec![step.to_string()])
            .unwrap_or_else(|| panic!("no check on step {step}: {:#?}", f2.items));
        assert_eq!(c.body["check_kind"], json!("command"), "{:#?}", c.body);
        assert_eq!(c.body["spec"]["command"], json!(command), "{:#?}", c.body);
    }
    let last = &f2.chat.last().unwrap().words;
    assert!(!last.contains("Not taken"), "{last}");

    // Prose stays words: only a line that reads as a command is run.
    for prose in [
        "the page looks right",
        "npm test passes",
        "it prints Total: ৳42.50",
    ] {
        assert_eq!(slices::check_of(prose).0, "words", "{prose}");
        assert_eq!(import::plain_command(prose), None, "{prose}");
    }
    for cmd in [
        TOTAL_CHECK,
        HTML_CHECK,
        "pytest -q",
        "./check.sh",
        "Done when: python3 invoice.py sample.csv",
    ] {
        assert!(import::plain_command(cmd).is_some(), "{cmd}");
    }
}

/// When an agreed change still cannot be taken, the owner is not told it was made: nothing of that set is made (the
/// drops that make room for the refused check are not done, so the owner's answer is not lost), the changes stay
/// held, and the chat says first, in the core's own words, which change was not taken and why.
#[test]
fn an_agreed_change_that_cannot_be_taken_keeps_the_set_held_and_says_so() {
    let w = world();
    let (f, first) = currency_form(&w, [TOTAL_CHECK, "the report shows ৳42.50"]);
    let agreed =
        json!({"reply": "Step 2 and step 3 get their checks now.", "agreed": "yes", "changes": []});
    chat_agent(&w, vec![first.to_string(), agreed.to_string()]);
    let f1 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "These are not secrets: ৳, before the number.",
    )
    .unwrap();
    assert_eq!(f1.held.len(), 4, "{:#?}", f1.held);
    let f2 = chat(&iv(&w), w.plan, &known(&w), "Yes, agreed.").unwrap();
    assert_eq!(
        f2.items, f.items,
        "nothing of the agreed set is made: {:#?}",
        f2.items
    );
    assert_eq!(f2.held, f1.held, "the agreed changes still wait");
    assert!(events(&w, CHANGED_EVENT).is_empty());
    let last = &f2.chat.last().unwrap().words;
    assert!(
        last.starts_with(
            "Nothing was changed in the form: add a check: step 3: Done when the report shows ৳42.50 was not taken \
             (it names nothing the runner can run)."
        ),
        "{last}"
    );
    assert!(last.contains("still wait"), "{last}");
}

/// Live 2026-12-10 (Mac test build, "Invoice totals"): the agreed set dropped both currency items and also picked
/// "Do without it" for each; the picks found the items gone and the whole set was refused, so the owner had to answer
/// again. An answer for an item the same set drops is moot and holds nothing.
#[test]
fn an_answer_for_an_item_the_same_set_drops_does_not_hold_the_set() {
    let w = world();
    plan(&w);
    planner(&w, Some(CURRENCY_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let sign = item(&f, "secret", "CURRENCY_SIGN:").clone();
    let pos = item(&f, "secret", "CURRENCY_SIGN_POSITION").clone();
    let check = "`python3 invoice.py sample.csv | tail -n 1 | grep -qxF 'Total: ৳42.50'`";
    let first = json!({
        "reply": "These are your choices, not secrets: I drop both items and add a check on step 2. Shall I?",
        "agreed": "none",
        "changes": [
            {"op": "drop", "id": sign.id},
            {"op": "drop", "id": pos.id},
            {"op": "add", "item": "check", "step": "2", "check": check, "why": "the owner's sign, before the number"},
            {"op": "answers", "id": sign.id, "pick": "skip"},
            {"op": "answers", "id": pos.id, "pick": "skip"}
        ]
    });
    let agreed = json!({"reply": "Done.", "agreed": "yes", "changes": []});
    chat_agent(&w, vec![first.to_string(), agreed.to_string()]);
    let f1 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "These two are not secrets: the sign is ৳ and it goes before the number.",
    )
    .unwrap();
    assert_eq!(
        f1.held,
        vec![
            "drop \"CURRENCY_SIGN: the sign the totals use\"".to_string(),
            "drop \"CURRENCY_SIGN_POSITION: before or after the number\"".to_string(),
            format!("add a check: step 2: Done when {check}"),
            "\"CURRENCY_SIGN: the sign the totals use\": pick \"Do without it\" for you".to_string(),
            "\"CURRENCY_SIGN_POSITION: before or after the number\": pick \"Do without it\" for you"
                .to_string(),
        ]
    );
    let f2 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "Yes, agreed. No space is fine.",
    )
    .unwrap();
    assert!(f2.held.is_empty(), "{:#?}", f2.held);
    assert!(
        !f2.items.iter().any(|i| i.kind == "secret"),
        "{:#?}",
        f2.items
    );
    let c = f2
        .items
        .iter()
        .find(|i| i.kind == "check" && i.steps == vec!["2".to_string()])
        .unwrap_or_else(|| panic!("no check on step 2: {:#?}", f2.items));
    assert_eq!(c.body["check_kind"], json!("command"), "{:#?}", c.body);
    assert_eq!(events(&w, CHANGED_EVENT).len(), 1);
    let last = &f2.chat.last().unwrap().words;
    assert!(!last.contains("Nothing was changed"), "{last}");
    assert!(!last.contains("no longer in the form"), "{last}");
}

const SIGN_SAID: &str = "These two are not secrets, just my choice: the sign is ৳ (Taka) and it goes before the number. Put them straight in the code.";
const SIGN_CHECK: &str = "grep -qxF 'Total: ৳42.50' total.txt";
const ON_RECORD_ASKED: &str = "QUESTION (owner_on_record)";

/// The "Invoice totals" plan of the live case: step 2 says to ask the owner for the sign; in the start form's chat
/// the owner answers it (৳, before the number) and agrees to drop the two secret items for a check on step 2. Signed.
fn currency_signed(w: &World) {
    step(
        w,
        "2",
        "Currency sign",
        "Ask the owner which currency sign the totals use, and whether it goes before or after the number.",
    );
    planner(w, Some(CURRENCY_ANSWER));
    let f = propose(&iv(w), w.plan, &known(w)).unwrap();
    let sign_item = item(&f, "secret", "CURRENCY_SIGN:").clone();
    let pos = item(&f, "secret", "CURRENCY_SIGN_POSITION").clone();
    let first = json!({
        "reply": "These are your choices, not secrets: I drop items 1 and 2 and add a check on step 2. Shall I?",
        "agreed": "none",
        "changes": [
            {"op": "drop", "id": sign_item.id},
            {"op": "drop", "id": pos.id},
            {"op": "add", "item": "check", "step": "2", "check": SIGN_CHECK, "why": "the owner's sign, before the number"}
        ]
    });
    let agreed = json!({"reply": "Done.", "agreed": "yes", "changes": []});
    chat_agent(w, vec![first.to_string(), agreed.to_string()]);
    chat(&iv(w), w.plan, &known(w), SIGN_SAID).unwrap();
    let f = chat(&iv(w), w.plan, &known(w), "Yes, agreed. No space is fine.").unwrap();
    let check = item(&f, "check", "Total:").clone();
    let (_, put) = store();
    sign(&w.db, w.plan, &[yes(&check)], &put).unwrap();
}

/// The judge (read-only turns): `verdict` for the question whether the owner already answered (each such prompt is
/// kept); nothing for other questions. The step's agent runs `work` (turn, prompt, tools).
fn on_record_script(
    w: &World,
    run: &'static str,
    verdict: Value,
    work: impl Fn(u32, &str, &RunTools) + Send + Sync + 'static,
) -> Arc<Mutex<Vec<String>>> {
    let judged = Arc::new(Mutex::new(Vec::<String>::new()));
    let (db, root, plan, seen) = (w.db.clone(), w.root.clone(), w.plan, judged.clone());
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            if !call.prompt.contains(ON_RECORD_ASKED) {
                return AgentReply {
                    cost: Some(0.0),
                    ..Default::default()
                };
            }
            seen.lock().unwrap().push(call.prompt.to_string());
            return AgentReply {
                cost: Some(0.01),
                result: Some(verdict.to_string()),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = RunTools::new(db.clone(), &root, run, step.id, call.session_id).unwrap();
        work(call.turn, call.prompt, &t);
        AgentReply {
            result: Some("Done.".into()),
            ..Default::default()
        }
    });
    judged
}

fn run_once(w: &World, id: &str) -> crate::plan::v2::run::RunReport {
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        id,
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

/// Live 2026-12-10 (Mac test build, "Invoice totals"): the owner answered step 2's question in the start form's chat
/// (৳, before the number, in the code) and agreed to a check for it; the step's agent still read the plan's "ask the
/// owner" and raised an owner_action blocker, and the run asked him again in the Inbox. What the owner settled in the
/// start form's chat reaches every step as his final word, and a question he already answered is answered from the
/// record (judged by meaning) instead of being asked: no blocker, no Inbox item, the step goes on.
#[test]
fn an_answer_given_in_the_start_form_chat_is_never_asked_again_by_a_step() {
    let w = world();
    currency_signed(&w);
    let root = w.root.clone();
    let judged = on_record_script(
        &w,
        "run-sign-1",
        json!({"verdict": "decided", "answer": "the sign is ৳, written before the number with no space, straight in the code",
               "why": "the owner said so in the start form's chat", "rests_on": "the owner's words in the start form's chat"}),
        move |turn, prompt, t| {
            if turn == 1 {
                let got = t.run_tool("step_get", &json!({})).unwrap();
                assert!(
                    got.contains(SIGN_SAID),
                    "the owner's start form words reach the step: {got}"
                );
                assert!(got.contains("No space is fine."), "{got}");
                let m = t
                    .run_tool(
                        "step_blocked",
                        &json!({"kind": "owner_action",
                                "need": "The owner's currency sign for the totals, and whether it goes before or after the number.",
                                "tried": "the plan says to ask the owner",
                                "asks": "Which currency sign, and before or after the number?"}),
                    )
                    .unwrap();
                assert!(m.contains("End your turn now"), "{m}");
                return;
            }
            assert!(prompt.contains("৳, written before the number"), "{prompt}");
            std::fs::write(root.join("total.txt"), "Total: ৳42.50\n").unwrap();
            t.run_tool(
                "step_ready",
                &json!({"summary": "the totals use the owner's sign",
                        "claims": [{"claim": "the total reads Total: ৳42.50", "proof": "check"}]}),
            )
            .unwrap();
        },
    );
    let r = run_once(&w, "run-sign-1");
    assert_eq!(r.done, vec!["2".to_string()], "{r:?}");
    assert!(r.set_aside.is_empty(), "{r:?}");
    assert!(
        db::blockers(&w.db, w.plan).unwrap().is_empty(),
        "{:?}",
        db::blockers(&w.db, w.plan)
    );
    assert!(w.env.inbox().is_empty(), "{:?}", w.env.inbox());
    assert!(events(&w, crate::plan::v2::blockers::ASKED_EVENT).is_empty());
    let asked = judged.lock().unwrap();
    assert_eq!(asked.len(), 1, "the judge reads the record once");
    assert!(
        asked[0].contains(SIGN_SAID),
        "the judge gets what the owner already said: {}",
        asked[0]
    );
    assert!(
        asked[0].contains(SIGN_CHECK),
        "and the check he agreed to: {}",
        asked[0]
    );
}

/// A question the record does not answer still reaches the owner: the judge says only the owner can answer, and the
/// step's own owner_action blocker is raised as before, with its question.
#[test]
fn an_owner_question_the_record_does_not_answer_still_reaches_the_owner() {
    let w = world();
    currency_signed(&w);
    on_record_script(
        &w,
        "run-sign-2",
        json!({"verdict": "ask_owner", "problem": "the owner's favourite fruit", "checked": "the start form's chat",
               "options": [], "recommended": 0}),
        |_, _, t| {
            t.run_tool(
                "step_blocked",
                &json!({"kind": "owner_action", "need": "the owner's favourite fruit", "tried": "the brief and the facts",
                        "asks": "Which fruit is your favourite? One word."}),
            )
            .unwrap();
        },
    );
    let r = run_once(&w, "run-sign-2");
    assert_eq!(r.set_aside.len(), 1, "{r:?}");
    let b = db::blockers(&w.db, w.plan).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(
        (b[0].kind.as_str(), b[0].raised_by.as_str()),
        ("owner_action", "agent")
    );
    assert_eq!(
        b[0].detail["asks"],
        json!("Which fruit is your favourite? One word.")
    );
}

const LABEL_ANSWER: &str = r#"```json
{"grants": [], "logins": [],
"secrets": [
  {"name": "LABEL_FORMAT", "what": "the date format of the labels", "example": "ISO", "steps": ["2"], "why": "step 2 asks the owner"}
],
"checks": []}
```"#;

/// Live 2026-12-10 (Mac test build, plan "py-dates"): the form asked LABEL_FORMAT as a secret, though it is the
/// owner's choice (ISO or day/month/year). He said in the chat it is no secret, the plan's ISO form is right, and the
/// old tests change; the plan agent proposed to drop the item and to "add a grant" for rewriting the tests, the owner
/// said yes, and the core refused the grant (no action the gate knows), so his settled answer stayed stuck and he
/// could not sign. A choice the owner settles in the chat is recorded as his decision, a Design line of the brief that
/// every step reads as his final word, never squeezed into a grant.
#[test]
fn a_decision_settled_in_the_start_form_chat_is_recorded_as_the_owners_word() {
    let w = world();
    step(
        &w,
        "2",
        "Date labels",
        "Print each date as a label; ask the owner which format the labels use.",
    );
    assert!(
        CHAT_SYSTEM.contains("\"op\": \"decision\""),
        "the plan agent is told how to record a decision"
    );
    planner(&w, Some(LABEL_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let label = item(&f, "secret", "LABEL_FORMAT").clone();
    let decided = "Labels use the ISO form (2026-12-10); the two old tests (test_label, test_label_single_digits) \
                   are changed to expect it";
    let first = json!({
        "reply": "LABEL_FORMAT is your choice, not a secret: I drop item 7 and record your decision. Shall I?",
        "agreed": "none",
        "changes": [
            {"op": "drop", "id": label.id},
            {"op": "decision", "text": decided, "steps": ["2"], "why": "the owner's choice in the start form's chat"}
        ]
    });
    let agreed = json!({"reply": "Done.", "agreed": "yes", "changes": []});
    chat_agent(&w, vec![first.to_string(), agreed.to_string()]);
    let f1 = chat(
        &iv(&w),
        w.plan,
        &known(&w),
        "LABEL_FORMAT is not a secret. The ISO form in the plan is right, change the old tests.",
    )
    .unwrap();
    assert_eq!(f1.held.len(), 2, "{:#?}", f1.held);
    assert!(f1.held[1].contains(decided), "{:#?}", f1.held);
    let f2 = chat(&iv(&w), w.plan, &known(&w), "Yes.").unwrap();
    let last = &f2.chat.last().unwrap().words;
    assert!(f2.held.is_empty(), "{last}\n{:#?}", f2.held);
    assert!(!last.contains("Nothing was changed"), "{last}");
    assert!(
        !f2.items.iter().any(|i| i.kind == "secret"),
        "{:#?}",
        f2.items
    );
    assert!(
        !f2.items.iter().any(|i| i.kind == "grant"),
        "{:#?}",
        f2.items
    );
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    let d = brief
        .design
        .iter()
        .find(|d| d.text == decided)
        .unwrap_or_else(|| panic!("no Design line for the decision: {:#?}", brief.design));
    assert!(d.why.contains("start form"), "{}", d.why);
    assert_eq!(events(&w, CHANGED_EVENT).len(), 1);
    // Nothing is left to answer for it: the form signs as it is.
    let (_, put) = store();
    sign(&w.db, w.plan, &[], &put).unwrap();
}

const CHOICE_ANSWER: &str = r#"```json
{"grants": [], "logins": [], "secrets": [],
"choices": [
  {"question": "Which currency sign do the totals print?", "options": ["$", "৳"], "steps": ["2"], "why": "step 2 prints the totals"}
],
"checks": []}
```"#;

/// Bank F4: a plain owner choice (a currency sign) is its own kind of item, not a secret: the owner types or picks an
/// answer, it is never kept in the credential store, and every step reads it as the owner's final word.
#[test]
fn a_plain_choice_is_asked_as_a_choice_and_handed_to_the_steps_as_the_owners_word() {
    let w = world();
    step(
        &w,
        "2",
        "Totals",
        "Print the totals with the currency sign.",
    );
    let asked = planner(&w, Some(CHOICE_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let q = item(&f, "choice", "currency sign").clone();
    assert_eq!(q.body["options"], json!(["$", "৳"]));
    assert!(q.secrets.is_empty(), "{:#?}", q.secrets);
    assert!(!f.items.iter().any(|i| i.kind == "secret"));
    let prompt = asked.lock().unwrap()[0].clone();
    assert!(
        prompt.contains("\"choices\""),
        "the plan agent is told the kind"
    );
    assert!(
        SYSTEM.contains("never a plain choice"),
        "the plan agent is told a secret is only a credential"
    );

    // A choice with no answer is not signed; an empty or blank answer is not an answer.
    let (kept, put) = store();
    assert!(sign(&w.db, w.plan, &[], &put).is_err());
    assert!(sign(&w.db, w.plan, &[given(&q, &[("answer", "  ")])], &put).is_err());
    assert!(db::facts(&w.db, w.plan).unwrap().is_empty());

    let signed = sign(&w.db, w.plan, &[given(&q, &[("answer", "৳")])], &put).unwrap();
    assert_eq!(signed.status, "signed");
    assert!(
        kept.lock().unwrap().is_empty(),
        "a choice is never a secret"
    );
    let said: Vec<String> = db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .filter(|f| f.kind == super::super::runjudge::OWNER_FACT)
        .map(|f| f.text)
        .collect();
    assert!(
        said.iter()
            .any(|t| t.contains("Which currency sign do the totals print?") && t.contains('৳')),
        "{said:?}"
    );
    assert!(
        !db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.kind == "secret-ref"),
        "no secret reference for a choice"
    );
    assert_eq!(item(&signed, "choice", "currency sign").answer, "given");
    assert_eq!(
        item(&signed, "choice", "currency sign").body["answered"],
        json!("৳")
    );
}

/// Leaving a choice to the steps signs with no fact for it.
#[test]
fn a_choice_left_to_the_steps_signs_without_an_answer() {
    let w = world();
    step(
        &w,
        "2",
        "Totals",
        "Print the totals with the currency sign.",
    );
    planner(&w, Some(CHOICE_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let q = item(&f, "choice", "currency sign").clone();
    let (_, put) = store();
    sign(&w.db, w.plan, &[skip(&q)], &put).unwrap();
    assert!(db::facts(&w.db, w.plan).unwrap().is_empty());
}

const SORTED_ANSWER: &str = r#"```json
{"grants": [], "logins": [], "secrets": [],
"choices": [
  {"question": "Which currency sign do the totals print?", "options": ["$", "৳"], "steps": ["2"], "why": "step 2 prints the totals", "left_to_steps": true, "default": "$"},
  {"question": "Which test account sends the real mail?", "steps": ["2"], "why": "it sends to real people", "left_to_steps": false},
  {"question": "Which links file?", "steps": ["2"], "why": "x", "left_to_steps": true}
],
"checks": []}
```"#;

/// Bank F47: an easy-to-change detail is left to the steps with a default; a real question (no flag, or a flag with no
/// default) stays a question. An unanswered left item never blocks signing, and its default reaches the steps as a
/// decision.
#[test]
fn a_detail_left_to_the_steps_never_blocks_and_its_default_is_a_decision() {
    let w = world();
    step(&w, "2", "Totals", "Print the totals.");
    let asked = planner(&w, Some(SORTED_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    assert!(asked.lock().unwrap()[0].contains("left_to_steps"));
    assert!(SYSTEM.contains("left_to_steps"));
    let left = item(&f, "choice", "currency sign").clone();
    assert!(left_to_steps(&left));
    assert_eq!(left.body["default"], json!("$"));
    assert!(!left_to_steps(item(&f, "choice", "test account")));
    assert!(
        !left_to_steps(item(&f, "choice", "links file")),
        "no default: a real question"
    );

    // The real question blocks; answering only it signs, with no answer for the left item.
    let (_, put) = store();
    assert!(sign(&w.db, w.plan, &[], &put).is_err());
    let real = item(&f, "choice", "test account").clone();
    let links = item(&f, "choice", "links file").clone();
    let signed = sign(
        &w.db,
        w.plan,
        &[given(&real, &[("answer", "the test one")]), skip(&links)],
        &put,
    )
    .unwrap();
    assert_eq!(signed.status, "signed");
    assert_eq!(item(&signed, "choice", "currency sign").answer, "left");
    let decisions: Vec<String> = db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .filter(|f| f.kind == "decision")
        .map(|f| f.text)
        .collect();
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert!(decisions[0].contains("currency sign") && decisions[0].contains('$'));
}

/// A left item the owner answers anyway is his word, not the default.
#[test]
fn an_owner_answer_to_a_left_item_replaces_its_default() {
    let w = world();
    step(&w, "2", "Totals", "Print the totals.");
    planner(&w, Some(SORTED_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let left = item(&f, "choice", "currency sign").clone();
    let real = item(&f, "choice", "test account").clone();
    let links = item(&f, "choice", "links file").clone();
    let (_, put) = store();
    let signed = sign(
        &w.db,
        w.plan,
        &[
            given(&left, &[("answer", "৳")]),
            given(&real, &[("answer", "x")]),
            skip(&links),
        ],
        &put,
    )
    .unwrap();
    assert_eq!(item(&signed, "choice", "currency sign").answer, "given");
    assert!(
        !db::facts(&w.db, w.plan)
            .unwrap()
            .iter()
            .any(|f| f.kind == "decision")
    );
}

/// Bank F15: a check the owner agrees to in the form's chat counts as picked, so the form needs no extra click.
#[test]
fn a_check_the_owner_agreed_to_in_the_chat_is_picked() {
    let w = world();
    plan(&w);
    let _ = proposed(&w);
    let first = json!({
        "reply": "Shall I add a check that 2.txt exists?",
        "agreed": "none",
        "changes": [
            {"op": "add", "item": "check", "step": "1", "check": "file `2.txt` exists", "why": "the owner asked"}
        ]
    });
    let agreed = json!({"reply": "Added.", "agreed": "yes", "changes": []});
    chat_agent(&w, vec![first.to_string(), agreed.to_string()]);
    chat(&iv(&w), w.plan, &known(&w), "Also check 2.txt exists.").unwrap();
    let f = chat(&iv(&w), w.plan, &known(&w), "Yes, add it.").unwrap();
    let c = item(&f, "check", "2.txt");
    assert_eq!(c.body["picked"], json!("yes"), "{:#?}", c.body);
}

/// Bug seen live: answers typed in the window and not signed yet reach the chat's plan agent, a choice with its words,
/// a secret only as entered, never with its value.
#[test]
fn the_chat_prompt_shows_unsigned_choice_answers_and_never_a_secrets_value() {
    let w = world();
    plan(&w);
    planner(&w, Some(ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let secret = f.items.iter().find(|i| i.kind == "secret").unwrap().clone();
    let none = chat_prompt(&w.db, w.plan, &known(&w), "what is left?", &[]).unwrap();
    assert!(!none.contains("Owner's answer"), "{none}");

    let mut draft = vec![given(&secret, &[("DB_PASSWORD", "hunter2-top-secret")])];
    let p = chat_prompt(&w.db, w.plan, &known(&w), "what is left?", &draft).unwrap();
    assert!(
        p.contains("entered in the form, not signed yet (value not shown)"),
        "{p}"
    );
    assert!(!p.contains("hunter2-top-secret"), "{p}");

    let w2 = world();
    step(
        &w2,
        "2",
        "Totals",
        "Print the totals with the currency sign.",
    );
    planner(&w2, Some(CHOICE_ANSWER));
    let f2 = propose(&iv(&w2), w2.plan, &known(&w2)).unwrap();
    let q = item(&f2, "choice", "currency sign").clone();
    draft = vec![given(&q, &[("answer", "Tk")])];
    let p = chat_prompt(&w2.db, w2.plan, &known(&w2), "what is left?", &draft).unwrap();
    assert!(
        p.contains("answered in the form, not signed yet: Tk"),
        "{p}"
    );
}

// --- F26: a limited run asks only what its own steps need ---------------------------------------------------------

const TWO_STEP_ANSWER: &str = r#"```json
{"grants": [],
"logins": [{"name": "shop_admin", "site": "scratch.test admin", "what": "the test admin login", "steps": ["1"], "why": "step 1 signs in"}],
"secrets": [],
"choices": [
  {"question": "How should the unattended run handle the live test?", "options": ["skip it", "run it"], "steps": ["12"], "why": "only step 12"},
  {"question": "Which currency sign do the totals print?", "options": ["$", "৳"], "steps": ["3a"], "why": "a sub-step of 3"},
  {"question": "Which site name goes in the footer?", "options": [], "steps": [], "why": "the whole plan"}
],
"checks": []}
```"#;

fn scoped_world() -> (World, Form) {
    let w = world();
    step(&w, "1", "Sign in", "sign in");
    let s3 = step(&w, "3", "Totals", "print the totals");
    db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "3a".into(),
            title: "Totals sign".into(),
            goal: "the sign".into(),
            parent_id: Some(s3.id),
            ..Default::default()
        },
    )
    .unwrap();
    step(&w, "12", "Live test", "the live test");
    planner(&w, Some(TWO_STEP_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    (w, f)
}

fn scope(ranges: &str) -> Scope {
    Scope::new(Some(ranges), None)
}

#[test]
fn items_only_for_steps_outside_the_run_are_folded_and_do_not_block_signing() {
    let (w, f) = scoped_world();
    let login = item(&f, "login", "scratch.test admin").clone();
    let live = item(&f, "choice", "live test").clone();
    let sign_item = item(&f, "choice", "currency sign").clone();
    let footer = item(&f, "choice", "footer").clone();
    let s = scope("1-2");
    let shown = form_scoped(&w.db, w.plan, &s).unwrap().unwrap();
    // Step 12 and sub-step 3a are outside 1-2; the login (step 1) and the whole-plan choice are asked.
    assert_eq!(shown.later, vec![live.id, sign_item.id]);
    assert!(!shown.later.contains(&login.id) && !shown.later.contains(&footer.id));

    let (_, put) = store();
    // Not signed while an in-range item has no answer.
    assert!(sign_scoped(&w.db, w.plan, &[skip(&login)], &put, &s).is_err());
    let signed = sign_scoped(&w.db, w.plan, &[skip(&login), skip(&footer)], &put, &s).unwrap();
    assert_eq!(signed.status, "signed");
    assert_eq!(item(&signed, "choice", "live test").answer, "");
    assert_eq!(signed.later, vec![live.id, sign_item.id]);
    // Not listed as skipped, answered or done without anywhere.
    let said = events(&w, SIGNED_EVENT);
    assert_eq!(said.len(), 1);
    assert!(!said[0].reason.contains("live test"), "{}", said[0].reason);
    assert!(!said[0].reason.contains("currency"), "{}", said[0].reason);
    assert!(!said[0].data["skipped"].to_string().contains("live test"));
    // A run whose range does not reach them starts at once.
    assert!(waits_for(&w.db, w.plan, &s).unwrap().is_none());
}

#[test]
fn a_later_run_that_reaches_an_unanswered_item_needs_it_answered_first() {
    let (w, f) = scoped_world();
    let login = item(&f, "login", "scratch.test admin").clone();
    let live = item(&f, "choice", "live test").clone();
    let sign_item = item(&f, "choice", "currency sign").clone();
    let footer = item(&f, "choice", "footer").clone();
    let (_, put) = store();
    sign_scoped(
        &w.db,
        w.plan,
        &[skip(&login), skip(&footer)],
        &put,
        &scope("1-2"),
    )
    .unwrap();

    // Range 3 reaches sub-step 3a (it goes with its parent): that item is asked, step 12's is not.
    let s3 = scope("3");
    assert!(waits_for(&w.db, w.plan, &s3).unwrap().is_some());
    let reopened = form_scoped(&w.db, w.plan, &s3).unwrap().unwrap();
    assert_eq!(reopened.status, "proposed");
    assert_eq!(reopened.later, vec![live.id]);
    // Answered items are never asked again: an answer sent for one changes nothing.
    sign_scoped(&w.db, w.plan, &[skip(&sign_item), yes(&login)], &put, &s3).unwrap();
    let f2 = form_scoped(&w.db, w.plan, &s3).unwrap().unwrap();
    assert_eq!(f2.status, "signed");
    assert_eq!(item(&f2, "choice", "currency sign").answer, "skip");
    assert_eq!(item(&f2, "login", "scratch.test admin").answer, "skip");
    assert_eq!(item(&f2, "choice", "live test").answer, "");
    assert!(waits_for(&w.db, w.plan, &s3).unwrap().is_none());
    assert!(waits_for(&w.db, w.plan, &scope("1-2")).unwrap().is_none());

    // Only this one step 12 reaches the last one; so does the whole plan.
    let only = Scope::new(None, Some("12"));
    assert!(waits_for(&w.db, w.plan, &only).unwrap().is_some());
    assert!(
        waits_for(&w.db, w.plan, &Scope::default())
            .unwrap()
            .is_some()
    );
    let again = sign_scoped(&w.db, w.plan, &[skip(&live)], &put, &only).unwrap();
    assert_eq!(item(&again, "choice", "live test").answer, "skip");
    assert!(
        waits_for(&w.db, w.plan, &Scope::default())
            .unwrap()
            .is_none()
    );
    // Nothing is left to ask: a further signing is refused as before.
    assert!(sign_scoped(&w.db, w.plan, &[], &put, &only).is_err());
}

#[test]
fn a_whole_plan_sign_asks_only_the_items_still_unanswered() {
    let (w, f) = scoped_world();
    let login = item(&f, "login", "scratch.test admin").clone();
    let footer = item(&f, "choice", "footer").clone();
    let (_, put) = store();
    sign_scoped(
        &w.db,
        w.plan,
        &[skip(&login), skip(&footer)],
        &put,
        &scope("1"),
    )
    .unwrap();
    let rest: Vec<Answer> = ["live test", "currency sign"]
        .iter()
        .map(|n| skip(item(&f, "choice", n)))
        .collect();
    sign(&w.db, w.plan, &rest, &put).unwrap();
    let all = form(&w.db, w.plan).unwrap().unwrap();
    assert!(all.later.is_empty());
    assert!(all.items.iter().all(|i| !i.answer.is_empty()));
}

const OWNER_STEP_ANSWER: &str = r#"```json
{"grants": [], "logins": [], "secrets": [],
"choices": [
  {"question": "What should it do at step 12?", "owner_step": true,
   "options": ["Write LIVE-TEST.md as a checklist for me to fill in, and leave step 12 open", "I do step 12 myself; skip it", "Do all of step 12"],
   "modes": ["leave_open", "skip", "do_it", "nonsense"], "steps": ["12"], "why": "step 12 is a live test only the owner can do"}
],
"checks": []}
```"#;

fn owner_step_form(w: &World) -> (Item, Step) {
    let s = step(w, "12", "Live test", "Run the live test on the real site.");
    planner(w, Some(OWNER_STEP_ANSWER));
    let f = propose(&iv(w), w.plan, &known(w)).unwrap();
    (item(&f, "choice", "step 12").clone(), s)
}

/// The judge's proposal says which option means what: the form keeps it as structure, one mode for each option.
#[test]
fn an_owner_step_choice_carries_which_option_means_which_way() {
    let w = world();
    let (q, _) = owner_step_form(&w);
    assert_eq!(q.body["owner_step"], json!(true));
    assert_eq!(q.body["modes"], json!(["leave_open", "skip", "do_it"]));
    assert!(
        SYSTEM.contains("owner_step"),
        "the plan agent is told to mark them"
    );
}

/// The signed pick of an offered option is recorded as a setting for the step, never only as text a model reads later.
#[test]
fn an_offered_option_is_signed_as_the_steps_structured_choice() {
    let w = world();
    let (q, s) = owner_step_form(&w);
    let option = q.body["options"][0].as_str().unwrap().to_string();
    let (_, put) = store();
    sign(&w.db, w.plan, &[given(&q, &[("answer", &option)])], &put).unwrap();
    let o = db::owner_step(&w.db, s.id)
        .unwrap()
        .expect("a recorded choice");
    assert_eq!(o.mode, db::OwnerMode::LeaveOpen);
}

#[test]
fn the_skip_option_sets_the_step_to_skipped_when_signed() {
    let w = world();
    let (q, s) = owner_step_form(&w);
    let option = q.body["options"][1].as_str().unwrap().to_string();
    let (_, put) = store();
    sign(&w.db, w.plan, &[given(&q, &[("answer", &option)])], &put).unwrap();
    assert_eq!(
        db::owner_step(&w.db, s.id).unwrap().unwrap().mode,
        db::OwnerMode::Skip
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Skipped);
}

#[test]
fn the_do_it_option_is_recorded_and_the_step_stays_open() {
    let w = world();
    let (q, s) = owner_step_form(&w);
    let option = q.body["options"][2].as_str().unwrap().to_string();
    let (_, put) = store();
    sign(&w.db, w.plan, &[given(&q, &[("answer", &option)])], &put).unwrap();
    assert_eq!(
        db::owner_step(&w.db, s.id).unwrap().unwrap().mode,
        db::OwnerMode::DoIt
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
}

/// His own words are not matched by code: without a reading of them the form is not signed (asked again), and with the
/// reader's mode it is.
#[test]
fn free_text_is_mapped_by_the_reader_or_the_form_asks_again() {
    let w = world();
    let (q, s) = owner_step_form(&w);
    let (_, put) = store();
    let words = "prepare the checklist and I'll test it tomorrow";
    let err = sign(&w.db, w.plan, &[given(&q, &[("answer", words)])], &put).unwrap_err();
    assert!(
        err.contains("leaves the step open for you, skips it, or does it"),
        "{err}"
    );
    assert!(
        db::owner_step(&w.db, s.id).unwrap().is_none(),
        "nothing was written"
    );

    // The reader's question names the three ways and his words; its answer is read, unclear is no mode.
    let p = mode_prompt(&w.db, w.plan, q.id, words).unwrap();
    assert!(
        p.contains("leave_open") && p.contains("skip") && p.contains("do_it") && p.contains(words),
        "{p}"
    );
    assert_eq!(mode_take(r#"{"mode": "unclear"}"#), None);
    assert_eq!(mode_take("who knows"), None);
    let mode = mode_take(r#"{"mode": "leave_open"}"#).unwrap();
    let mut a = given(&q, &[("answer", words)]);
    a.mode = Some(mode.as_str().into());
    sign(&w.db, w.plan, &[a], &put).unwrap();
    assert_eq!(
        db::owner_step(&w.db, s.id).unwrap().unwrap().mode,
        db::OwnerMode::LeaveOpen
    );
}

const SENDS_ANSWER: &str = r#"```json
{"grants": [], "logins": [], "secrets": [],
"checks": [
  {"step": "3", "check": "`node notify.js`", "sends": true, "why": "every run posts to the team chat"}
]}
```"#;

/// Bank b10 live run (Mac, 2026-12-13): the plan agent knew the check posts to the team chat on every run but could
/// only say so in its why; the check now carries it, so the runner runs it once in a run (`checks::run_check`).
#[test]
fn a_proposed_check_that_sends_is_kept_as_one_that_runs_once() {
    let w = world();
    plan(&w);
    planner(&w, Some(SENDS_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let c = item(&f, "check", "notify.js");
    assert_eq!(c.body["spec"]["once"], json!(true), "{:#?}", c.body);
    assert_eq!(c.body["spec"]["command"], json!("node notify.js"));
}

const WORDS_ANSWER: &str = r#"```json
{"grants": [], "logins": [], "secrets": [],
"checks": [
  {"step": "4", "check": "`curl -s -o /dev/null -w '%{http_code}' -X POST http://127.0.0.1:4391/hook` contains \"200\"", "replaces": "the webhook answered 200 to one real post", "sends": true, "why": "the post's answer code proves it"},
  {"step": "4", "check": "`true`", "replaces": "a line the step does not have", "why": "x"}
]}
```"#;

/// Step (6), bank b10 step 4: a Done when line in plain words the runner could not run stays not runnable for good.
/// The start form now lists it, the plan agent gives a runnable form, and signing it makes that same check runnable,
/// with the owner's line kept for the plan file, even though the step had a runnable check already.
#[test]
fn a_plain_words_done_when_line_is_made_runnable_in_its_own_place() {
    let w = world();
    let s = step(
        &w,
        "4",
        "Send new notes to the webhook",
        "post each new note",
    );
    let first = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"text": "`npm test`", "command": "npm test"}),
    )
    .unwrap();
    let line = "the webhook answered 200 to one real post";
    let plain = db::check_add(&w.db, w.plan, Some(s.id), "words", &json!({"text": line})).unwrap();
    let asked = planner(&w, Some(WORDS_ANSWER));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();

    let p = asked.lock().unwrap()[0].clone();
    assert!(
        p.contains("Done when lines in plain words the runner cannot run yet ("),
        "{p}"
    );
    assert!(p.contains(&format!("step 4: \"{line}\"")), "{p}");
    let c = item(&f, "check", line);
    assert_eq!(c.body["replaces_check_id"], json!(plain.id));
    assert!(c.words.contains("run as `curl"), "{}", c.words);
    assert_eq!(c.body["spec"]["contains"], json!("200"), "{:#?}", c.body);
    assert_eq!(c.body["spec"]["once"], json!(true));
    // A line the step does not have is not taken.
    assert!(
        !f.items
            .iter()
            .any(|i| i.kind == "check" && i.words.contains("`true`")),
        "{:#?}",
        f.items
    );

    let (_, put) = store();
    sign(&w.db, w.plan, &[yes(c)], &put).unwrap();
    let checks = db::checks(&w.db, w.plan, Some(s.id)).unwrap();
    assert_eq!(
        checks.len(),
        2,
        "the line's own check changed; none was added"
    );
    assert_eq!(checks[0].id, first.id);
    assert_eq!(
        (checks[1].id, checks[1].kind.as_str()),
        (plain.id, "command")
    );
    assert!(
        checks[1].spec["command"]
            .as_str()
            .unwrap()
            .starts_with("curl -s"),
        "{:?}",
        checks[1].spec
    );
    assert_eq!(checks[1].spec["once"], json!(true));
    assert_eq!(
        view::check_words(&checks[1]),
        line,
        "the plan file keeps the owner's line"
    );
}

#[test]
fn with_no_plain_words_line_the_plan_agent_is_told_there_is_none() {
    let w = world();
    let s = step(&w, "1", "Build", "build it");
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"text": "`make`", "command": "make"}),
    )
    .unwrap();
    let asked = planner(&w, Some(SENDS_ANSWER));
    let _ = propose(&iv(&w), w.plan, &known(&w));
    let p = asked.lock().unwrap()[0].clone();
    assert!(
        p.contains("Done when lines in plain words the runner cannot run yet: none."),
        "{p}"
    );
}

const TWO_COMMANDS: &str = r#"```json
{"checks": [
  {"step": "3", "check": "Done when: `npm run lint` passes and `npm run typecheck` passes", "why": "both gates"}
]}
```"#;

/// F50: a Done when line with two commands is one check for each, each showing its own command (not two identical
/// lines), and the words "Done when:" the line carried are not kept in the check.
#[test]
fn a_line_with_two_commands_is_two_checks_each_showing_its_own_and_the_label_is_stripped() {
    let w = world();
    plan(&w);
    planner(&w, Some(TWO_COMMANDS));
    let f = propose(&iv(&w), w.plan, &known(&w)).unwrap();
    let words: Vec<&str> = f
        .items
        .iter()
        .filter(|i| i.kind == "check")
        .map(|i| i.words.as_str())
        .collect();
    assert_eq!(
        words,
        vec![
            "step 3: Done when `npm run lint`",
            "step 3: Done when `npm run typecheck`"
        ],
        "{words:?}"
    );
    assert!(words.iter().all(|x| x.matches("Done when").count() == 1));
    assert_eq!(import::strip_check_label("Done when: `a b`"), "`a b`");
    assert_eq!(
        import::strip_check_label("the page looks right"),
        "the page looks right"
    );
}
