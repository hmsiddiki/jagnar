//! Tests of the end report (PLAN-RUNNER-V2 step 27): evidence per step, set aside, not proved, known failures,
//! findings, decisions, the eyes list, cost and time, the merge risk, and the end choice (apply / PR / keep) with a fake
//! forge that never reaches GitHub.

use super::*;
use crate::plan::v2::baseline::Snapshot;
use crate::plan::v2::db::{self, NewStep, Status};
use crate::plan::v2::tools;
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeMap;

struct World {
    db: Db,
    plan: i64,
}

fn world() -> World {
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "docs/PLAN.md", "Theme release")
        .unwrap()
        .id;
    World { db, plan }
}

fn step(w: &World, number: &str, title: &str) -> Step {
    let s = NewStep {
        number: number.into(),
        title: title.into(),
        model: "m".into(),
        ..Default::default()
    };
    db::step_add(&w.db, w.plan, &s).unwrap()
}

fn line(
    w: &World,
    run: &str,
    step: Option<i64>,
    actor: &str,
    event: &str,
    reason: &str,
    data: Value,
) -> i64 {
    db::timeline_add(&w.db, w.plan, Some(run), step, actor, event, reason, &data).unwrap()
}

fn files(list: &[(&str, &str)]) -> Touched {
    Touched {
        files: list
            .iter()
            .map(|(p, k)| Changed {
                path: (*p).into(),
                kind: (*k).into(),
            })
            .collect(),
        read: true,
        from: "test".into(),
    }
}

fn no_github() -> Result<String, String> {
    Err("this project does not use git. That is fine: apply the copy or keep the work.".into())
}

/// A run with one step done (with checks, evidence, a decision, an unproved claim and a finding), one set aside with
/// an open question, one left, a plan check, an eyes check and a test that already failed at the clean start.
fn finished_run(w: &World) -> (Step, Step, Step) {
    let s1 = step(w, "1", "Settings page");
    let s2 = step(w, "2", "Mail sender");
    let s3 = step(w, "3", "Release list");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    baseline::record(
        &w.db,
        w.plan,
        "r1",
        &[Snapshot {
            kind: "tests".into(),
            command: "cargo test".into(),
            exit_ok: false,
            count: None,
            items: BTreeMap::from([
                ("old::flaky".to_string(), false),
                ("a::works".to_string(), true),
            ]),
            tail: String::new(),
        }],
    )
    .unwrap();
    line(
        w,
        "r1",
        None,
        "runner",
        "clean_start",
        "1 already failing at the start (known, not blamed on a step)",
        json!({}),
    );

    let t = db::check_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "tests",
        &json!({"command": "cargo test settings", "min": 3}),
    )
    .unwrap();
    db::check_set_result(&w.db, t.id, true, "test result: ok. 4 passed; 0 failed").unwrap();
    line(
        w,
        "r1",
        Some(s1.id),
        "runner",
        "check_passed",
        "tests",
        json!({"check_id": t.id, "ran": 4, "failed": 0}),
    );
    db::check_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "eyes",
        &json!({"text": "the settings page looks right"}),
    )
    .unwrap();
    let a = db::attempt_start(&w.db, s1.id, "r1", "m", "", "", 0).unwrap();
    db::attempt_finish(&w.db, a.id, "done", 1, "", 0.25).unwrap();
    let used = db::TurnUse {
        input_tokens: 1500,
        output_tokens: 500,
        cache_read_tokens: 10_000,
        seconds: 75.0,
        start_tokens: 11_000,
    };
    db::attempt_set_usage(&w.db, a.id, &used).unwrap();
    let f = db::fact_add(
        &w.db,
        w.plan,
        Some(s1.id),
        tools::DECISION_KIND,
        "decided for you: settings in table opts, because it exists",
        "",
    )
    .unwrap();
    line(
        w,
        "r1",
        Some(s1.id),
        "agent",
        "fact_added",
        "decision",
        json!({"kind": tools::DECISION_KIND, "fact_id": f.id}),
    );
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    line(
        w,
        "r1",
        Some(s1.id),
        "runner",
        "step_done",
        "step 1 done",
        json!({"evidence": ["tests: 4 passed", "red proof: 2 tests fail before"]}),
    );

    db::step_set_status(&w.db, s2.id, Status::SetAside).unwrap();
    line(
        w,
        "r1",
        Some(s2.id),
        "runner",
        "step_set_aside",
        "step 2: needs the mail password; the run goes on",
        json!({}),
    );
    db::blocker_add(
        &w.db,
        w.plan,
        Some(s2.id),
        "secret",
        "the SMTP password",
        "",
        &[],
    )
    .unwrap();

    let pc = db::check_add(
        &w.db,
        w.plan,
        None,
        "url",
        &json!({"url": "http://site.local/"}),
    )
    .unwrap();
    db::check_set_result(&w.db, pc.id, true, "200").unwrap();

    line(
        w,
        "r1",
        None,
        "runner",
        "run_ended",
        "1 done, 1 set aside, 1 waiting",
        json!({
            "status": "waiting", "message": "",
            "not_verified": [["1", "settings are saved (only a person can judge it)"]],
            "review_findings": [["1", "minor: a long function"]],
            "waiting": [["3", "needs step 2, which is not done yet"]],
        }),
    );
    db::run_end(&w.db, "r1", "waiting").unwrap();
    (s1, s2, s3)
}

#[test]
fn the_report_shows_evidence_set_aside_unproved_known_findings_decisions_eyes_and_cost() {
    let w = world();
    finished_run(&w);
    let r = assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("src/settings.rs", "changed")]),
        None,
        no_github(),
    )
    .unwrap();

    assert!(r.ended);
    assert_eq!(r.status, "waiting");
    assert_eq!(r.title, "Theme release");
    let s1 = &r.steps[0];
    assert!(s1.done_here);
    assert_eq!(
        s1.evidence,
        vec!["tests: 4 passed", "red proof: 2 tests fail before"]
    );
    let tests = s1.checks.iter().find(|c| c.kind == "tests").unwrap();
    assert_eq!(
        (tests.result.as_str(), tests.ran, tests.failed),
        ("passed", Some(4), Some(0))
    );
    assert!((s1.usd - 0.25).abs() < 1e-9);

    assert_eq!(r.set_aside.len(), 1);
    assert_eq!(r.set_aside[0].step, "2");
    assert!(
        r.set_aside[0].text.contains("mail password"),
        "{}",
        r.set_aside[0].text
    );
    assert!(
        r.set_aside[0].text.contains("a secret: the SMTP password"),
        "{}",
        r.set_aside[0].text
    );
    assert_eq!(
        r.left,
        vec![Item {
            step: "3".into(),
            text: "needs step 2, which is not done yet".into()
        }]
    );

    // Step 1 is done with no check failed (the eyes check waits for the owner), so its claim only a person can judge
    // is an unchecked extra, not a not-proved item.
    assert!(r.not_verified.is_empty(), "{:?}", r.not_verified);
    assert_eq!(
        r.unchecked_extra[0].text,
        "settings are saved (only a person can judge it)"
    );
    assert_eq!(r.findings[0].text, "minor: a long function");
    assert_eq!(r.decisions.len(), 1);
    assert!(r.decisions[0].text.contains("because it exists"));
    assert_eq!(
        r.eyes,
        vec![Item {
            step: "1".into(),
            text: "the settings page looks right".into()
        }]
    );
    assert_eq!(r.known, vec!["old::flaky (`cargo test`)"]);
    assert!(r.clean_start.contains("already failing"));
    assert_eq!(r.plan_checks[0].result, "passed");
    assert!((r.run_usd - 0.25).abs() < 1e-9 && (r.usd - 0.25).abs() < 1e-9);
    assert_eq!(r.spend.len(), 1);
    // Tokens and the agent's working time are shown beside the cost.
    assert_eq!(r.steps[0].tokens, 12_000);
    assert_eq!(r.spend[0].run_tokens, 12_000);
    assert!((r.spend[0].run_secs - 75.0).abs() < 1e-9);
    // Unproved claims and eyes, with part of the plan left: not low.
    assert_eq!(r.risk.level, "medium", "{:?}", r.risk);
    assert!(r.risk.how.contains("Judged by code"));
}

#[test]
fn a_run_still_at_work_has_no_end_choice_and_reads_unproved_claims_from_their_own_lines() {
    let w = world();
    let s = step(&w, "1", "Settings page");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, Status::Working).unwrap();
    line(
        &w,
        "r1",
        Some(s.id),
        "runner",
        claims::NOT_VERIFIED_EVENT,
        "the page is fast (not verified)",
        json!({}),
    );
    let r = assemble(&w.db, w.plan, "r1", files(&[]), None, Ok("origin".into())).unwrap();
    assert!(!r.ended);
    assert_eq!(r.status, "running");
    assert!(r.end.choices.is_empty());
    assert_eq!(
        r.not_verified,
        vec![Item {
            step: "1".into(),
            text: "the page is fast (not verified)".into()
        }]
    );
    assert_eq!(r.left[0].text, "at work");
}

#[test]
fn merge_risk_is_low_only_when_everything_is_proved_and_nothing_sensitive_changed() {
    let none: Vec<Item> = vec![];
    let proved = Facts {
        failing: &[],
        not_verified: &none,
        eyes: &none,
        findings: &none,
        left: false,
        whole_tests: true,
    };
    let r = judge(
        &files(&[("src/list.svelte", "changed"), ("README.md", "added")]),
        &proved,
    );
    assert_eq!(r.level, "low");
    assert!(r.reasons[0].contains("every check passed"));
    assert_eq!(judge(&files(&[]), &proved).reasons, vec!["nothing changed"]);

    // A sensitive part alone: medium, named with its files.
    let r = judge(&files(&[("db/migrations/002_add.sql", "added")]), &proved);
    assert_eq!(r.level, "medium");
    assert!(
        r.reasons[0].contains("touches the database: db/migrations/002_add.sql"),
        "{:?}",
        r.reasons
    );

    // A sensitive part with something not proved: high.
    let unproved = vec![Item {
        step: "1".into(),
        text: "login works".into(),
    }];
    let f = Facts {
        not_verified: &unproved,
        ..proved
    };
    let r = judge(&files(&[("src/auth/login.rs", "changed")]), &f);
    assert_eq!(r.level, "high");
    assert!(
        r.reasons[0].contains("sign-in and security")
            && r.reasons[0].contains("not everything is proved")
    );

    // A check that fails now: high, whatever changed.
    let failing = vec!["step 2: `cargo test` passes".to_string()];
    let f = Facts {
        failing: &failing,
        ..proved
    };
    assert_eq!(judge(&files(&[("src/a.rs", "changed")]), &f).level, "high");

    // Removed files, no whole-project tests, or unreadable changes: medium, each said.
    let r = judge(&files(&[("old.txt", "deleted")]), &proved);
    assert_eq!(r.level, "medium");
    assert!(
        r.reasons
            .iter()
            .any(|x| x.contains("removes files: old.txt"))
    );
    let f = Facts {
        whole_tests: false,
        ..proved
    };
    assert!(
        judge(&files(&[("src/a.rs", "changed")]), &f)
            .reasons
            .iter()
            .any(|x| x.contains("no tests"))
    );
    let unread = Touched {
        files: vec![],
        read: false,
        from: "no record of the files".into(),
    };
    let r = judge(&unread, &proved);
    assert_eq!(r.level, "medium");
    assert!(r.reasons[0].contains("could not be read"));
}

#[test]
fn sensitive_areas_are_read_from_the_parts_of_a_path() {
    assert_eq!(areas("src/auth/session.rs"), vec!["sign-in and security"]);
    assert_eq!(areas("Cargo.lock"), vec!["the build and release setup"]);
    assert_eq!(
        areas(".github/workflows/ci.yml"),
        vec!["the build and release setup"]
    );
    assert_eq!(areas("app/checkout/pay.php"), vec!["money"]);
    assert!(areas("src/components/List.svelte").is_empty());
    // A word inside a longer name is not a part: "authors" is not "auth".
    assert!(areas("docs/authors.md").is_empty());
}

#[test]
fn without_a_copy_and_without_git_only_keep_is_offered_and_the_report_says_why_no_pr() {
    let w = world();
    finished_run(&w);
    let r = assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("a.txt", "changed")]),
        None,
        no_github(),
    )
    .unwrap();
    let ids: Vec<&str> = r.end.choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["keep"]);
    assert!(r.end.git.contains("does not use git"), "{}", r.end.git);
    assert!(r.end.chosen.is_none());

    // With a GitHub remote and gh working: a PR is offered too.
    let r = assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("a.txt", "changed")]),
        None,
        Ok("origin".into()),
    )
    .unwrap();
    let ids: Vec<&str> = r.end.choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["pr", "keep"]);
    assert!(r.end.git.contains("origin"));
}

/// A fake forge: GitHub or not, and every PR it was asked for (it never reaches GitHub).
struct FakeForge {
    github: Result<String, String>,
    answer: Result<String, String>,
    asked: RefCell<Vec<PullRequest>>,
}

impl FakeForge {
    fn github() -> FakeForge {
        FakeForge {
            github: Ok("origin".into()),
            answer: Ok("https://example.test/pull/7".into()),
            asked: RefCell::new(vec![]),
        }
    }
}

impl Forge for FakeForge {
    fn github(&self, _root: &Path) -> Result<String, String> {
        self.github.clone()
    }
    fn open_pr(&self, _root: &Path, pr: &PullRequest) -> Result<String, String> {
        self.asked.borrow_mut().push(pr.clone());
        self.answer.clone()
    }
}

/// A finished copy-first run in temp folders: the real project, its copy (made the way a run makes it) with one
/// changed and one added file, and the run's timeline naming the copy.
fn copy_run(w: &World) -> (tempfile::TempDir, PathBuf, String) {
    let holder = tempfile::tempdir().unwrap();
    let real = holder.path().join("shop");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("README.txt"), "A test project.\n").unwrap();
    std::fs::write(real.join("old.txt"), "to be removed\n").unwrap();
    let copy_id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &copy_id, &[]).unwrap();
    let copy = PathBuf::from(&st.copy);
    std::fs::write(copy.join("README.txt"), "A test project, changed.\n").unwrap();
    std::fs::write(copy.join("list.txt"), "the release list\n").unwrap();
    std::fs::remove_file(copy.join("old.txt")).unwrap();

    let s = step(w, "1", "Release list");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    line(
        w,
        "r1",
        None,
        "runner",
        "copy_first",
        "a copy",
        json!({"copy": copy_id}),
    );
    let c = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": "list.txt"}),
    )
    .unwrap();
    db::check_set_result(&w.db, c.id, true, "found").unwrap();
    db::step_set_status(&w.db, s.id, Status::Done).unwrap();
    line(
        w,
        "r1",
        Some(s.id),
        "runner",
        "step_done",
        "step 1 done",
        json!({"evidence": ["file list.txt exists"]}),
    );
    line(
        w,
        "r1",
        None,
        "runner",
        "run_ended",
        "1 done",
        json!({"status": "finished", "message": ""}),
    );
    db::run_end(&w.db, "r1", "finished").unwrap();
    (holder, real, copy_id)
}

#[test]
fn a_copy_first_run_reads_what_changed_from_the_copy_and_offers_apply_pr_and_keep() {
    let w = world();
    let (_holder, real, copy_id) = copy_run(&w);
    let forge = FakeForge::github();
    let r = report(&w.db, w.plan, None, &real, &forge)
        .unwrap()
        .expect("a run");
    assert!(r.changed.read, "{}", r.changed.from);
    let mut got: Vec<(String, String)> = r
        .changed
        .files
        .iter()
        .map(|c| (c.path.clone(), c.kind.clone()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            ("README.txt".into(), "changed".into()),
            ("list.txt".into(), "added".into()),
            ("old.txt".into(), "deleted".into())
        ]
    );
    assert_eq!(
        r.end.copy.as_ref().map(|c| c.id.as_str()),
        Some(copy_id.as_str())
    );
    let ids: Vec<&str> = r.end.choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["apply", "pr", "keep"]);
    // A removed file makes the risk at least medium, and says so.
    assert!(
        r.risk
            .reasons
            .iter()
            .any(|x| x.contains("removes files: old.txt"))
    );
}

#[test]
fn the_pr_is_written_from_the_run_and_opened_through_the_forge_and_recorded_then_apply_still_works()
{
    let w = world();
    let (_holder, real, copy_id) = copy_run(&w);
    let forge = FakeForge::github();

    let chosen = choose(&w.db, w.plan, "r1", "pr", &real, &forge).unwrap();
    assert_eq!(chosen.choice, "pr");
    assert_eq!(chosen.url, "https://example.test/pull/7");
    let asked = forge.asked.borrow();
    assert_eq!(asked.len(), 1);
    let pr = &asked[0];
    assert_eq!(pr.remote, "origin");
    assert!(pr.branch.starts_with("jagnar/plan-r1"), "{}", pr.branch);
    assert_eq!(pr.title, "Theme release");
    assert!(
        pr.message.contains("- Step 1: Release list"),
        "{}",
        pr.message
    );
    assert!(
        pr.body.contains("## Changelog")
            && pr.body.contains("## Evidence")
            && pr.body.contains("file list.txt exists")
    );
    assert!(pr.body.contains("## Merge risk:"), "{}", pr.body);
    let mut paths: Vec<(&str, bool)> = pr
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.content.is_some()))
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        vec![("README.txt", true), ("list.txt", true), ("old.txt", false)]
    );
    let list = pr.files.iter().find(|f| f.path == "list.txt").unwrap();
    assert_eq!(
        list.content.as_deref(),
        Some("the release list\n".as_bytes())
    );
    drop(asked);
    // The project is not changed by a PR; the choice is in the timeline as the owner's.
    assert!(!real.join("list.txt").exists());
    let lines: Vec<Event> = db::timeline_of_run(&w.db, "r1")
        .unwrap()
        .into_iter()
        .filter(|e| e.event == CHOICE_EVENT)
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].actor, "owner");
    assert_eq!(lines[0].data["url"], "https://example.test/pull/7");

    // The PR is not offered again; apply still is (the copy is open), keep is not.
    let r = report(&w.db, w.plan, Some("r1"), &real, &forge)
        .unwrap()
        .unwrap();
    let ids: Vec<&str> = r.end.choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["apply"]);
    assert_eq!(r.end.chosen.as_ref().map(|c| c.choice.as_str()), Some("pr"));
    assert!(choose(&w.db, w.plan, "r1", "pr", &real, &forge).is_err());

    let applied = choose(&w.db, w.plan, "r1", "apply", &real, &forge).unwrap();
    assert!(applied.said.starts_with("Applied"), "{}", applied.said);
    assert_eq!(
        std::fs::read_to_string(real.join("list.txt")).unwrap(),
        "the release list\n"
    );
    assert!(!real.join("old.txt").exists());
    assert_eq!(crate::copy_first::load(&copy_id).unwrap().status, "applied");
    let r = report(&w.db, w.plan, Some("r1"), &real, &forge)
        .unwrap()
        .unwrap();
    assert!(r.end.choices.is_empty(), "{:?}", r.end.choices);
    assert_eq!(r.end.chosen.unwrap().choice, "apply");
}

#[test]
fn keep_is_recorded_and_a_choice_not_offered_is_refused() {
    let w = world();
    let (_holder, real, copy_id) = copy_run(&w);
    let no = FakeForge {
        github: no_github(),
        answer: Err("never".into()),
        asked: RefCell::new(vec![]),
    };

    let err = choose(&w.db, w.plan, "r1", "pr", &real, &no).unwrap_err();
    assert!(err.contains("not open"), "{err}");
    assert!(no.asked.borrow().is_empty(), "no PR without GitHub");

    let kept = choose(&w.db, w.plan, "r1", "keep", &real, &no).unwrap();
    assert!(kept.said.contains("on the copy"));
    let r = report(&w.db, w.plan, Some("r1"), &real, &no)
        .unwrap()
        .unwrap();
    // Kept for later: apply is still open, keep is not offered twice.
    let ids: Vec<&str> = r.end.choices.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["apply"]);
    assert_eq!(r.end.chosen.unwrap().choice, "keep");
    assert!(!real.join("list.txt").exists());
    assert_eq!(crate::copy_first::load(&copy_id).unwrap().status, "working");
}

#[test]
fn a_pr_that_fails_is_said_in_the_timeline_and_nothing_is_chosen() {
    let w = world();
    let (_holder, real, _copy_id) = copy_run(&w);
    let forge = FakeForge {
        answer: Err("push refused".into()),
        ..FakeForge::github()
    };
    let err = choose(&w.db, w.plan, "r1", "pr", &real, &forge).unwrap_err();
    assert_eq!(err, "push refused");
    let lines = db::timeline_of_run(&w.db, "r1").unwrap();
    assert!(
        lines
            .iter()
            .any(|e| e.event == CHOICE_FAILED_EVENT && e.reason.contains("push refused"))
    );
    assert!(!lines.iter().any(|e| e.event == CHOICE_EVENT));
    let r = report(&w.db, w.plan, Some("r1"), &real, &forge)
        .unwrap()
        .unwrap();
    assert!(r.end.chosen.is_none());
    assert!(
        r.end.choices.iter().any(|c| c.id == "pr"),
        "it can be tried again"
    );
}

#[test]
fn a_plan_with_no_run_has_no_report() {
    let w = world();
    step(&w, "1", "Settings page");
    let dir = tempfile::tempdir().unwrap();
    assert!(
        report(&w.db, w.plan, None, dir.path(), &FakeForge::github())
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_run_with_no_copy_and_no_return_point_says_what_changed_could_not_be_read() {
    let t = touched("no-such-run-xyz", &None, "PLAN.md");
    assert!(!t.read);
    assert!(t.from.contains("no record"), "{}", t.from);
}

#[test]
fn the_github_remote_is_read_from_git_remote_output() {
    let out = "upstream\thttps://gitlab.com/x/y.git (fetch)\norigin\tgit@github.com:owner/repo.git (fetch)\n";
    assert_eq!(github_remote(out).as_deref(), Some("origin"));
    assert_eq!(
        github_remote("mine\thttps://github.com/owner/repo (push)").as_deref(),
        Some("mine")
    );
    assert!(github_remote("origin\thttps://example.com/repo.git (fetch)").is_none());
    assert!(github_remote("").is_none());
    assert_eq!(
        pr_branch("docs/PLAN-RUNNER-V2.md", "run-1a2b3c4d5e"),
        "jagnar/plan-runner-v2-run1a2b3"
    );
}

#[test]
fn the_real_forge_offers_no_pr_for_a_folder_without_git_or_without_a_github_remote() {
    let dir = tempfile::tempdir().unwrap();
    let err = GhForge.github(dir.path()).unwrap_err();
    assert!(err.contains("does not use git"), "{err}");
    if crate::git::run_for_test(dir.path(), &["init", "-q"]).is_ok() {
        let err = GhForge.github(dir.path()).unwrap_err();
        assert!(err.contains("no GitHub remote"), "{err}");
    }
}

#[test]
fn claims_the_runner_said_do_not_hold_the_step_are_not_reported_as_not_proved() {
    let w = world();
    let s = step(&w, "1", "Greeting");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, Status::Done).unwrap();
    line(
        &w,
        "r1",
        None,
        "runner",
        "run_ended",
        "1 done",
        json!({
            "status": "finished", "message": "",
            "not_verified": [
                ["1", "the diff adds a greeting (about the diff itself, which the report shows; it does not hold the step)"],
                ["1", "Node 20 is installed (a fact about the setup, not the step's work; it does not hold the step)"],
                ["1", "the README explains the greeting (no proof given)"],
            ],
        }),
    );
    db::run_end(&w.db, "r1", "finished").unwrap();
    let r = assemble(&w.db, w.plan, "r1", files(&[]), None, no_github()).unwrap();
    // The claims that do not hold the step are gone; the proofless one of a done step with no failed check is extra.
    assert!(r.not_verified.is_empty(), "{:?}", r.not_verified);
    assert_eq!(
        r.unchecked_extra,
        vec![Item {
            step: "1".into(),
            text: "the README explains the greeting (no proof given)".into()
        }]
    );
}

#[test]
fn while_at_work_claims_that_do_not_hold_the_step_are_not_reported_as_not_proved() {
    let w = world();
    let s = step(&w, "1", "Greeting");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, Status::Working).unwrap();
    line(
        &w,
        "r1",
        Some(s.id),
        "runner",
        claims::NOT_VERIFIED_EVENT,
        "claim \"the diff adds a greeting\": not verified (about the diff itself, which the report shows; it does not hold the step)",
        json!({}),
    );
    line(
        &w,
        "r1",
        Some(s.id),
        "runner",
        claims::NOT_VERIFIED_EVENT,
        "claim \"the page looks right\": not verified (only a person can judge it; no proof the runner can run)",
        json!({}),
    );
    let r = assemble(&w.db, w.plan, "r1", files(&[]), None, no_github()).unwrap();
    assert_eq!(r.not_verified.len(), 1, "{:?}", r.not_verified);
    assert!(r.not_verified[0].text.contains("the page looks right"));
}

/// The report's cost is what the run really spent, the same total its run_ended line gives: spend outside the steps
/// (the plan's judge, its end fixes) is its own line, so the parts add up. (Mac 2026-12-10, plan "Short links": the
/// timeline said $1.9407 spent, the report $1.48.)
#[test]
fn the_reports_cost_is_the_runs_own_total_with_the_spend_outside_the_steps_as_its_own_line() {
    let w = world();
    let s1 = step(&w, "1", "Count the words");
    let s2 = step(&w, "2", "Show the top ten");
    let attempt = |s: &Step, run: &str, cost: f64| {
        let a = db::attempt_start(&w.db, s.id, run, "m", "", "", 0).unwrap();
        db::attempt_finish(&w.db, a.id, "done", 1, "", cost).unwrap();
    };
    db::run_start(&w.db, w.plan, "r0").unwrap();
    attempt(&s1, "r0", 0.5);
    line(
        &w,
        "r0",
        None,
        "runner",
        "run_ended",
        "0 done, 0 set aside, 2 waiting, $0.7000 spent",
        json!({"status": "stopped", "message": "Stopped by you.", "cost_usd": 0.7}),
    );
    db::run_end(&w.db, "r0", "stopped").unwrap();

    db::run_start(&w.db, w.plan, "r1").unwrap();
    attempt(&s1, "r1", 1.345);
    attempt(&s2, "r1", 1.731);
    line(
        &w,
        "r1",
        None,
        "runner",
        "run_ended",
        "2 done, 0 set aside, 0 waiting, $4.5212 spent",
        json!({"status": "finished", "message": "", "cost_usd": 4.5212}),
    );
    db::run_end(&w.db, "r1", "finished").unwrap();

    let r = assemble(&w.db, w.plan, "r1", files(&[]), None, no_github()).unwrap();
    assert!((r.run_usd - 4.5212).abs() < 1e-9, "{}", r.run_usd);
    assert!((r.usd - (0.7 + 4.5212)).abs() < 1e-9, "{}", r.usd);
    assert_eq!(r.spend.len(), 3, "{:?}", r.spend);
    let rest = &r.spend[2];
    assert_eq!(rest.title, "judge and reviews outside the steps");
    assert!(rest.step.is_empty());
    assert!((rest.run_usd - (4.5212 - 1.345 - 1.731)).abs() < 1e-9);
    assert!((rest.usd - (0.2 + 4.5212 - 1.345 - 1.731)).abs() < 1e-9);
    let parts: f64 = r.spend.iter().map(|p| p.run_usd).sum();
    assert!((parts - r.run_usd).abs() < 1e-9, "the parts add up");
    let all: f64 = r.spend.iter().map(|p| p.usd).sum();
    assert!(
        (all - r.usd).abs() < 1e-9,
        "the parts add up in all runs too"
    );
}

fn claim_run(w: &World, check_ok: bool, status: Status) -> Report {
    let s = step(w, "2", "Invoice");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, status).unwrap();
    let c = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"command": "python3 -m py_compile invoice.py"}),
    )
    .unwrap();
    db::check_set_result(&w.db, c.id, check_ok, "").unwrap();
    line(
        w,
        "r1",
        None,
        "runner",
        "run_ended",
        "1 done",
        json!({
            "status": "finished", "message": "",
            "not_verified": [
                ["2", "`python3 -m py_compile invoice.py` passes (no proof given)"],
                ["2", "it prints exactly five lines (no proof given)"],
            ],
        }),
    );
    db::run_end(&w.db, "r1", "finished").unwrap();
    assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("src/db/schema.sql", "modified")]),
        None,
        no_github(),
    )
    .unwrap()
}

#[test]
fn no_proof_claims_of_a_done_step_with_green_checks_are_folded_and_do_not_raise_risk() {
    let w = world();
    let r = claim_run(&w, true, Status::Done);
    assert!(r.not_verified.is_empty(), "{:?}", r.not_verified);
    assert_eq!(r.unchecked_extra.len(), 1);
    assert!(r.unchecked_extra[0].text.contains("five lines"));
    assert!(
        !r.risk.reasons.iter().any(|x| x.contains("not proved")),
        "{:?}",
        r.risk
    );
    assert!(
        !r.risk
            .reasons
            .iter()
            .any(|x| x.contains("not everything is proved")),
        "{:?}",
        r.risk
    );
    assert_eq!(r.risk.level, "medium");
}

#[test]
fn no_proof_claims_stay_not_proved_when_the_step_checks_failed_or_it_is_not_done() {
    let w = world();
    let r = claim_run(&w, false, Status::Done);
    assert_eq!(r.not_verified.len(), 2);
    assert!(r.unchecked_extra.is_empty());
    let w = world();
    let r = claim_run(&w, true, Status::Working);
    assert_eq!(r.not_verified.len(), 2);
    assert!(r.unchecked_extra.is_empty());
}

fn person_run(w: &World, status: Status, claim: &str) -> Report {
    let s = step(w, "2", "Invoice");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, status).unwrap();
    let c = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"command": "python3 -m py_compile invoice.py"}),
    )
    .unwrap();
    db::check_set_result(&w.db, c.id, true, "").unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        None,
        runjudge::OWNER_FACT,
        "The owner answered in the start form: Which currency sign?: Tk",
        "",
    )
    .unwrap();
    line(
        w,
        "r1",
        None,
        "runner",
        "run_ended",
        "1 done",
        json!({
            "status": "finished", "message": "",
            "not_verified": [["2", claim]],
        }),
    );
    db::run_end(&w.db, "r1", "finished").unwrap();
    assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("src/invoice.py", "modified")]),
        None,
        no_github(),
    )
    .unwrap()
}

const OWNER_CLAIM: &str = "The owner's earlier answers fixed the sign as \"Tk\", placed before the number (only a person can judge it; no proof the runner can run)";

#[test]
fn a_claim_restating_an_owner_answer_is_settled_and_does_not_raise_risk() {
    let w = world();
    let r = person_run(&w, Status::Done, OWNER_CLAIM);
    assert!(r.not_verified.is_empty(), "{:?}", r.not_verified);
    assert!(r.unchecked_extra.is_empty(), "{:?}", r.unchecked_extra);
    assert!(
        !r.risk.reasons.iter().any(|x| x.contains("not proved")),
        "{:?}",
        r.risk
    );
}

#[test]
fn another_only_a_person_claim_of_a_green_done_step_is_folded_and_a_not_done_step_keeps_it() {
    let w = world();
    let r = person_run(
        &w,
        Status::Done,
        "the text reads well (only a person can judge it; no proof the runner can run)",
    );
    assert!(r.not_verified.is_empty());
    assert_eq!(r.unchecked_extra.len(), 1);
    let w = world();
    let r = person_run(&w, Status::Working, OWNER_CLAIM);
    assert_eq!(r.not_verified.len(), 1);
}

fn person_check_run(w: &World, status: Status) -> Report {
    let s = step(w, "2", "Board");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, status).unwrap();
    let c = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "command",
        &json!({"command": "npm test"}),
    )
    .unwrap();
    db::check_set_result(&w.db, c.id, true, "").unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "words",
        &json!({"text": "the page shows the note"}),
    )
    .unwrap();
    line(
        w,
        "r1",
        None,
        "runner",
        "run_ended",
        "1 done",
        json!({
            "status": "finished", "message": "",
            "not_verified": [["2", "GET /health answers ok (no proof given)"]],
        }),
    );
    db::run_end(&w.db, "r1", "finished").unwrap();
    assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("server.js", "modified")]),
        None,
        no_github(),
    )
    .unwrap()
}

/// Bank b10 live run: "Waiting: 1 waiting for you, 8 not proved" with every runnable check green, because a step with
/// a check only a person can judge, or a step waiting for the owner, kept its proofless claims as not proved. A claim
/// with no proof holds nothing; for a step done or waiting for the owner with no failed check it is an extra claim.
#[test]
fn no_proof_claims_of_a_settled_step_with_a_person_check_are_extras() {
    for status in [Status::Done, Status::Waiting] {
        let w = world();
        let r = person_check_run(&w, status);
        assert!(
            r.not_verified.is_empty(),
            "{status:?}: {:?}",
            r.not_verified
        );
        assert_eq!(r.unchecked_extra.len(), 1, "{status:?}");
    }
    let w = world();
    let r = person_check_run(&w, Status::SetAside);
    assert_eq!(r.not_verified.len(), 1);
}

/// While the run is at work the report reads claims from their timeline lines: the one line of proofless claims
/// gives each claim.
#[test]
fn the_one_line_of_proofless_claims_reads_as_each_claim_while_the_run_works() {
    let w = world();
    let s = step(&w, "2", "Board");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s.id, Status::SetAside).unwrap();
    line(
        &w,
        "r1",
        Some(s.id),
        "runner",
        claims::NO_PROOF_EVENT,
        "step 2: 2 claims came without a proof",
        json!({"claims": [{"claim": "a works"}, {"claim": "b works"}]}),
    );
    let r = assemble(
        &w.db,
        w.plan,
        "r1",
        files(&[("server.js", "modified")]),
        None,
        no_github(),
    )
    .unwrap();
    let texts: Vec<&str> = r.not_verified.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        texts,
        vec!["a works (no proof given)", "b works (no proof given)"]
    );
}
