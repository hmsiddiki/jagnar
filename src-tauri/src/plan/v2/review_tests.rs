//! The spec and quality reviews: the items, the reviewers' answers read and judged mechanically, the reproducing pass
//! run by the runner, and the run loop (V-5 drift, V-16 a missing requirement holds while a remark does not, V-22
//! second half: a critical finding that cannot be reproduced goes to the report), with a scripted agent in a temp
//! folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::turn::Controls;
use crate::plan::v2::db::{Decision, NewStep, Status};
use crate::plan::v2::run::{RunConfig, RunReport, run_plan};
use crate::plan::v2::tools::RunTools;
use std::path::PathBuf;

const RUN: &str = "run-review-1";
const MODEL: &str = "claude-opus-5-5";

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

fn wnmp_brief(w: &World) {
    let brief = Brief {
        goal: "A settings page for the shop".into(),
        design: vec![Decision {
            text: "WNMP serves the site".into(),
            why: "the owner's server runs WNMP".into(),
        }],
        not_doing: vec!["no own web server".into()],
        constraints: vec!["plain PHP".into()],
        ..Default::default()
    };
    db::plan_set_brief(&w.db, w.plan, &brief).unwrap();
}

fn add_step(w: &World, requirements: &[&str]) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "1".into(),
            title: "Settings page".into(),
            goal: "The settings are saved".into(),
            requirements: requirements.iter().map(|r| r.to_string()).collect(),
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

/// The scripted world: `reviewer` answers the read-only questions by their title (the claims audit, the spec review,
/// the quality review, the reproducing pass) and prompt; `work` is the step's agent.
fn script(
    w: &World,
    reviewer: impl Fn(&str, &str) -> Option<String> + Send + Sync + 'static,
    work: impl Fn(&AgentCall, &Path, &RunTools) + Send + Sync + 'static,
) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                result: reviewer(call.title.unwrap_or(""), call.prompt),
                ..Default::default()
            };
        }
        let step = db::steps(&db, plan)
            .unwrap()
            .into_iter()
            .find(|s| s.status == Status::Working)
            .unwrap();
        let t = RunTools::new(db.clone(), &root, RUN, step.id, call.session_id).unwrap();
        work(call, &root, &t);
        AgentReply {
            result: Some("Done.".into()),
            ..Default::default()
        }
    });
}

fn ready(t: &RunTools) {
    t.run_tool("step_ready", &json!({"summary": "settings page done", "claims": [{"claim": "1.txt says done", "proof": "check"}]}))
        .unwrap();
}

fn run(w: &World) -> RunReport {
    let cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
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

fn asked(w: &World, title: &str) -> Vec<crate::plan::env::TurnRequest> {
    w.env
        .requests()
        .into_iter()
        .filter(|r| r.mode == "plan" && r.title.as_deref().unwrap_or("").contains(title))
        .collect()
}

fn work_with(paths: &[&str], diff: &str) -> Work {
    Work {
        paths: paths.iter().map(|p| p.to_string()).collect(),
        diff_text: diff.into(),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The spec review: items, the answer, the mechanical verdict.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_items_are_the_numbered_requirements_or_the_goal() {
    let w = world();
    let s = add_step(&w, &["1.txt says done", " ", "the region is saved"]);
    assert_eq!(items(&s), vec!["1.txt says done", "the region is saved"]);
    let mut s = Step {
        requirements: Vec::new(),
        ..s
    };
    assert_eq!(items(&s), vec!["The settings are saved"]);
    s.goal = String::new();
    // A plain Jagnar-format step (no Goal, no numbered requirements): its own lines, else its title (the Linux pass
    // retro: the review said there was nothing to review against).
    s.details = vec![
        "  - Write `greet.sh` that prints hello".into(),
        "  - Skipped: needs step 2".into(),
        "  ".into(),
        "  - Add a comment line".into(),
    ];
    assert_eq!(
        items(&s),
        vec!["Write `greet.sh` that prints hello", "Add a comment line"]
    );
    s.details.clear();
    assert_eq!(items(&s), vec![s.title.clone()]);
    s.title = String::new();
    assert!(items(&s).is_empty());
    // Nothing to review against: no model is asked.
    let setup = TurnSetup::default();
    let spec = spec_review(
        &handover::Checker::new(&w.env, &setup, MODEL, ""),
        &w.db,
        &w.root,
        &Brief::default(),
        &s,
        &mut crate::plan::v2::checks::Env::new(&w.root),
        &Work::default(),
    )
    .unwrap();
    assert!(
        spec.skipped && spec.holds().is_empty() && spec.report().is_empty(),
        "{spec:?}"
    );
    assert!(w.env.requests().is_empty());
}

#[test]
fn the_question_holds_the_brief_the_requirements_and_the_diff_in_order() {
    let w = world();
    wnmp_brief(&w);
    let s = add_step(&w, &["1.txt says done", "the region is saved"]);
    let brief = db::plan_get(&w.db, w.plan).unwrap().brief;
    let work = Work {
        summary: "settings page done".into(),
        diff_lines: vec!["added start-server.bat (+1 -0)".into()],
        paths: vec!["start-server.bat".into()],
        diff_text: "+php -S localhost:8000".into(),
        checked: vec!["check 1 (1.txt contains done) passed".into()],
        owner: vec![],
        diff_seen: false,
        claims: vec![],
        since: None,
    };
    let q = spec_prompt(&brief, &s, &items(&s), &work);
    let order = [
        "item by item",
        "Drift",
        "never hold the step",
        "Brief: goal: A settings page for the shop",
        "Brief: design: WNMP serves the site (why: the owner's server runs WNMP)",
        "Brief: not doing: no own web server",
        "Brief: constraint: plain PHP",
        "Goal: The settings are saved",
        "Requirement 1: 1.txt says done",
        "Requirement 2: the region is saved",
        "The agent's summary: settings page done",
        "- check 1 (1.txt contains done) passed",
        "- added start-server.bat (+1 -0)",
        "The diff:\n+php -S localhost:8000",
    ];
    let mut at = 0;
    for o in order {
        let i = q[at..]
            .find(o)
            .unwrap_or_else(|| panic!("{o:?} missing or out of order in:\n{q}"));
        at += i + o.len();
    }
}

#[test]
fn the_spec_answer_is_judged_item_by_item_and_only_a_gap_a_failing_command_shows_holds() {
    let its = vec![
        "1.txt says done".to_string(),
        "the region is saved".into(),
        "the page has a title".into(),
        "a log".into(),
    ];
    let answer = r#"```json
{"requirements": [
  {"n": 1, "met": true, "why": "1.txt is written"},
  {"n": 2, "met": false, "missing": "nothing saves the region"},
  {"n": 4, "met": false},
  {"n": 9, "met": false, "missing": "not an item"}
 ],
 "drift": [
  {"clash": "added its own server", "brief": "WNMP serves the site", "file": "./start-server.bat", "evidence": ""},
  {"clash": "uses a framework", "brief": "plain PHP", "file": "", "evidence": "require 'vendor/autoload.php';"},
  {"clash": "a Docker file", "brief": "WNMP", "file": "Dockerfile", "evidence": "FROM nginx"},
  "a bare clash"
 ],
 "outside": ["also rewrote the README"],
 "remarks": ["the variable names are long", {"text": "a comment is stale"}]}
```"#;
    let parsed = parse_spec(answer).unwrap();
    let work = work_with(
        &["start-server.bat", "index.php"],
        "+php -S localhost:8000\n+require 'vendor/autoload.php';\n",
    );
    let (items, drift) = judge_spec(&its, &work, &parsed);
    let met: Vec<Option<bool>> = items.iter().map(|i| i.met).collect();
    assert_eq!(met, vec![Some(true), Some(false), None, Some(false)]);
    assert_eq!(items[1].why, "nothing saves the region");
    let shown: Vec<bool> = drift.iter().map(|d| d.shown).collect();
    // Shown by the file the step changed, by the quoted text; not by a file or quote the diff lacks.
    assert_eq!(shown, vec![true, true, false, false]);
    let spec = Spec {
        items,
        drift,
        outside: parsed.outside.clone(),
        remarks: parsed.remarks.clone(),
        gaps: parsed.gaps.clone(),
        by: "m".into(),
        compared: true,
        cost: 0.0,
        skipped: false,
    };
    // Step 48: drift and an unmet requirement no command showed are for the judge and the report, never held.
    assert!(spec.holds().is_empty(), "{:?}", spec.holds());
    let report = spec.report();
    let want = [
        "requirement 2 (\"the region is saved\") may not be done: nothing saves the region",
        "drift: added its own server (./start-server.bat); the brief: WNMP serves the site",
        "requirement 3 (\"the page has a title\") was not reviewed",
        "requirement 4 (\"a log\") was judged not met with nothing named as missing",
        "drift: a Docker file (Dockerfile); the brief: WNMP (not confirmed: the diff does not show it)",
        "outside the step's goal: also rewrote the README",
        "spec review remark: the variable names are long",
        "spec review remark: a comment is stale",
    ];
    for w in want {
        assert!(
            report.iter().any(|r| r.contains(w)),
            "{w:?} not in {report:?}"
        );
    }
    assert_eq!(
        spec.summary(),
        "spec review: 1 of 4 requirements met, 4 drift for the report (by m)"
    );
    // A gap the runner's command showed by failing holds, naming the command and its output.
    let mut spec = spec;
    spec.items[1].show = "test -f region.txt".into();
    spec.items[1].output = "exit 1".into();
    spec.items[1].shown = true;
    let holds = spec.holds();
    assert_eq!(holds.len(), 1, "{holds:?}");
    assert!(
        holds[0].starts_with("requirement 2 (\"the region is saved\") is not done: nothing saves the region; shown by `test -f region.txt` failing"),
        "{}",
        holds[0]
    );
    // Other answers are not a spec review.
    assert_eq!(parse_spec(r#"{"ok": true}"#), None);
    assert_eq!(parse_spec(r#"{"claims": []}"#), None);
    assert_eq!(parse_spec("looks fine"), None);
    // A quote over several lines is found line by line, with or without the diff's marks.
    let work = work_with(&[], "+line one\n context\n+line two\n");
    assert!(diff_shows(&work, "", "+line one\n+line two"));
    assert!(diff_shows(&work, "", "line one\nline two"));
    assert!(!diff_shows(&work, "", "line one\nline three"));
}

// ---------------------------------------------------------------------------------------------------------------
// The quality review and the reproducing pass.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_quality_answer_and_the_reproducing_answer_are_read() {
    let f = parse_quality(
        r#"{"findings": [
            {"severity": "Critical", "file": "./src/a.rs", "line": "12", "finding": "the key is logged", "fails": "the log shows it"},
            {"severity": "nit", "file": "b.rs", "finding": "a long name"},
            {"severity": "major", "finding": ""},
            {"severity": "major", "what": "no error handling"}
        ]}"#,
    )
    .unwrap();
    assert_eq!(f.len(), 3);
    assert!(
        f[0].critical()
            && f[0].file == "src/a.rs"
            && f[0].line == Some(12)
            && f[0].place() == "src/a.rs:12"
    );
    assert_eq!(
        f[1].severity, "minor",
        "an unknown severity is read as minor"
    );
    assert_eq!(f[2].report_line(), "major: no error handling");
    assert_eq!(parse_quality(r#"{"ok": true}"#), None);
    assert_eq!(parse_quality(r#"{"findings": []}"#), Some(vec![]));

    assert_eq!(
        parse_confirm(r#"{"reproduce": "cargo test x", "shows": "panicked"}"#),
        Some(Ok(("cargo test x".into(), "panicked".into())))
    );
    assert_eq!(
        parse_confirm(r#"{"cannot": "needs a browser"}"#),
        Some(Err("needs a browser".into()))
    );
    assert_eq!(parse_confirm(r#"{"claims": []}"#), None);
}

/// Runs `confirm` for one critical finding with the reproducing pass answering `answer`.
fn confirmed(w: &World, s: &Step, answer: &'static str, f: Finding) -> Finding {
    w.env.set_agent(move |_| AgentReply {
        result: Some(answer.into()),
        ..Default::default()
    });
    let plan = db::plan_get(&w.db, s.plan_id).unwrap();
    let mut gate = Gate::for_step(
        &w.db,
        s.plan_id,
        Some(s.id),
        &w.root,
        &w.root.join(&plan.file),
    )
    .unwrap();
    let mut env = Env::new(&w.root);
    let mut f = f;
    let setup = TurnSetup::default();
    confirm(
        &handover::Checker::new(&w.env, &setup, MODEL, ""),
        s,
        &mut gate,
        &mut env,
        &Work::default(),
        &mut f,
    );
    f
}

fn raw_finding() -> Finding {
    Finding {
        severity: "critical".into(),
        file: "1.txt".into(),
        line: Some(1),
        finding: "the value is written raw".into(),
        fails: "the page shows the raw value".into(),
        ..Default::default()
    }
}

#[test]
fn a_critical_finding_is_confirmed_only_when_the_runner_reproduces_it() {
    let w = world();
    let s = add_step(&w, &[]);
    std::fs::write(w.root.join("1.txt"), "done raw\n").unwrap();
    // Fails and shows the text: confirmed, and it holds.
    let f = confirmed(
        &w,
        &s,
        r#"{"reproduce": "cat 1.txt && grep -q escaped 1.txt", "shows": "raw"}"#,
        raw_finding(),
    );
    assert!(f.confirmed, "{f:?}");
    assert!(f.hold_line().starts_with("critical finding 1.txt:1: the value is written raw; reproduced by `cat 1.txt && grep -q escaped 1.txt`: done raw"), "{}", f.hold_line());
    // Fails, but its output does not show the named text.
    let f = confirmed(
        &w,
        &s,
        r#"{"reproduce": "cat 1.txt && grep -q escaped 1.txt", "shows": "<script>"}"#,
        raw_finding(),
    );
    assert!(
        !f.confirmed && f.why_not.contains("does not show \"<script>\""),
        "{f:?}"
    );
    // Fails, with no text named: not enough.
    let f = confirmed(
        &w,
        &s,
        r#"{"reproduce": "grep -q escaped 1.txt"}"#,
        raw_finding(),
    );
    assert!(!f.confirmed && f.why_not.contains("named no text"), "{f:?}");
    // Passes: nothing reproduced.
    let f = confirmed(
        &w,
        &s,
        r#"{"reproduce": "grep -q raw 1.txt", "shows": "raw"}"#,
        raw_finding(),
    );
    assert!(!f.confirmed && f.why_not.contains("did not fail"), "{f:?}");
    assert!(
        f.report_line()
            .starts_with("critical, not confirmed (`grep -q raw 1.txt` did not fail"),
        "{}",
        f.report_line()
    );
    // Outside the grants: the gate refuses and the runner runs nothing.
    let f = confirmed(
        &w,
        &s,
        r#"{"reproduce": "ssh basevm999 cat /srv/site/1.txt", "shows": "raw"}"#,
        raw_finding(),
    );
    assert!(
        !f.confirmed && f.why_not.contains("the runner cannot run") && f.output.is_empty(),
        "{f:?}"
    );
    // The pass cannot reproduce it, or answers nothing readable.
    let f = confirmed(
        &w,
        &s,
        r#"{"cannot": "only a browser shows it"}"#,
        raw_finding(),
    );
    assert!(
        !f.confirmed && f.why_not.contains("only a browser shows it"),
        "{f:?}"
    );
    let f = confirmed(&w, &s, "hmm", raw_finding());
    assert!(
        !f.confirmed && f.why_not.contains("could not be read"),
        "{f:?}"
    );
    // A finding with no concrete way it fails is never sent to a pass.
    let asked = w.env.requests().len();
    let f = confirmed(
        &w,
        &s,
        r#"{"reproduce": "false", "shows": ""}"#,
        Finding {
            fails: String::new(),
            ..raw_finding()
        },
    );
    assert!(
        !f.confirmed && f.why_not.contains("no concrete way"),
        "{f:?}"
    );
    assert_eq!(w.env.requests().len(), asked);
}

#[test]
fn the_project_rules_come_from_its_instruction_files() {
    let w = world();
    assert_eq!(project_rules(&w.root, &TurnSetup::default()), "");
    std::fs::write(w.root.join("AGENTS.md"), "Never log secrets.\n").unwrap();
    let rules = project_rules(&w.root, &TurnSetup::default());
    assert!(rules.contains("AGENTS.md:\nNever log secrets."), "{rules}");
    let s = add_step(&w, &[]);
    let q = quality_prompt(
        &Brief {
            constraints: vec!["plain PHP".into()],
            ..Default::default()
        },
        &s,
        &rules,
        &work_with(&["a.php"], "+echo $key;"),
    );
    for o in [
        "critical:",
        "reproduced",
        "Brief: constraint: plain PHP",
        "Never log secrets.",
        "The diff:\n+echo $key;",
    ] {
        assert!(q.contains(o), "{o:?} not in:\n{q}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The run loop: V-5, V-16, V-22 (second half).
// ---------------------------------------------------------------------------------------------------------------

const NOTHING_FOUND: &str = r#"{"findings": []}"#;

fn all_met(prompt: &str) -> String {
    let n = prompt
        .lines()
        .filter(|l| l.starts_with("Requirement "))
        .count();
    let reqs: Vec<Value> = (1..=n)
        .map(|i| json!({"n": i, "met": true, "why": "in the diff"}))
        .collect();
    json!({"requirements": reqs, "drift": []}).to_string()
}

#[test]
/// Step 48: drift is evidence for the judge, which sends the step back naming the clash.
fn v5_a_diff_that_adds_its_own_server_is_sent_back_by_the_judge_with_the_clash_named() {
    let w = world();
    wnmp_brief(&w);
    let s = add_step(&w, &["1.txt says done"]);
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                if prompt.contains("added start-server.bat (+") {
                    return Some(
                        json!({"requirements": [{"n": 1, "met": true}], "drift": [{
                            "clash": "added start-server.bat, its own server", "brief": "WNMP serves the site; no own web server",
                            "file": "start-server.bat", "evidence": "php -S localhost:8000"}]})
                        .to_string(),
                    );
                }
                return Some(all_met(prompt));
            }
            if title.starts_with("Judge:") {
                // The evidence's own line (the step's history repeats the send-back, not this line).
                return prompt.contains("\n- drift: added start-server.bat, its own server").then(|| {
                    json!({"verdict": "send_back", "what": "remove start-server.bat; WNMP serves the site",
                           "rests_on": "the spec review's drift, shown by the diff"})
                    .to_string()
                });
            }
            title
                .contains("quality review")
                .then(|| NOTHING_FOUND.to_string())
        },
        |call, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            if call.turn == 1 {
                std::fs::write(root.join("start-server.bat"), "php -S localhost:8000\n").unwrap();
            } else {
                assert!(
                    call.prompt
                        .contains("the judge sends it back: remove start-server.bat"),
                    "{}",
                    call.prompt
                );
                std::fs::remove_file(root.join("start-server.bat")).unwrap();
            }
            ready(t);
        },
    );
    let report = run(&w);

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let a = db::attempts(&w.db, s.id).unwrap();
    let outcomes: Vec<&str> = a.iter().map(|x| x.outcome.as_str()).collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    let reqs = step_requests(&w);
    assert_eq!(
        reqs[1].session_id.as_deref(),
        Some(a[0].session_id.as_str()),
        "back to the same session"
    );
    let not_yet = events(&w, "not_yet");
    assert_eq!(not_yet[0].data["stage"], "judge");
    assert!(
        not_yet[0].data["failures"][0]
            .as_str()
            .unwrap()
            .contains("rests on: the spec review's drift, shown by the diff"),
        "{:?}",
        not_yet[0].data
    );
    let drift = events(&w, DRIFT_EVENT);
    assert_eq!(drift.len(), 1);
    assert_eq!(drift[0].data["file"], "start-server.bat");
    // The reviewer got the brief, read-only, on the run's model; drift no longer stops the quality review.
    let spec_asks = asked(&w, "spec review");
    assert_eq!(spec_asks.len(), 2);
    assert!(
        spec_asks
            .iter()
            .all(|r| r.model == MODEL && r.prompt.contains("Brief: not doing: no own web server"))
    );
    assert_eq!(asked(&w, "quality review").len(), 2);
    let note = db::step_get(&w.db, s.id).unwrap().done_note;
    assert!(
        note.contains("spec review: 1 of 1 requirements met, no drift"),
        "{note}"
    );
    assert!(
        note.contains("quality review: 0 confirmed critical, 0 for the report"),
        "{note}"
    );
    // The done note goes into the owner's PLAN.md: no model name in it (Mac 2026-12-10, b5 flutter-tip: the
    // plan's judge paid a worker session to take "(by <model>)" out of the Done notes).
    assert!(!note.contains(MODEL) && !note.contains("(by "), "{note}");
}

#[test]
/// Step 48: the gap is shown by the reviewer's command failing; no judge answers, so the hard evidence holds.
fn v16_a_missing_requirement_holds_the_step_and_a_style_remark_does_not() {
    let w = world();
    let s = add_step(
        &w,
        &["1.txt says done", "the region is saved in region.txt"],
    );
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                let region = prompt.contains("region.txt (+");
                return Some(
                    json!({"requirements": [
                        {"n": 1, "met": true, "why": "1.txt"},
                        {"n": 2, "met": region, "missing": if region { "" } else { "nothing writes region.txt" },
                         "show": "test -f region.txt"}
                    ], "drift": [], "remarks": ["the file names are short"]})
                    .to_string(),
                );
            }
            title
                .contains("quality review")
                .then(|| NOTHING_FOUND.to_string())
        },
        |call, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            if call.turn > 1 {
                assert!(
                    call.prompt.contains("requirement 2 (\"the region is saved in region.txt\") is not done: nothing writes region.txt"),
                    "{}",
                    call.prompt
                );
                std::fs::write(root.join("region.txt"), "north\n").unwrap();
            }
            ready(t);
        },
    );
    let mut report = run(&w);
    // The test world's stand-in judge holds what hard evidence holds, with a note of its own.
    report
        .review_findings
        .retain(|(_, f)| !f.contains("stand-in judge"));

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let outcomes: Vec<String> = db::attempts(&w.db, s.id)
        .unwrap()
        .into_iter()
        .map(|a| a.outcome)
        .collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    let missing = events(&w, MISSING_EVENT);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].data["n"], 2);
    let reviewed = events(&w, SPEC_EVENT);
    assert_eq!(reviewed.len(), 2);
    assert_eq!(reviewed[0].data["requirements"][1]["met"], json!(false));
    assert_eq!(reviewed[1].data["requirements"][1]["met"], json!(true));
    // Step 11c: the second review is a re-review: it reads the new file's diff and the earlier finding only.
    let spec_asks = asked(&w, "spec review");
    assert!(!spec_asks[0].prompt.contains("re-review after a fix"));
    let re = &spec_asks[1].prompt;
    assert!(
        re.contains("re-review after a fix") && re.contains("- unchanged: 1.txt"),
        "{re}"
    );
    assert!(
        re.contains("nothing writes region.txt"),
        "the earlier finding: {re}"
    );
    // The remark never held the step: it is in the report, once (the last review's), and in run_ended.
    assert_eq!(
        report.review_findings,
        vec![(
            "1".to_string(),
            "spec review remark: the file names are short".to_string()
        )]
    );
    let ended = events(&w, "run_ended");
    assert_eq!(
        ended[0].data["review_findings"][0][1],
        "spec review remark: the file names are short"
    );
}

#[test]
fn v22_a_critical_finding_holds_only_while_the_runner_reproduces_it() {
    // The quality reviewer always reports the same critical finding. Reproduced on the first try (the value is
    // written raw), it holds the step and goes back to the same session; once fixed, the reproducing command passes,
    // so the finding is not confirmed: it goes to the report and does not hold the step.
    let w = world();
    let s = add_step(&w, &["1.txt says done"]);
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                return Some(all_met(prompt));
            }
            if title.contains("quality review") {
                return Some(
                    json!({"findings": [
                        {"severity": "critical", "file": "1.txt", "line": 1, "finding": "the value is written raw", "fails": "the page shows the raw value"},
                        {"severity": "major", "file": "1.txt", "finding": "no trailing comment"}
                    ]})
                    .to_string(),
                );
            }
            if title.contains("reproduce a finding") {
                assert!(
                    prompt.contains("1.txt:1: the value is written raw"),
                    "{prompt}"
                );
                return Some(
                    json!({"reproduce": "cat 1.txt && grep -q escaped 1.txt", "shows": "raw"})
                        .to_string(),
                );
            }
            None
        },
        |call, root, t| {
            if call.turn == 1 {
                std::fs::write(root.join("1.txt"), "done raw\n").unwrap();
            } else {
                assert!(call.prompt.contains("quality failed"), "{}", call.prompt);
                assert!(
                    call.prompt.contains(
                        "critical finding 1.txt:1: the value is written raw; reproduced by"
                    ),
                    "{}",
                    call.prompt
                );
                std::fs::write(root.join("1.txt"), "done escaped\n").unwrap();
            }
            ready(t);
        },
    );
    let mut report = run(&w);
    // The test world's stand-in judge holds what hard evidence holds, with a note of its own.
    report
        .review_findings
        .retain(|(_, f)| !f.contains("stand-in judge"));

    assert_eq!(report.done, vec!["1"], "{report:?}");
    let a = db::attempts(&w.db, s.id).unwrap();
    let outcomes: Vec<&str> = a.iter().map(|x| x.outcome.as_str()).collect();
    assert_eq!(outcomes, vec!["not_yet", "done"]);
    assert!(a.iter().all(|x| x.session_id == a[0].session_id));
    assert_eq!(events(&w, "not_yet")[0].data["stage"], "quality");
    let c = events(&w, CONFIRMED_EVENT);
    assert_eq!(c.len(), 1);
    assert!(c[0].data["output"].as_str().unwrap().contains("done raw"));
    let nc = events(&w, NOT_CONFIRMED_EVENT);
    assert_eq!(nc.len(), 1);
    assert!(
        nc[0].data["why_not"]
            .as_str()
            .unwrap()
            .contains("did not fail")
    );
    // A separate question for each critical finding, in the step's checker session (PLAN-SLIM step 6).
    let passes = asked(&w, "reproduce a finding");
    assert_eq!(passes.len(), 2);
    let reviews = asked(&w, "quality review");
    assert!(passes.iter().all(|p| p.session_id.is_some()));
    assert_eq!(reviews.len(), 2);
    // The report: the unconfirmed critical and the major finding.
    let found: Vec<&str> = report
        .review_findings
        .iter()
        .map(|(_, f)| f.as_str())
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("quality review: critical, not confirmed (`cat 1.txt && grep -q escaped 1.txt` did not fail"), "{found:?}");
    assert_eq!(
        found[1],
        "quality review: major: 1.txt: no trailing comment"
    );
}

#[test]
fn with_no_model_the_reviews_hold_nothing_and_the_report_says_they_were_not_done() {
    let w = world();
    let s = add_step(&w, &["1.txt says done"]);
    script(
        &w,
        |_, _| None,
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
        },
    );
    let mut report = run(&w);
    // The test world's stand-in judge holds what hard evidence holds, with a note of its own.
    report
        .review_findings
        .retain(|(_, f)| !f.contains("stand-in judge"));
    assert_eq!(report.done, vec!["1"]);
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
    let found: Vec<&str> = report
        .review_findings
        .iter()
        .map(|(_, f)| f.as_str())
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].starts_with("spec review not done:")
            && found[1].starts_with("quality review not done:"),
        "{found:?}"
    );
    assert_eq!(events(&w, SPEC_EVENT)[0].data["compared"], json!(false));
    assert!(events(&w, CONFIRMED_EVENT).is_empty());
}

#[test]
fn a_set_review_model_is_used_for_every_review_question() {
    let w = world();
    add_step(&w, &["1.txt says done"]);
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                return Some(all_met(prompt));
            }
            title
                .contains("quality review")
                .then(|| NOTHING_FOUND.to_string())
        },
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
        },
    );
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        MODEL,
    );
    let reviewer = crate::plan::prompts::CLAUDE_CODE_MODELS[2];
    cfg.review_model = reviewer.into();
    let report = run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.done, vec!["1"]);
    let reviews: Vec<_> = asked(&w, "review");
    assert_eq!(reviews.len(), 2);
    assert!(
        reviews.iter().all(|r| r.model == reviewer),
        "{:?}",
        reviews.iter().map(|r| &r.model).collect::<Vec<_>>()
    );
}

/// STABLE-FLOWS step 42 (Zorin): the quality review failed the owner's fruit answer as a guess ("the plan says only
/// the owner knows it; nothing in the project says it"), because it never saw the answer; the owner was asked four
/// times. Every review is given the owner's own words for the step.
#[test]
fn the_reviews_see_the_owners_own_answers_for_the_step() {
    let w = world();
    let s = add_step(&w, &["fruit.txt holds the owner's fruit"]);
    let mut work = work_with(&["fruit.txt"], "+mango");
    work.owner = vec!["The owner's answer: mango".into()];
    let brief = Brief::default();
    let f = Finding {
        severity: "critical".into(),
        file: "fruit.txt".into(),
        finding: "a guessed fruit".into(),
        ..Default::default()
    };
    for q in [
        spec_prompt(&brief, &s, &items(&s), &work),
        quality_prompt(&brief, &s, "", &work),
        confirm_prompt(&s, &f, &work),
    ] {
        assert!(q.contains("- The owner's answer: mango"), "{q}");
        assert!(q.contains("not the agent's guess"), "{q}");
    }
    // None given: nothing about the owner is said.
    assert!(
        !quality_prompt(&brief, &s, "", &work_with(&["fruit.txt"], "+mango"))
            .contains("What the owner said")
    );
}

/// Step 44 (owner 2026-12-09: "you are asking a verdict from a judge who does not know what is happening"), made slim
/// by PLAN-SLIM step 6 (each review pasted a ~26k-token case into a fresh session of its own): the claims audit, the
/// spec review and the quality review are questions in ONE checker session per step. Its first question reads a short
/// case (the step, the owner's final words, where the rest is: the plan file, the notes folder, the index tools), then
/// the rule to look things up; later questions go on in the same session and do not paste the diff again.
#[test]
fn one_checker_session_per_step_reads_a_short_case_first() {
    let w = world();
    let s = add_step(&w, &["1.txt says done"]);
    db::fact_add(
        &w.db,
        w.plan,
        Some(s.id),
        "promise",
        "The owner's answer: done",
        &s.number,
    )
    .unwrap();
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                return Some(all_met(prompt));
            }
            title
                .contains("quality review")
                .then(|| NOTHING_FOUND.to_string())
        },
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"], "{report:?}");

    let first = asked(&w, "claims audit");
    assert_eq!(first.len(), 1);
    let first = &first[0];
    assert!(
        first.session_id.is_none(),
        "the checker session starts here"
    );
    assert_eq!(
        first.model, MODEL,
        "the checker's model (the step's, else the run's)"
    );
    assert!(first.index_tools, "the index tools");
    let p = &first.prompt;
    assert!(p.starts_with("THE CASE (short"), "{p}");
    let end = p.find("END OF THE CASE").unwrap();
    let case = &p[..end];
    assert!(
        case.len() < crate::plan::v2::case::SHORT_CHARS,
        "{}",
        case.len()
    );
    assert!(
        case.contains(
            "FINAL, the owner's own words for this step (never ask again): The owner's answer: done"
        ),
        "{case}"
    );
    assert!(case.contains("1 Settings page"), "{case}");
    assert!(case.contains("Requirement 1: 1.txt says done"), "{case}");
    assert!(case.contains("plan-logs/"), "the notes folder: {case}");
    assert!(case.contains("steps/1.details.md"), "{case}");
    assert!(!case.contains("README.txt"), "no file map pasted: {case}");
    assert!(
        !case.contains("What happened in this step so far"),
        "no history pasted: {case}"
    );
    assert!(
        p[end..].contains("read-only"),
        "the rule to look things up follows the case: {p}"
    );

    let spec = asked(&w, "spec review");
    let quality = asked(&w, "quality review");
    assert_eq!((spec.len(), quality.len()), (1, 1));
    let session = spec[0].session_id.clone();
    assert!(session.is_some(), "the spec review goes on in the session");
    assert_eq!(quality[0].session_id, session, "so does the quality review");
    for r in [&spec[0], &quality[0]] {
        assert_eq!(r.model, MODEL);
        assert!(
            !r.prompt.contains("THE CASE"),
            "the case is read once: {}",
            r.prompt
        );
        assert!(
            r.prompt.contains("as shown earlier in this session"),
            "the diff is not pasted again: {}",
            r.prompt
        );
    }
    // Every read-only question of the step: one new session (the first), the rest go on in it.
    let checker: Vec<_> = w
        .env
        .requests()
        .into_iter()
        .filter(|r| r.mode == "plan" && r.title.as_deref().unwrap_or("").starts_with("Runner:"))
        .collect();
    assert_eq!(checker.iter().filter(|r| r.session_id.is_none()).count(), 1);
    // The timeline keeps every outcome the separate reviews wrote.
    assert_eq!(events(&w, crate::plan::v2::claims::LISTED_EVENT).len(), 1);
    assert_eq!(events(&w, SPEC_EVENT).len(), 1);
    assert_eq!(events(&w, QUALITY_EVENT).len(), 1);
}

/// PLAN-SLIM step 6: a claims model the owner picked that is not the checker's asks in a session of its own; the
/// reviews still share one session.
#[test]
fn a_picked_claims_model_asks_in_its_own_session() {
    let w = world();
    add_step(&w, &["1.txt says done"]);
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                return Some(all_met(prompt));
            }
            title
                .contains("quality review")
                .then(|| NOTHING_FOUND.to_string())
        },
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
        },
    );
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        MODEL,
    );
    let small = crate::plan::prompts::CLAUDE_CODE_MODELS
        .last()
        .copied()
        .unwrap();
    cfg.claims_model = small.into();
    let report = run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.done, vec!["1"]);
    let claims = asked(&w, "claims audit");
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].model, small);
    let spec = asked(&w, "spec review");
    let quality = asked(&w, "quality review");
    assert!(
        spec[0].session_id.is_none(),
        "the reviews open the checker session"
    );
    assert!(spec[0].prompt.starts_with("THE CASE (short"));
    assert!(quality[0].session_id.is_some());
    assert_eq!(quality[0].model, MODEL);
}

/// Lanes plan step 11b: the reviewers' turns and the judge's are stored per step with their tokens, seconds and cost,
/// and the report shows them beside the step's own cost.
#[test]
fn the_reviewers_and_the_judge_are_counted_per_step_and_the_report_sums_match() {
    let w = world();
    let s = add_step(&w, &["1.txt says done"]);
    script(
        &w,
        |title, prompt| {
            if title.contains("spec review") {
                return Some(all_met(prompt));
            }
            title
                .contains("quality review")
                .then(|| NOTHING_FOUND.to_string())
        },
        |_, root, t| {
            std::fs::write(root.join("1.txt"), "done\n").unwrap();
            ready(t);
        },
    );
    let report = run(&w);
    assert_eq!(report.done, vec!["1"]);
    let rows = crate::plan::v2::audit::sums(&w.db, RUN).unwrap();
    let of = |kind: &str| {
        rows.iter()
            .filter(|(id, k, _)| *id == Some(s.id) && k == kind)
            .map(|(_, _, sum)| *sum)
            .next()
            .unwrap_or_default()
    };
    let review = of("review");
    assert!(review.turns >= 2, "spec and quality: {rows:?}");
    assert!(
        (review.cost - 0.01 * review.turns as f64).abs() < 1e-9,
        "{review:?}"
    );
    assert!(review.tokens > 0 && review.seconds > 0.0, "{review:?}");
    let judge = of("judge");

    let rep = crate::plan::v2::report::assemble(
        &w.db,
        w.plan,
        RUN,
        Default::default(),
        None,
        Err("no remote".into()),
    )
    .unwrap();
    let line = &rep.steps[0];
    assert_eq!(line.review.turns, review.turns);
    assert!((line.review.usd - review.cost).abs() < 1e-9);
    assert_eq!(line.review.tokens, review.tokens);
    assert_eq!(line.judge.turns, judge.turns);
    // The totals add up over the stored rows, and the step's cost holds what its verification spent.
    let all: f64 = rows.iter().map(|(_, _, s)| s.cost).sum();
    assert!((rep.judge_total.usd + rep.review_total.usd - all).abs() < 1e-9);
    assert!(line.usd + 1e-9 >= line.review.usd, "{line:?}");
    assert!(report.cost_usd + 1e-9 >= all, "{} < {all}", report.cost_usd);
}

/// Lanes plan step 11c: a re-review after a fix reads only the files that changed since the last review, with the
/// earlier findings; with nothing to compare, or every file changed, the review stays whole.
#[test]
fn a_re_review_holds_only_the_new_diff_and_the_earlier_findings() {
    use crate::plan::v2::redproof::Changed;
    let ch = |p: &str, d: &str| Changed {
        path: p.into(),
        kind: "changed".into(),
        diff: d.into(),
    };
    let big = "+line of old work\n".repeat(400);
    let before = [ch("a.rs", &big), ch("b.rs", "+old b")];
    let after = vec![ch("a.rs", &big), ch("b.rs", "+fixed b")];
    let memo = Memo {
        diffs: before
            .iter()
            .map(|c| (c.path.clone(), c.diff.clone()))
            .collect(),
        earlier: vec!["quality review: b.rs line 3 leaks a file".into()],
    };
    let whole = |changes: &[Changed]| {
        let d = changes
            .iter()
            .map(|c| c.diff.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Work::of("done", changes, &d, &[])
    };
    let first = whole(&after);
    let mut again = whole(&after);
    assert!(again.narrow(&after, &memo, &|t| t.to_string()));
    let brief = Brief::default();
    let s = items_step();
    let full_q = quality_prompt(&brief, &s, "", &first);
    let re_q = quality_prompt(&brief, &s, "", &again);
    assert!(re_q.contains("re-review after a fix"), "{re_q}");
    assert!(re_q.contains("- unchanged: a.rs") && re_q.contains("+fixed b"));
    assert!(
        re_q.contains("b.rs line 3 leaks a file"),
        "the earlier finding"
    );
    assert!(
        !re_q.contains("line of old work"),
        "the unchanged file's diff is left out"
    );
    assert!(
        re_q.len() * 4 < full_q.len(),
        "{} vs {}",
        re_q.len(),
        full_q.len()
    );
    // Nothing to compare, nothing changed, or everything changed: a full review.
    let mut w1 = whole(&after);
    assert!(!w1.narrow(&after, &Memo::default(), &|t| t.to_string()));
    assert!(w1.since.is_none());
    let same = Memo {
        diffs: after
            .iter()
            .map(|c| (c.path.clone(), c.diff.clone()))
            .collect(),
        earlier: vec![],
    };
    assert!(!whole(&after).narrow(&after, &same, &|t| t.to_string()));
    let other = vec![ch("a.rs", "+x"), ch("b.rs", "+y")];
    assert!(!whole(&other).narrow(&other, &memo, &|t| t.to_string()));
}

fn items_step() -> Step {
    let w = world();
    add_step(&w, &["1.txt says done"])
}
