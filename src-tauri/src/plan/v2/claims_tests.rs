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
/// The checker session's model: the run's (no review model set, the steps name none).
const CHECKER: &str = "claude-opus-5-5";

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
    judge(
        &w.db, s, &w.root, &results, &mut env, given, listed, "", None,
    )
    .unwrap()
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
    // Step 48: only the proofs that ran and failed hold the step; "check 999" is no check of this step, a proof the
    // runner cannot run, which goes to the judge as not verified.
    assert!(j.iter().filter(|x| x.holds_the_step()).count() == 2);
    assert!(j[2].unrunnable() && !j[2].holds_the_step());
    // Saved: the same probe passes now.
    save_region(&w.root);
    let j = judged(&w, &s, &g[5..6], &listed(&g[5..6], Some(true)));
    assert_eq!(j[0].found, Found::Proved, "{:?}", j[0]);
}

#[test]
fn a_claim_with_no_proof_is_for_the_judge_and_never_holds_the_step_by_itself() {
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let g = vec![Given {
        claim: "the build was released".into(),
        proof: Value::Null,
    }];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    assert_eq!(j[0].found, Found::NoProof);
    // Step 48: a missing proof is an opinion's matter; the judge decides, it does not hold the step mechanically.
    assert!(!j[0].holds_the_step());
    assert_eq!(j[0].not_verified_why(), "no proof given");
    assert!(
        j[0].line()
            .starts_with("claim \"the build was released\": no proof given (unproved)"),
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
        "",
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
/// The run judge's step verdict (step 48): sends back a claim with no proof that can be checked, else decides the
/// step is done. Other read-only questions get the model's claim list.
fn judge_or_list(prompt: &str) -> Option<String> {
    if !prompt.contains("Decide from the evidence whether the step is done") {
        return model_list(prompt);
    }
    let answer = if prompt.contains("not verified: the build was released (no proof given)") {
        json!({"verdict": "send_back", "what": "give a proof that the build was released",
               "rests_on": "the claim has no proof, and a release can be checked"})
    } else {
        json!({"verdict": "decided", "answer": "done", "why": "every checkable claim is proved"})
    };
    Some(answer.to_string())
}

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
    // Each audit listed the claims as the first question of the step's checker session (PLAN-SLIM step 6: on the
    // checker's model, the run's here), read-only, and the proofs were run by the runner.
    let asked = audits(&w);
    assert_eq!(asked.len(), 2);
    assert!(
        asked
            .iter()
            .all(|r| r.model == CHECKER && r.session_id.is_none())
    );
    let listed = events(&w, LISTED_EVENT);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].data["compared"], json!(true));
    assert_eq!(listed[0].data["by"], json!(CHECKER));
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
    // Step 48: the judge reads the proofless claim and sends it back; once proved, it lets the step be done.
    script(&w, judge_or_list, |call, root, t| {
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        let mut claims = vec![
            json!({"claim": "1.txt says done", "proof": "check"}),
            json!({"claim": "the text reads well"}),
        ];
        if call.turn > 1 {
            // Told exactly which claim lacks proof, and only to prove it (not to redo the work): it proves it.
            assert!(
                call.prompt
                    .contains("unproved: the build was released (no proof given)")
                    && call.prompt.contains("Do not redo the work"),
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
    // The proofless claim is one quiet line, not a failed claim.
    assert!(events(&w, FAILED_EVENT).is_empty());
    let none = events(&w, NO_PROOF_EVENT);
    assert_eq!(none.len(), 1);
    assert_eq!(none[0].data["claims"][0]["claim"], "the build was released");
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
    let found: Vec<Found> = j.iter().map(|x| x.found).collect();
    assert_eq!(
        found,
        vec![
            Found::NoProof,
            Found::NotVerified,
            Found::NotVerified,
            Found::NoProof
        ],
        "{j:?}"
    );
    assert!(j.iter().all(|x| !x.holds_the_step()), "{j:?}");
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

/// Linux pass retro (step 37): "Check N passed" with no proof was failed for want of one although stage a ran the
/// check and saw it pass. A claim naming the step's checks is judged by them (by id, else by place in the step).
#[test]
fn a_claim_naming_the_steps_checks_is_judged_by_them() {
    let w = world();
    let s = add_step(&w);
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": "2.txt", "contains": "two"}),
    )
    .unwrap();
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let ids: Vec<i64> = db::checks(&w.db, w.plan, Some(s.id))
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    let none = |c: &str| Given {
        claim: c.into(),
        proof: Value::Null,
    };
    let g = vec![
        none("Check 1 passed"),
        none(&format!("check #{} passes", ids[0])),
        none("check 2 passed"),
        none("All checks pass"),
        none("the health check passes"),
    ];
    let j = judged(&w, &s, &g, &listed(&g, Some(true)));
    let found: Vec<Found> = j.iter().map(|x| x.found).collect();
    // Check 1 (by place) and the id pass; check 2 (2.txt missing) fails, so "all checks" fails too; a claim that only
    // names some check is no claim about the step's checks and still needs its proof.
    assert_eq!(
        found,
        vec![
            Found::Proved,
            Found::Proved,
            Found::Failed,
            Found::Failed,
            Found::NoProof
        ],
        "{j:?}"
    );
    assert!(j[0].proof.starts_with("check "), "{}", j[0].proof);
    std::fs::write(w.root.join("2.txt"), "two\n").unwrap();
    let j = judged(&w, &s, &g[2..4], &listed(&g[2..4], Some(true)));
    assert!(j.iter().all(|x| x.found == Found::Proved), "{j:?}");
}

/// Linux pass retro (step 37): claims about the runner's own state were asked for proof. They are listed, not judged.
#[test]
fn a_claim_about_the_runner_itself_is_not_judged() {
    let answer = r#"{"claims": [
        {"claim": "the runner will now check the step", "checkable": true, "same_as": 0, "about": "runner"},
        {"claim": "the step was submitted", "checkable": true, "same_as": 0},
        {"claim": "step_ready was called with two claims", "checkable": true, "same_as": 0, "about": "result"},
        {"claim": "the settings page saves the field", "checkable": true, "same_as": 0, "about": "result"}
    ]}"#;
    let found = parse_list(answer).unwrap();
    assert_eq!(found[0].3, About::Runner);
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let listing = Listing {
        claims: merge(&[], &found),
        by: "test".into(),
        compared: true,
        cost: 0.0,
    };
    let j = judged(&w, &s, &[], &listing.claims);
    assert_eq!(j.len(), 1, "{j:?}");
    assert_eq!(j[0].claim, "the settings page saves the field");
    // With a proof given it is run as any other.
    let g = vec![Given {
        claim: "the step was submitted".into(),
        proof: json!("check"),
    }];
    let jj = judged(&w, &s, &g, &listed(&g, Some(true)));
    assert_eq!(jj[0].found, Found::Proved);
    record(&w.db, w.plan, RUN, &s, &listing, &j).unwrap();
    let e = events(&w, LISTED_EVENT);
    assert!(
        e[0].reason
            .contains("3 about the runner itself, not judged"),
        "{}",
        e[0].reason
    );
    assert!(
        prompt(&s, "", &[], "", &[], "").contains("\"runner\" when it is only about the runner")
    );
}

fn judged_with(w: &World, s: &Step, given: &[Given], listed: &[Listed], held: &str) -> Vec<Judged> {
    let mut env = Env::new(&w.root);
    let (_, results) = checks::run_all(&w.db, w.plan, Some(s.id), Some(RUN), &mut env).unwrap();
    judge(
        &w.db, s, &w.root, &results, &mut env, given, listed, held, None,
    )
    .unwrap()
}

fn one(claim: &str, checkable: Option<bool>, about: About) -> Vec<Listed> {
    vec![Listed {
        claim: claim.into(),
        checkable,
        given: None,
        about,
    }]
}

/// Linux pass retro (step 38): the same claim was "not verified" in one round and "failed" in the next. A claim keeps
/// the reading an earlier round of the step judged it on.
#[test]
fn a_claim_keeps_its_first_reading_across_rounds() {
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let listing = |l: Vec<Listed>| Listing {
        claims: l,
        by: "test".into(),
        compared: true,
        cost: 0.0,
    };
    // Round 1: read as about the diff, not verified.
    let r1 = one("greet.sh has three lines", Some(true), About::Diff);
    let j1 = judged(&w, &s, &[], &r1);
    assert_eq!(j1[0].found, Found::NotVerified);
    record(&w.db, w.plan, RUN, &s, &listing(r1), &j1).unwrap();
    // Round 2: the model reads the same claim as a result; the first reading holds.
    let mut r2 = one("Greet.sh has three lines", Some(true), About::Result);
    let e = earlier(&w.db, RUN, s.id).unwrap();
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].about, Some(About::Diff));
    hold_readings(&mut r2, &e);
    assert_eq!(r2[0].about, About::Diff);
    assert_eq!(judged(&w, &s, &[], &r2)[0].found, Found::NotVerified);
    // Another claim is read as it comes.
    let mut r3 = one("the region is saved", Some(true), About::Result);
    hold_readings(&mut r3, &e);
    assert_eq!(r3[0].about, About::Result);
}

/// Linux pass retro (step 38): claims the held diff proves were left not verified. One that quotes what the diff shows
/// is proved by it; one whose quote is not in it stays not verified.
#[test]
fn a_diff_claim_quoting_the_held_diff_is_proved_by_it() {
    let w = world();
    let s = add_step(&w);
    std::fs::write(w.root.join("1.txt"), "done\n").unwrap();
    let held = "+++ b/greet.sh\n+# zl greeting\n+echo \"hello\"\n";
    let j = judged_with(
        &w,
        &s,
        &[],
        &one(
            "greet.sh has `# zl greeting` on line 2",
            Some(true),
            About::Diff,
        ),
        held,
    );
    assert_eq!(j[0].found, Found::Proved, "{j:?}");
    assert!(
        j[0].detail.contains("the held diff shows `# zl greeting`"),
        "{}",
        j[0].detail
    );
    let j = judged_with(
        &w,
        &s,
        &[],
        &one("greet.sh says \"goodbye\"", Some(true), About::Diff),
        held,
    );
    assert_eq!(j[0].found, Found::NotVerified, "{j:?}");
    // A result claim is never proved by quoting the diff: it needs its proof.
    let j = judged_with(
        &w,
        &s,
        &[],
        &one("the script prints \"hello\"", Some(true), About::Result),
        held,
    );
    assert_eq!(j[0].found, Found::NoProof, "{j:?}");
}

/// Linux pass retro (step 38): the same unrunnable proof was sent back again after the runner had named the cause.
/// Step 48: it never holds the step by itself (the judge reads it); named once, it is kept as not verified the next
/// round. A proof that ran and failed holds every round.
#[test]
fn an_unrunnable_proof_never_holds_and_is_named_once() {
    let w = world();
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "1".into(),
            title: "No checks".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let listing = |l: Vec<Listed>| Listing {
        claims: l,
        by: "test".into(),
        compared: true,
        cost: 0.0,
    };
    let g = vec![
        Given {
            claim: "the step's work is right".into(),
            proof: json!("check"),
        },
        Given {
            claim: "the README says ready".into(),
            proof: json!({"kind": "file", "path": "README.txt", "contains": "ready"}),
        },
    ];
    let l = listed(&g, Some(true));
    let mut j1 = judged(&w, &s, &g, &l);
    assert!(j1[0].unrunnable() && !j1[1].unrunnable(), "{j1:?}");
    said_once(&mut j1, &earlier(&w.db, RUN, s.id).unwrap());
    assert!(!j1[0].holds_the_step() && j1[1].holds_the_step(), "{j1:?}");
    record(&w.db, w.plan, RUN, &s, &listing(l.clone()), &j1).unwrap();
    let mut j2 = judged(&w, &s, &g, &l);
    said_once(&mut j2, &earlier(&w.db, RUN, s.id).unwrap());
    assert_eq!(j2[0].found, Found::NotVerified, "{:?}", j2[0]);
    assert!(
        j2[0].detail.starts_with(
            "the runner already said it cannot check this proof (this step has no check"
        ),
        "{}",
        j2[0].detail
    );
    assert!(
        j2[1].holds_the_step(),
        "a proof that ran and failed still holds: {:?}",
        j2[1]
    );
}

/// Step 39 in a run: the spec reviewer names the total as less than the split claimed; the runner sends the step back
/// once asking only for a proof of the gap; the agent gives a proof per file and the step is done.
#[test]
fn v39_a_partial_proof_sends_the_step_back_with_the_gap() {
    let w = world();
    let s = add_step(&w);
    script(
        &w,
        |prompt| {
            if prompt.contains("item by item") {
                let gaps = if prompt.contains("cat a.txt b.txt | wc -l") {
                    json!([{"claim": "a.txt has 1 line and b.txt 2", "missing": "each file's count"}])
                } else {
                    json!([])
                };
                return Some(json!({"requirements": [{"n": 1, "met": true, "why": "1.txt is written"}], "gaps": gaps}).to_string());
            }
            if prompt.contains("Decide from the evidence whether the step is done") {
                let partial = prompt.contains("the proof shows less than the claim");
                return Some(if partial {
                    json!({"verdict": "send_back", "what": "give each file's count",
                           "rests_on": "the spec review: the proof shows only the total"})
                } else {
                    json!({"verdict": "decided", "answer": "done", "why": "each count is proved"})
                }
                .to_string());
            }
            model_list(prompt)
        },
        |call, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            std::fs::write(root.join("a.txt"), "1\n").unwrap();
            std::fs::write(root.join("b.txt"), "1\n2\n").unwrap();
            let proof = if call.turn > 1 {
                assert!(
                    call.prompt.contains(
                        "unproved: spec review: the proof shows less than the claim \"a.txt has 1 line and b.txt 2\": each file's count"
                    ) && call.prompt.contains("Do not redo the work"),
                    "{}",
                    call.prompt
                );
                "wc -l < a.txt; wc -l < b.txt"
            } else {
                "cat a.txt b.txt | wc -l"
            };
            t.run_tool(
                "step_ready",
                &json!({"summary": "split", "claims": [
                    {"claim": "1.txt says done", "proof": "check"},
                    {"claim": "a.txt has 1 line and b.txt 2", "proof": proof},
                ]}),
            )
            .unwrap();
            "Split the lines.".into()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"], "{report:?}");
    let outcomes: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    // No proof failed: the gap came from the spec reviewer, the one request for a proof from the runner.
    assert!(events(&w, FAILED_EVENT).is_empty());
    assert_eq!(events(&w, PROOF_ASKED_EVENT).len(), 1);
    // The better proof covered it: the judge sent nothing back.
    assert!(
        events(&w, crate::plan::v2::run::JUDGE_VERDICT_EVENT)
            .iter()
            .all(|e| e.data["verdict"] != "send_back")
    );
}

/// Dirova 2026-12-17: the proof request is made once per step. When the agent answers it without a better proof, the
/// gap goes to the plan's judge as unproved (to check in the code), never as "nothing that fails", and the runner does
/// not ask again.
#[test]
fn an_unproved_gap_is_asked_once_then_goes_to_the_judge_as_unproved() {
    let w = world();
    let s = add_step(&w);
    script(
        &w,
        |prompt| {
            if prompt.contains("item by item") {
                return Some(json!({"requirements": [{"n": 1, "met": true, "why": "1.txt is written"}],
                    "gaps": [{"claim": "the screen opens", "missing": "the route was never opened"}]}).to_string());
            }
            if prompt.contains("Decide from the evidence whether the step is done") {
                // Only a verdict question that lists the gap as unproved is answered "report".
                let unproved = prompt.contains("Unproved (results the agent claimed")
                    && prompt.contains(
                        "- spec review: the proof shows less than the claim \"the screen opens\"",
                    );
                return Some(if unproved {
                    json!({"verdict": "report", "line": "the screen route is in the code; not opened"})
                } else {
                    json!({"verdict": "decided", "answer": "done", "why": "nothing unproved"})
                }.to_string());
            }
            model_list(prompt)
        },
        |call, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            if call.turn > 1 {
                assert!(
                    call.prompt.contains("Do not redo the work"),
                    "{}",
                    call.prompt
                );
            }
            t.run_tool(
                "step_ready",
                &json!({"summary": "screen", "claims": [
                    {"claim": "1.txt says done", "proof": "check"},
                    {"claim": "the screen opens", "proof": "cat 1.txt"},
                ]}),
            )
            .unwrap();
            "Built the screen.".into()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"], "{report:?}");
    let outcomes: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    assert_eq!(events(&w, PROOF_ASKED_EVENT).len(), 1, "asked once only");
    let verdicts: Vec<String> = events(&w, crate::plan::v2::run::JUDGE_VERDICT_EVENT)
        .iter()
        .map(|e| e.data["verdict"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(verdicts, vec!["report"]);
}

/// The verdict question of the dirova scenarios below: "report" only when the question lists `unproved` under
/// Unproved, else "done" (what the runner accepted before).
fn judge_on_unproved(prompt: &str, unproved: &str) -> Option<String> {
    let listed =
        prompt.contains("Unproved (results the agent claimed") && prompt.contains(unproved);
    Some(
        if listed {
            json!({"verdict": "report", "line": "left for the owner's report"})
        } else {
            json!({"verdict": "decided", "answer": "done", "why": "nothing unproved"})
        }
        .to_string(),
    )
}

fn outcomes_of(w: &World, s: &Step) -> Vec<String> {
    db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect()
}

fn verdicts_of(w: &World) -> Vec<String> {
    events(w, crate::plan::v2::run::JUDGE_VERDICT_EVENT)
        .iter()
        .map(|e| e.data["verdict"].as_str().unwrap_or("").to_string())
        .collect()
}

/// Dirova run, 0.1.107/0.1.108 (PLAN-CHAT-EXIT step 3): the step's agent ran a check and it failed ("FAIL HTTP: GET
/// /hr/me ... route_not_found", "44 passed, 2 failed"); it said so in a claim with no proof, the listing model read it
/// as a setup fact ("they predate this step") and the step was accepted. A test or check the step reports failing is
/// never set aside: the step goes back once asking only for that one to pass, then the judge gets it as unproved.
#[test]
fn dirova_a_check_the_step_reports_failing_holds_it_once_then_goes_to_the_judge_as_unproved() {
    let w = world();
    let s = add_step(&w);
    let failing = "test-staff.php gave 44 passed, 2 failed (FAIL HTTP: GET /hr/me gives the staff user's own \
                   record, status 404 route_not_found); this predates the step";
    script(
        &w,
        |prompt| {
            if prompt.contains("Decide from the evidence whether the step is done") {
                return judge_on_unproved(prompt, "a failing test or check the step reported");
            }
            // The listing model reads the failure as a fact about the setup, as in the run.
            let mut list: Value = serde_json::from_str(&model_list(prompt)?).ok()?;
            for c in list["claims"].as_array_mut()? {
                if c["claim"].as_str().unwrap_or("").contains("predates") {
                    c["about"] = json!("aside");
                }
            }
            Some(list.to_string())
        },
        move |call, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            if call.turn > 1 {
                assert!(
                    call.prompt
                        .contains("a failing test or check the step reported: make it pass")
                        && call.prompt.contains("make only that one pass")
                        && call.prompt.contains("Do not redo the work"),
                    "{}",
                    call.prompt
                );
            }
            t.run_tool(
                "step_ready",
                &json!({"summary": "HR records", "claims": [
                    {"claim": "1.txt says done", "proof": "check"},
                    {"claim": failing},
                ]}),
            )
            .unwrap();
            "Built the HR records.".into()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"], "{report:?}");
    assert_eq!(
        outcomes_of(&w, &s),
        vec!["not_yet", "done"],
        "sent back once"
    );
    assert_eq!(events(&w, PROOF_ASKED_EVENT).len(), 1, "asked once only");
    assert_eq!(
        verdicts_of(&w),
        vec!["report"],
        "the judge read it as unproved"
    );
    assert!(failure_claim(failing));
    assert!(!failure_claim("test-pwa: 12 passed, 0 failed"));
    assert!(!failure_claim(
        "a staff user cannot read another's record (404)"
    ));
}

/// Dirova run, step 40 (PLAN-CHAT-EXIT step 3): the step's own check ended "not a pass or fail" (an eyes check) and
/// the step was accepted with nothing else asked. A check with no pass or fail goes back once asking only for a proof
/// of it, then to the judge as unproved; it still goes on the review list (the run never waits for eyes).
#[test]
fn dirova_a_check_with_no_pass_or_fail_is_asked_once_then_goes_to_the_judge_as_unproved() {
    let w = world();
    let s = add_step(&w);
    let eyes = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "eyes",
        &json!({"text": "the shell opens offline with a clear offline state"}),
    )
    .unwrap();
    let line = format!("check {} (the shell opens offline", eyes.id);
    let asked = line.clone();
    script(
        &w,
        move |prompt| {
            if prompt.contains("Decide from the evidence whether the step is done") {
                return judge_on_unproved(prompt, &format!("- {line}"));
            }
            model_list(prompt)
        },
        move |call, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            if call.turn > 1 {
                assert!(
                    call.prompt.contains(&format!("unproved: {asked}"))
                        && call.prompt.contains("not a pass or fail")
                        && call.prompt.contains("Do not redo the work"),
                    "{}",
                    call.prompt
                );
            }
            t.run_tool(
                "step_ready",
                &json!({"summary": "offline shell", "claims": [{"claim": "1.txt says done", "proof": "check"}]}),
            )
            .unwrap();
            "Built the offline shell.".into()
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"], "{report:?}");
    assert_eq!(
        outcomes_of(&w, &s),
        vec!["not_yet", "done"],
        "sent back once"
    );
    assert_eq!(events(&w, PROOF_ASKED_EVENT).len(), 1, "asked once only");
    assert_eq!(
        verdicts_of(&w),
        vec!["report"],
        "the judge read it as unproved"
    );
}

/// Dirova 2026-12-17: a claim that a screen, route or report exists is a result even when the listing model calls it
/// "diff" (and even when the diff holds its words): it needs its proof. A plain code fact stays about the diff.
#[test]
fn a_feature_claim_read_as_diff_is_a_result() {
    assert!(feature_claim("the /app/accounts screen exists with tabs"));
    assert!(feature_claim("six reports built"));
    assert!(feature_claim("HR screen implemented"));
    assert!(!feature_claim("migrations.php has 41 more lines"));
    assert!(!feature_claim("the helper was renamed to `dv_total`"));
    let w = world();
    let s = add_step(&w);
    let g = vec![Given {
        claim: "the `accounts` screen exists".into(),
        proof: Value::Null,
    }];
    let mut l = listed(&g, Some(true));
    l[0].about = About::Diff;
    let j = judged(&w, &s, &g, &l);
    assert_eq!(j[0].found, Found::NoProof, "{:?}", j[0]);
    assert_eq!(j[0].about, About::Result);
    // A code fact read as diff is still set aside as the diff's matter.
    let g = vec![Given {
        claim: "migrations.php has 41 more lines".into(),
        proof: Value::Null,
    }];
    let mut l = listed(&g, Some(true));
    l[0].about = About::Diff;
    let j = judged(&w, &s, &g, &l);
    assert_eq!(j[0].found, Found::NotVerified, "{:?}", j[0]);
}

/// A step's page check reads the page with the machine's test browser: the runner takes it from its environment
/// (Windows 2026-12-10, b7 php-guestbook: every page proof failed with "no test browser here" on every machine).
#[test]
fn a_page_check_reads_with_the_test_browser_the_machine_gives() {
    let w = world();
    *w.env.page_text.lock().unwrap() = Some("Guestbook\nPage 1 of 2".into());
    let s = add_step(&w);
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "page",
        &json!({"url": "http://localhost:4300/", "contains": "Page 1 of 2"}),
    )
    .unwrap();
    script(
        &w,
        |_| None,
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            t.run_tool("step_ready", &json!({"summary": "paged the guestbook"}))
                .unwrap();
            "Done.".into()
        },
    );
    let report = run(&w);
    let said = format!("{:?}", db::timeline_of_run(&w.db, RUN).unwrap());
    assert!(!said.contains("no test browser here"), "{said}");
    assert_eq!(report.done, vec!["1"], "{said}");
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
}

fn one_judged(claim: &str, found: Found) -> Judged {
    Judged {
        claim: claim.into(),
        proof: if found == Found::Proved {
            "check 1".into()
        } else {
            "none".into()
        },
        found,
        detail: if found == Found::Proved {
            "check 1 passed".into()
        } else {
            String::new()
        },
        about: About::Result,
        checkable: Some(true),
    }
}

/// Bank b10 live run (Mac, 2026-12-13): every step wrote 5 to 9 "claim_failed ... has no proof: give one the runner
/// can run" lines, worded for the agent, although a claim with no proof never holds the step and the line was sent
/// nowhere. Claims with no proof are one line per step now, not a failure; proved claims keep their own lines, and
/// a later round of the step still reads each claim as it was read first.
#[test]
fn claims_with_no_proof_are_one_quiet_line_per_step() {
    let w = world();
    let s = add_step(&w);
    let list = |c: &str| Listed {
        claim: c.into(),
        checkable: Some(true),
        given: None,
        about: About::Result,
    };
    let listing = Listing {
        claims: vec![
            list("1.txt says done"),
            list("GET /health answers ok"),
            list("the port defaults to 4310"),
        ],
        by: "small".into(),
        compared: true,
        cost: 0.0,
    };
    let all = vec![
        one_judged("1.txt says done", Found::Proved),
        one_judged("GET /health answers ok", Found::NoProof),
        one_judged("the port defaults to 4310", Found::NoProof),
    ];
    record(&w.db, w.plan, RUN, &s, &listing, &all).unwrap();
    assert!(events(&w, FAILED_EVENT).is_empty());
    assert_eq!(events(&w, PROVED_EVENT).len(), 1);
    let quiet = events(&w, NO_PROOF_EVENT);
    assert_eq!(quiet.len(), 1);
    assert!(
        quiet[0]
            .reason
            .starts_with("step 1: 2 claims came without a proof"),
        "{}",
        quiet[0].reason
    );
    assert!(
        !quiet[0].reason.contains(HOLDS_NOTHING) && quiet[0].reason.contains("(unproved)"),
        "{}",
        quiet[0].reason
    );
    assert!(
        !quiet[0].reason.contains("give one the runner"),
        "{}",
        quiet[0].reason
    );
    let back = earlier(&w.db, RUN, s.id).unwrap();
    let no_proof: Vec<&str> = back
        .iter()
        .filter(|e| e.found == "no_proof")
        .map(|e| e.claim.as_str())
        .collect();
    assert_eq!(
        no_proof,
        vec!["GET /health answers ok", "the port defaults to 4310"]
    );
    assert!(back.iter().all(|e| e.about == Some(About::Result)));
    // The step's evidence (the plan file's "Checked by the runner" line) has one line for them too.
    let lines = evidence(&all);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[1].starts_with("2 claims came without a proof"),
        "{lines:?}"
    );
}
