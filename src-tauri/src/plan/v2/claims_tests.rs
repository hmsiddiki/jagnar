//! Claims with proof: reading proofs, the small model's list, the mechanical verdict, and the run loop that keeps a
//! step open while a claim lacks proof or its proof fails (V-4, V-22 first half), with a scripted agent in a temp
//! folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{NewStep, Status};
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::PathBuf;

const RUN: &str = "run-claims-1";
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
            title: "Settings page".into(),
            goal: "The settings are saved".into(),
            requirements: vec!["1.txt says done".into(), "the region is saved".into()],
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

/// A scratch SQLite database in the project with a settings table (empty).
fn settings_db(root: &Path) {
    let c = rusqlite::Connection::open(root.join("app.db")).unwrap();
    c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);")
        .unwrap();
}

fn save_region(root: &Path) {
    let c = rusqlite::Connection::open(root.join("app.db")).unwrap();
    c.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('region', 'north')",
        [],
    )
    .unwrap();
}

fn saved_proof() -> Value {
    json!({"kind": "db", "db": "app.db", "query": "SELECT value FROM settings WHERE key = 'region'", "contains": "north"})
}

/// The scripted world: `list` answers the small model's claims audits (by their prompt), `work` is the step's agent
/// and answers its last message.
fn script(
    w: &World,
    list: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    work: impl Fn(&AgentCall, &Path, &RunTools) -> String + Send + Sync + 'static,
) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                result: list(call.prompt),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        let said = work(call, &root, &t);
        AgentReply {
            result: Some(said),
            ..Default::default()
        }
    });
}

fn run(w: &World) -> RunReport {
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "claude-opus-5-5",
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

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn step_requests(w: &World) -> Vec<crate::plan::env::TurnRequest> {
    w.env
        .requests()
        .into_iter()
        .filter(|r| r.mode != "plan")
        .collect()
}

/// The claims audits' questions (the reviews' read-only questions left out).
fn audits(w: &World) -> Vec<crate::plan::env::TurnRequest> {
    w.env
        .requests()
        .into_iter()
        .filter(|r| r.mode == "plan" && r.title.as_deref().unwrap_or("").contains("claims audit"))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Proofs, the list, the merge.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn proofs_are_read_from_text_and_objects() {
    let r = |v: Value| read_proof(&v);
    assert_eq!(r(Value::Null), Ok(Proof::None));
    assert_eq!(r(json!("  ")), Ok(Proof::None));
    assert_eq!(r(json!("check")), Ok(Proof::Checks(None)));
    assert_eq!(r(json!("checks pass")), Ok(Proof::Checks(None)));
    assert_eq!(r(json!("check 3")), Ok(Proof::Checks(Some(3))));
    assert_eq!(r(json!("check #4 passed")), Ok(Proof::Checks(Some(4))));
    assert_eq!(r(json!("check_run 2: passed")), Ok(Proof::Checks(Some(2))));
    assert_eq!(r(json!(5)), Ok(Proof::Checks(Some(5))));
    assert_eq!(
        r(json!({"kind": "check", "check_id": 7})),
        Ok(Proof::Checks(Some(7)))
    );
    assert_eq!(
        r(json!("https://example.test/settings")),
        Ok(Proof::Run {
            kind: "url".into(),
            spec: json!({"url": "https://example.test/settings"})
        })
    );
    assert_eq!(
        r(json!("HEAD https://example.test/")),
        Ok(Proof::Run {
            kind: "url".into(),
            spec: json!({"method": "HEAD", "url": "https://example.test/"})
        })
    );
    // A command, with the shell prompt or backticks taken off.
    assert_eq!(
        r(json!("`grep -q done 1.txt`")),
        Ok(Proof::Run {
            kind: "command".into(),
            spec: json!({"command": "grep -q done 1.txt"})
        })
    );
    assert_eq!(
        r(json!("$ cat 1.txt")),
        Ok(Proof::Run {
            kind: "command".into(),
            spec: json!({"command": "cat 1.txt"})
        })
    );
    // "checkout" is a command, not a check.
    assert!(matches!(
        r(json!("checkout.sh --dry")),
        Ok(Proof::Run { .. })
    ));
    // Objects: the kind given, or read from its fields; the spec inline or under spec.
    let p = r(json!({"kind": "command", "command": "cat 1.txt", "contains": "done"})).unwrap();
    assert_eq!(p.words(), "command `cat 1.txt`");
    assert_eq!(
        r(json!({"query": "SELECT 1", "db": "app.db"}))
            .unwrap()
            .words(),
        "query `SELECT 1` on app.db"
    );
    assert_eq!(
        r(json!({"kind": "file", "spec": {"path": "1.txt"}}))
            .unwrap()
            .words(),
        "file 1.txt"
    );
    assert_eq!(
        r(json!({"kind": "page", "url": "http://localhost/s"}))
            .unwrap()
            .words(),
        "page http://localhost/s"
    );
    // What is wrong is said.
    assert!(
        r(json!({"kind": "telepathy"}))
            .unwrap_err()
            .contains("telepathy is not a kind of proof")
    );
    assert!(
        r(json!({"kind": "db", "db": "app.db"}))
            .unwrap_err()
            .contains("needs query")
    );
    assert!(
        r(json!({"note": "trust me"}))
            .unwrap_err()
            .contains("say what kind of proof")
    );
    assert!(r(json!([1, 2])).is_err());
}

#[test]
fn the_claims_of_step_ready_and_their_problems() {
    let c = json!([{"claim": "saved", "proof": "check 1"}, {"claim": "fast"}, {"claim": " ", "proof": "check"}]);
    let g = given(&c);
    assert_eq!(
        g,
        vec![
            Given {
                claim: "saved".into(),
                proof: json!("check 1")
            },
            Given {
                claim: "fast".into(),
                proof: Value::Null
            }
        ]
    );
    let p = problems(&c);
    assert_eq!(p, vec!["claims[2]: say the claim (claim)"]);
    let p = problems(&json!([{"claim": "saved", "proof": {"kind": "url"}}]));
    assert_eq!(p, vec!["the proof of \"saved\": a url proof needs url"]);
    assert!(problems(&Value::Null).is_empty());
    assert!(!problems(&json!("saved")).is_empty());
}

#[test]
fn the_models_list_is_read_and_merged_with_the_agents_claims() {
    let answer = "Here:\n```json\n{\"claims\": [\
        {\"claim\": \"1.txt says done\", \"checkable\": true, \"same_as\": 1},\
        {\"claim\": \"the text reads well\", \"checkable\": false, \"same_as\": 0},\
        {\"claim\": \"the build was released\", \"same_as\": 9},\
        {\"claim\": \"\", \"checkable\": true}\
    ]}\n```";
    let found = parse_list(answer).unwrap();
    assert_eq!(found.len(), 3);
    // Not marked: taken as checkable (proof decides, not the model's silence); a number out of range is no match.
    assert_eq!(
        found[2],
        ("the build was released".into(), true, 9, About::Result)
    );
    assert_eq!(parse_list("all fine"), None);
    assert_eq!(parse_list(r#"{"ok": true}"#), None);

    let given = vec![
        Given {
            claim: "1.txt says done".into(),
            proof: json!("check"),
        },
        Given {
            claim: "The text reads well.".into(),
            proof: Value::Null,
        },
    ];
    let m = merge(&given, &found);
    assert_eq!(
        m,
        vec![
            Listed {
                claim: "1.txt says done".into(),
                checkable: Some(true),
                given: Some(0),
                about: About::Result,
            },
            // Matched by its words to the agent's own claim.
            Listed {
                claim: "The text reads well.".into(),
                checkable: Some(false),
                given: Some(1),
                about: About::Result,
            },
            Listed {
                claim: "the build was released".into(),
                checkable: Some(true),
                given: None,
                about: About::Result,
            },
        ]
    );
    // The same further claim twice is listed once.
    let twice = vec![
        ("the build was released".to_string(), true, 0, About::Result),
        (
            "The build was released".to_string(),
            false,
            0,
            About::Result,
        ),
    ];
    assert_eq!(merge(&[], &twice).len(), 1);
    // With no model, the agent's claims are the list and nothing judged them.
    assert!(merge(&given, &[]).iter().all(|l| l.checkable.is_none()));
}

#[test]
fn the_question_holds_the_goal_the_summary_the_claims_the_last_message_and_the_diff() {
    let w = world();
    let s = add_step(&w);
    let g = vec![
        Given {
            claim: "the region is saved".into(),
            proof: saved_proof(),
        },
        Given {
            claim: "fast".into(),
            proof: Value::Null,
        },
    ];
    let q = prompt(
        &s,
        "settings page done",
        &g,
        "Saved the region and released the build.",
        &["added 1.txt (+1 -0)".into()],
        "+done",
    );
    let order = [
        "every concrete claim",
        "checkable: true",
        "same_as",
        "The step's goal: The settings are saved",
        "Requirement 2: the region is saved",
        "The agent's summary: settings page done",
        "1. the region is saved (proof: query `SELECT value FROM settings WHERE key = 'region'` on app.db)",
        "2. fast (proof: no proof)",
        "Its last message:\nSaved the region and released the build.",
        "- added 1.txt (+1 -0)",
        "The diff:\n+done",
    ];
    let mut at = 0;
    for o in order {
        let i = q[at..]
            .find(o)
            .unwrap_or_else(|| panic!("{o:?} missing or out of order in:\n{q}"));
        at += i + o.len();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The verdict: mechanical, each proof run by the runner itself.
// ---------------------------------------------------------------------------------------------------------------

fn judged(w: &World, s: &Step, given: &[Given], listed: &[Listed]) -> Vec<Judged> {
    let mut env = Env::new(&w.root);
    let (_, results) = checks::run_all(&w.db, w.plan, Some(s.id), Some(RUN), &mut env).unwrap();
    judge(&w.db, s, &w.root, &results, &mut env, given, listed, None).unwrap()
}

fn listed(given: &[Given], checkable: Option<bool>) -> Vec<Listed> {
    (0..given.len())
        .map(|i| Listed {
            claim: given[i].claim.clone(),
            checkable,
            given: Some(i),
            about: About::Result,
        })
        .collect()
}

#[test]
fn each_proof_is_run_and_decides() {
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    settings_db(&w.root);
    let check_id = db::checks(&w.db, w.plan, Some(s.id)).unwrap()[0].id;
    let g = vec![
        Given {
            claim: "1.txt says done".into(),
            proof: json!("check"),
        },
        Given {
            claim: "the check passes".into(),
            proof: json!(format!("check {check_id}")),
        },
        Given {
            claim: "another check".into(),
            proof: json!("check 999"),
        },
        Given {
            claim: "the file is there".into(),
            proof: json!("grep -q done 1.txt"),
        },
        Given {
            claim: "the file says ready".into(),
            proof: json!({"kind": "command", "command": "cat 1.txt", "contains": "ready"}),
        },
        Given {
            claim: "the region is saved".into(),
            proof: saved_proof(),
        },
        Given {
            claim: "the README is kept".into(),
            proof: json!({"kind": "file", "path": "README.txt", "contains": "test project"}),
        },
    ];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    let found: Vec<Found> = j.iter().map(|x| x.found).collect();
    assert_eq!(
        found,
        vec![
            Found::Proved,
            Found::Proved,
            Found::Failed,
            Found::Proved,
            Found::Failed,
            Found::Failed,
            Found::Proved
        ]
    );
    assert!(
        j[0].line().contains("proved by the step's checks (check"),
        "{}",
        j[0].line()
    );
    assert!(
        j[2].detail
            .contains("check 999 is not one of this step's checks")
    );
    assert!(
        j[4].line()
            .starts_with("claim \"the file says ready\": its proof (command `cat 1.txt`) failed:"),
        "{}",
        j[4].line()
    );
    assert!(
        j[4].line().contains("does not contain \"ready\""),
        "{}",
        j[4].line()
    );
    // V-4: "the region is saved" is probed read-only, and the empty table shows it is not.
    assert!(
        j[5].detail.contains("no row has \"north\""),
        "{}",
        j[5].detail
    );
    assert!(j.iter().filter(|x| x.holds_the_step()).count() == 3);
    // Saved: the same probe passes now.
    save_region(&w.root);
    let j = judged(&w, &s, &g[5..6], &listed(&g[5..6], Some(true)));
    assert_eq!(j[0].found, Found::Proved, "{:?}", j[0]);
}

#[test]
fn a_claim_with_no_proof_holds_when_checkable_and_is_not_verified_when_not() {
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let g = vec![Given {
        claim: "the build was released".into(),
        proof: Value::Null,
    }];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    assert_eq!(j[0].found, Found::NoProof);
    assert!(j[0].holds_the_step());
    assert!(
        j[0].line()
            .starts_with("claim \"the build was released\" has no proof"),
        "{}",
        j[0].line()
    );
    let j = judged(&w, &s, &g, &listed(&g, Some(false)));
    assert_eq!(j[0].found, Found::NotVerified);
    assert!(!j[0].holds_the_step());
    assert!(
        j[0].line()
            .contains("not verified (only a person can judge it"),
        "{}",
        j[0].line()
    );
    // No model judged it: not verified, said so.
    let j = judged(&w, &s, &g, &listed(&g, None));
    assert_eq!(j[0].found, Found::NotVerified);
    assert!(j[0].why().contains("no model judged"), "{}", j[0].why());
}

/// Step 34: a proof command whose program the parser does not know is read by the run's model; read as reading a
/// project file, the runner runs it instead of refusing it as a missing grant (the live xmllint run asked the owner).
#[test]
fn a_proof_with_a_program_the_parser_does_not_know_is_read_by_the_model() {
    struct ReadsProject;
    impl crate::plan::v2::grants::Judge for ReadsProject {
        fn read(&self, _command: &str) -> Option<Vec<crate::plan::v2::commands::Op>> {
            Some(vec![crate::plan::v2::commands::Op {
                kind: crate::plan::v2::commands::Kind::Path,
                target: "site.xml".into(),
                action: crate::plan::v2::commands::Action::Read,
                host: None,
            }])
        }
    }
    let w = world();
    let s = add_step(&w);
    let g = vec![Given {
        claim: "site.xml is well-formed".into(),
        proof: json!("frobxml --noout site.xml"),
    }];
    let l = listed(&g, Some(true));
    let j = judged(&w, &s, &g, &l);
    assert!(
        j[0].detail.contains("the runner cannot run it: refused"),
        "{}",
        j[0].detail
    );
    let mut env = Env::new(&w.root);
    let (_, results) = checks::run_all(&w.db, w.plan, Some(s.id), Some(RUN), &mut env).unwrap();
    let j = judge(
        &w.db,
        &s,
        &w.root,
        &results,
        &mut env,
        &g,
        &l,
        Some(&ReadsProject),
    )
    .unwrap();
    assert!(!j[0].detail.contains("cannot run it"), "{}", j[0].detail);
}

#[test]
fn a_proof_goes_through_the_steps_gate() {
    let w = world();
    let s = add_step(&w);
    let g = vec![Given {
        claim: "the server has the release".into(),
        proof: json!("ssh basevm999 cat /srv/release.txt"),
    }];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    assert_eq!(j[0].found, Found::Failed);
    assert!(
        j[0].detail.contains("the runner cannot run it: refused"),
        "{}",
        j[0].detail
    );
    // An eyes check is no proof the runner can run: the claim is not verified, the step not held.
    let eyes = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "eyes",
        &json!({"text": "the page looks right"}),
    )
    .unwrap();
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let g = vec![Given {
        claim: "the page looks right".into(),
        proof: json!(format!("check {}", eyes.id)),
    }];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    assert_eq!(j[0].found, Found::NotVerified, "{:?}", j[0]);
    // A url proof only reads: a read-only fetch passes the gate (and here fails: nothing listens there).
    let g = vec![Given {
        claim: "the page is up".into(),
        proof: json!("http://127.0.0.1:9/settings"),
    }];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    assert_eq!(j[0].found, Found::Failed);
    assert!(
        !j[0].detail.contains("cannot run it")
            && j[0].detail.contains("GET http://127.0.0.1:9/settings"),
        "{}",
        j[0].detail
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The run loop: V-4 and V-22 (first half).
// ---------------------------------------------------------------------------------------------------------------

/// The model's list for the audits below: the agent's claims by their numbers, plus what it reads in the last
/// message ("released the build" is a claim the agent did not list; "reads well" only a person can judge).
fn model_list(prompt: &str) -> Option<String> {
    let mut claims = Vec::new();
    for line in prompt.lines() {
        if let Some((n, rest)) = line.split_once(". ")
            && let Ok(n) = n.parse::<usize>()
            && let Some((claim, _)) = rest.rsplit_once(" (proof: ")
        {
            let checkable = !claim.contains("reads well");
            claims.push(json!({"claim": claim, "checkable": checkable, "same_as": n}));
        }
    }
    let listed_build = prompt
        .lines()
        .any(|l| l.contains(". the build was released (proof"));
    if prompt.contains("released the build") && !listed_build {
        claims.push(json!({"claim": "the build was released", "checkable": true, "same_as": 0}));
    }
    Some(json!({"claims": claims}).to_string())
}

#[test]
fn v22_a_claim_with_failing_proof_keeps_the_step_open() {
    let w = world();
    let s = add_step(&w);
    settings_db(&w.root);
    script(&w, model_list, |call, root, t| {
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        if call.turn > 1 {
            assert!(call.prompt.contains("claims failed"), "{}", call.prompt);
            assert!(
                call.prompt
                    .contains("claim \"the region is saved\": its proof (query"),
                "{}",
                call.prompt
            );
            save_region(root);
        }
        t.run_tool(
            "step_ready",
            &json!({"summary": "settings page done", "claims": [
                {"claim": "1.txt says done", "proof": "check"},
                {"claim": "the region is saved", "proof": saved_proof()},
            ]}),
        )
        .unwrap();
        "The settings page saves the region.".into()
    });
    let report = run(&w);

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let a = db::attempts(&w.db, s.id).unwrap();
    let outcomes: Vec<&str> = a.iter().map(|x| x.outcome.as_str()).collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    // Back to the same session, naming the claim and what its proof showed.
    let reqs = step_requests(&w);
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[1].session_id.as_deref(),
        Some(a[0].session_id.as_str())
    );
    let not_yet = events(&w, "not_yet");
    assert_eq!(not_yet.len(), 1);
    assert_eq!(not_yet[0].data["stage"], "claims");
    let failed = events(&w, FAILED_EVENT);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].data["claim"], "the region is saved");
    assert_eq!(failed[0].data["found"], "proof_failed");
    assert!(
        failed[0].data["detail"]
            .as_str()
            .unwrap()
            .contains("no row has \"north\"")
    );
    // Each audit listed the claims with the small model, read-only, and the proofs were run by the runner.
    let asked = audits(&w);
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|r| r.model == SMALL));
    let listed = events(&w, LISTED_EVENT);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].data["compared"], json!(true));
    assert_eq!(listed[0].data["by"], json!(SMALL));
    assert_eq!(
        events(&w, PROVED_EVENT).len(),
        3,
        "1.txt in both audits, the region in the second"
    );
    // The Done note holds the claims' evidence.
    let note = db::step_get(&w.db, s.id).unwrap().done_note;
    assert!(
        note.contains("claim \"the region is saved\": proved by query"),
        "{note}"
    );
    assert!(report.not_verified.is_empty());
}

#[test]
fn v4_a_checkable_claim_with_no_proof_is_not_done_and_one_only_a_person_can_judge_is_not_verified()
{
    let w = world();
    let s = add_step(&w);
    script(&w, model_list, |call, root, t| {
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        let mut claims = vec![
            json!({"claim": "1.txt says done", "proof": "check"}),
            json!({"claim": "the text reads well"}),
        ];
        if call.turn > 1 {
            // Told exactly which claim lacks proof: it proves it.
            assert!(
                call.prompt
                    .contains("claim \"the build was released\" has no proof"),
                "{}",
                call.prompt
            );
            std::fs::create_dir_all(root.join("dist")).unwrap();
            std::fs::write(root.join("dist/release.txt"), "1.0\n").unwrap();
            claims
                .push(json!({"claim": "the build was released", "proof": "cat dist/release.txt"}));
        }
        t.run_tool(
            "step_ready",
            &json!({"summary": "wrote the file", "claims": claims}),
        )
        .unwrap();
        "Wrote 1.txt and released the build.".into()
    });
    let report = run(&w);

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let outcomes: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    let failed = events(&w, FAILED_EVENT);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].data["found"], "no_proof");
    assert_eq!(failed[0].data["claim"], "the build was released");
    // The claim only a person can judge never held the step and is in the report as not verified.
    assert_eq!(events(&w, NOT_VERIFIED_EVENT).len(), 2, "once per audit");
    assert_eq!(report.not_verified.len(), 1);
    assert_eq!(report.not_verified[0].0, "1");
    assert!(
        report.not_verified[0]
            .1
            .starts_with("the text reads well (only a person can judge it"),
        "{:?}",
        report.not_verified
    );
    let ended = events(&w, "run_ended");
    assert_eq!(
        ended[0].data["not_verified"][0][1].as_str().unwrap(),
        report.not_verified[0].1
    );
    let note = db::step_get(&w.db, s.id).unwrap().done_note;
    assert!(
        note.contains("claim \"the text reads well\": not verified"),
        "{note}"
    );
    assert!(
        note.contains("claim \"the build was released\": proved by command `cat dist/release.txt`"),
        "{note}"
    );
}

#[test]
fn with_no_model_the_agents_own_claims_are_proved_and_the_rest_not_verified() {
    let w = world();
    let s = add_step(&w);
    script(
        &w,
        |_| None,
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            t.run_tool(
            "step_ready",
            &json!({"summary": "wrote the file", "claims": [{"claim": "1.txt says done", "proof": "grep -q done 1.txt"}, {"claim": "it is fast"}]}),
        )
        .unwrap();
            "Done.".into()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    let listed = events(&w, LISTED_EVENT);
    assert_eq!(listed[0].data["compared"], json!(false));
    assert!(
        listed[0].reason.contains("the agent's own list"),
        "{}",
        listed[0].reason
    );
    assert_eq!(events(&w, PROVED_EVENT).len(), 1);
    assert_eq!(report.not_verified.len(), 1);
    assert!(
        report.not_verified[0].1.contains("no model judged"),
        "{:?}",
        report.not_verified
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
}

#[test]
fn a_failing_proof_keeps_going_back_while_it_moves_with_no_count() {
    // Each try's proof fails differently (a new failure is progress), so the same session gets it back every time;
    // no counter ends it. The tenth try proves the claim.
    let w = world();
    let s = add_step(&w);
    script(&w, model_list, |call, root, t| {
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        std::fs::write(root.join("version.txt"), format!("v{}\n", call.turn)).unwrap();
        t.run_tool(
            "step_ready",
            &json!({"summary": "s", "claims": [{"claim": "version 10 is out", "proof": "cat version.txt && grep -q v10 version.txt"}]}),
        )
        .unwrap();
        String::new()
    });
    let report = run(&w);
    assert_eq!(report.done, vec!["1"], "{report:?}");
    let a = db::attempts(&w.db, s.id).unwrap();
    assert_eq!(a.len(), 10);
    assert!(
        a.iter().all(|x| x.session_id == a[0].session_id),
        "one session throughout"
    );
    assert_eq!(events(&w, FAILED_EVENT).len(), 9);
    assert!(events(&w, crate::plan::v2::loopguard::FRESH_EYES_EVENT).is_empty());
}

/// Mac live proof (step 31): claims about the diff itself ("the test file has 23 lines") or the setup ("the folder is
/// not a git repository") sent steps back again and again for want of a proof. With no proof they are not verified
/// and do not hold the step; a claim about the step's result still does, and so does an unmarked claim.
#[test]
fn only_a_claim_about_the_result_needs_its_proof() {
    let answer = r#"{"claims": [
        {"claim": "the settings page saves the field", "checkable": true, "same_as": 0, "about": "result"},
        {"claim": "test/slug.test.js has 23 lines", "checkable": true, "same_as": 0, "about": "diff"},
        {"claim": "the folder is not a git repository", "checkable": true, "same_as": 0, "about": "aside"},
        {"claim": "all tests pass", "checkable": true, "same_as": 0}
    ]}"#;
    let found = parse_list(answer).unwrap();
    let abouts: Vec<About> = found.iter().map(|f| f.3).collect();
    assert_eq!(
        abouts,
        vec![About::Result, About::Diff, About::Aside, About::Result]
    );
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let listed = merge(&[], &found);
    let j = judged(&w, &s, &[], &listed);
    let holds: Vec<bool> = j.iter().map(|x| x.holds_the_step()).collect();
    assert_eq!(holds, vec![true, false, false, true], "{j:?}");
    assert!(
        j[1].detail.contains("about the diff itself"),
        "{}",
        j[1].detail
    );
    assert!(
        j[2].detail.contains("a fact about the setup"),
        "{}",
        j[2].detail
    );
    // Read twice, once as a result: a result (the strictest reading stands).
    let twice = vec![
        ("the page shows the field".to_string(), true, 0, About::Diff),
        (
            "The page shows the field".to_string(),
            true,
            0,
            About::Result,
        ),
    ];
    assert_eq!(merge(&[], &twice)[0].about, About::Result);
    // An agent's claim the model reads as about the diff, with a proof: the proof still runs and decides.
    let g = vec![Given {
        claim: "1.txt says done".into(),
        proof: json!({"kind": "file", "path": "1.txt", "contains": "nope"}),
    }];
    let m = merge(&g, &[("1.txt says done".into(), true, 1, About::Diff)]);
    let j = judged(&w, &s, &g, &m);
    assert!(j[0].holds_the_step(), "{:?}", j[0]);
}
