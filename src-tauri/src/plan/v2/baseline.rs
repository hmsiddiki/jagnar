//! The clean start and the whole-project compare (docs/RUNNER-V2.md section 5, stage d; V-15).
//!
//! Before step 1 the runner runs the project's tests (and its static checks) once and keeps what each one showed:
//! per test where the runner prints names, else the count, else the exit code. After a step the same commands run
//! again and are compared with the clean start: a test that passed then and fails now is the step's fault, a new
//! test or issue that fails is the step's fault, and a test that already failed at the start is **known**: it is
//! never blamed on a step and is listed in the end report.

use super::checks::{Env, hide, tail};
use super::db::{self, Res};
use super::testcount::{self, Count, plain};
use crate::store::{Db, now};
use regex::Regex;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// One command the clean start runs: the project's tests, or a static check (type check, lint; step 11).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    /// `tests` or `static`.
    pub kind: String,
    pub command: String,
}

/// What one probe showed.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub kind: String,
    pub command: String,
    pub exit_ok: bool,
    /// The test count, when it could be read (tests only).
    pub count: Option<Count>,
    /// Per test (or per static issue): passed or not. Static issues are always `false`.
    pub items: BTreeMap<String, bool>,
    pub tail: String,
}

impl Snapshot {
    fn failing(&self) -> impl Iterator<Item = &String> {
        self.items.iter().filter(|(_, ok)| !**ok).map(|(k, _)| k)
    }
    fn passing(&self) -> usize {
        self.items.values().filter(|ok| **ok).count()
    }
    fn failed_count(&self) -> Option<u64> {
        self.count
            .map(|c| c.failed)
            .or_else(|| (!self.items.is_empty()).then(|| self.failing().count() as u64))
    }
}

/// A step's whole-project result, compared with the clean start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compare {
    pub ok: bool,
    /// Passed at the clean start, fail now: the step's fault.
    pub broke: Vec<String>,
    /// Not there at the clean start, fail now (a new failing test, a new static error): the step's fault.
    pub new_failing: Vec<String>,
    /// Failed at the clean start and still fail: known, not blamed.
    pub known: Vec<String>,
    /// Failed at the clean start, pass now.
    pub fixed: Vec<String>,
    /// Passed at the clean start and no longer run.
    pub gone: Vec<String>,
    /// Plain lines for the attempt's failures and the timeline (counts, exit codes, what could not be read).
    pub notes: Vec<String>,
}

fn re(s: &str) -> Regex {
    Regex::new(s).unwrap()
}

/// Per-test results from a test run's output, for the runners that print test names: cargo, go, pytest (verbose
/// lines and the short summary), jest/vitest, phpunit (failures), dotnet, flutter/dart. The last line about a test
/// wins. Runners that print no names give an empty map, and the count stands in.
pub fn per_test(output: &str) -> BTreeMap<String, bool> {
    static CARGO: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^test (.+?) \.\.\. (ok|FAILED)\s*$"));
    static GO: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*--- (PASS|FAIL): (\S+)"));
    static PYTEST_V: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^(\S+::\S+) (PASSED|FAILED|ERROR)\b"));
    static PYTEST_S: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^(FAILED|ERROR) (\S+::\S+)"));
    static JS: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^\s*(✓|√|✔|✕|×|✗)\s+(.+?)(?:\s+\(?\d+(?:\.\d+)?\s*m?s\)?)?\s*$"));
    static VITEST_FAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*FAIL\s+(\S+ > .+?)\s*$"));
    static PHPUNIT: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\d+\) ([\w\\]+::\w+)"));
    static DOTNET: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?m)^\s*(Passed|Failed|passed|failed) ([\w.]+(?:\([^)]*\))?)(?:\s+\[[^\]]*\]|\s+\(\d+\s*m?s\))?\s*$",
        )
    });
    static FLUTTER: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^\d\d:\d\d \+\d+(?: ~\d+)?(?: -\d+)?: (.+?)\s*$"));

    let o = plain(output);
    let mut m: BTreeMap<String, bool> = BTreeMap::new();
    for c in CARGO.captures_iter(&o) {
        m.insert(c[1].trim().to_string(), &c[2] == "ok");
    }
    for c in GO.captures_iter(&o) {
        m.insert(c[2].to_string(), &c[1] == "PASS");
    }
    for c in PYTEST_V.captures_iter(&o) {
        m.insert(c[1].to_string(), &c[2] == "PASSED");
    }
    for c in PYTEST_S.captures_iter(&o) {
        m.insert(c[2].to_string(), false);
    }
    for c in JS.captures_iter(&o) {
        let name = c[2].trim();
        // vitest's file lines ("✓ src/a.test.ts (3 tests)") are not tests.
        if name.ends_with(" tests)") || name.ends_with(" test)") {
            continue;
        }
        m.insert(name.to_string(), matches!(&c[1], "✓" | "√" | "✔"));
    }
    for c in VITEST_FAIL.captures_iter(&o) {
        m.insert(c[1].to_string(), false);
    }
    for c in PHPUNIT.captures_iter(&o) {
        m.insert(c[1].to_string(), false);
    }
    for c in DOTNET.captures_iter(&o) {
        m.insert(c[2].to_string(), c[1].eq_ignore_ascii_case("passed"));
    }
    for c in FLUTTER.captures_iter(&o) {
        let line = c[1].trim();
        if line.starts_with("loading ")
            || line.starts_with("All tests passed")
            || line.starts_with("Some tests failed")
        {
            continue;
        }
        match line.strip_suffix("[E]") {
            Some(name) => m.insert(name.trim().to_string(), false),
            None => m.insert(line.to_string(), true),
        };
    }
    m
}

/// The commands the clean start runs: the plan's own `tests` checks (plan level), else the project's test
/// command as detected from its files; then the project's static checks (static_scan.rs).
pub fn probes(db: &Db, plan_id: i64, root: &std::path::Path) -> Res<Vec<Probe>> {
    let mut out: Vec<Probe> = Vec::new();
    for c in db::checks(db, plan_id, None)? {
        if c.kind == "tests" {
            let command = c.spec["command"].as_str().unwrap_or("").trim().to_string();
            if !command.is_empty() && !out.iter().any(|p| p.command == command) {
                out.push(Probe {
                    kind: "tests".into(),
                    command,
                });
            }
        }
    }
    if out.is_empty() {
        let command = crate::projects::detect(root)
            .settings
            .test_command
            .trim()
            .to_string();
        if !command.is_empty() {
            out.push(Probe {
                kind: "tests".into(),
                command,
            });
        }
    }
    for command in super::static_scan::commands(root) {
        out.push(Probe {
            kind: "static".into(),
            command,
        });
    }
    Ok(out)
}

/// Runs one probe in the project (or its copy).
pub fn take(probe: &Probe, env: &Env) -> Snapshot {
    let (exit_ok, output) =
        match crate::checks::run_with_env(&env.root, &probe.command, env.timeout, &env.vars) {
            Ok(r) => {
                let mut out = r.output;
                if r.timed_out {
                    out.push_str("\n(timed out)");
                }
                (r.ok && !r.timed_out, out)
            }
            Err(e) => (false, format!("could not run `{}`: {e}", probe.command)),
        };
    let output = hide(&output, &env.vars);
    let (count, items) = if probe.kind == "static" {
        (None, super::static_scan::issues(&output, &env.root))
    } else {
        (
            testcount::count(&probe.command, &output).map(|(_, c)| c),
            per_test(&output),
        )
    };
    Snapshot {
        kind: probe.kind.clone(),
        command: probe.command.clone(),
        exit_ok,
        count,
        items,
        tail: tail(&output, 2000),
    }
}

/// Keeps a run's clean start.
pub fn record(db: &Db, plan_id: i64, run_id: &str, snaps: &[Snapshot]) -> Res<()> {
    let c = db.conn();
    c.execute("DELETE FROM v2_clean_start WHERE run_id = ?1", [run_id])?;
    for s in snaps {
        c.execute(
            "INSERT INTO v2_clean_start (plan_id, run_id, kind, command, exit_ok, ran, failed, items, tail, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                plan_id,
                run_id,
                s.kind,
                s.command,
                s.exit_ok,
                s.count.map(|c| c.ran as i64),
                s.count.map(|c| c.failed as i64),
                serde_json::to_string(&s.items).unwrap_or_else(|_| "{}".into()),
                s.tail,
                now()
            ],
        )?;
    }
    Ok(())
}

/// A run's clean start, in the order it was taken. Empty when none was taken.
pub fn load(db: &Db, run_id: &str) -> Res<Vec<Snapshot>> {
    let c = db.conn();
    let mut q = c.prepare(
        "SELECT kind, command, exit_ok, ran, failed, items, tail FROM v2_clean_start WHERE run_id = ?1 ORDER BY id",
    )?;
    let rows = q.query_map([run_id], |r| {
        let ran: Option<i64> = r.get(3)?;
        let failed: Option<i64> = r.get(4)?;
        let items: String = r.get(5)?;
        Ok(Snapshot {
            kind: r.get(0)?,
            command: r.get(1)?,
            exit_ok: r.get(2)?,
            count: ran.map(|ran| Count {
                ran: ran as u64,
                failed: failed.unwrap_or(0) as u64,
            }),
            items: serde_json::from_str(&items).unwrap_or_default(),
            tail: r.get(6)?,
        })
    })?;
    rows.collect()
}

/// Before step 1: runs every probe once, keeps the results and writes one timeline line naming what already
/// fails (known, never blamed).
pub fn clean_start(db: &Db, plan_id: i64, run_id: &str, env: &Env) -> Res<Vec<Snapshot>> {
    let snaps: Vec<Snapshot> = probes(db, plan_id, &env.root)?
        .iter()
        .map(|p| take(p, env))
        .collect();
    record(db, plan_id, run_id, &snaps)?;
    let known: Vec<&String> = snaps.iter().flat_map(|s| s.failing()).collect();
    let reason = if snaps.is_empty() {
        "no test command found; steps are judged by their own checks".to_string()
    } else if known.is_empty() && snaps.iter().all(|s| s.exit_ok) {
        "everything passes at the start".to_string()
    } else {
        let failing: u64 = snaps.iter().filter_map(|s| s.failed_count()).sum();
        format!("{failing} already failing at the start (known, not blamed on a step)")
    };
    let data = json!({
        "probes": snaps.iter().map(|s| json!({
            "kind": s.kind, "command": s.command, "exit_ok": s.exit_ok,
            "ran": s.count.map(|c| c.ran), "failed": s.count.map(|c| c.failed),
        })).collect::<Vec<Value>>(),
        "known": known,
    });
    db::timeline_add(
        db,
        plan_id,
        Some(run_id),
        None,
        "runner",
        "clean_start",
        &reason,
        &data,
    )?;
    Ok(snaps)
}

/// Compares one probe's result now with the clean start.
pub fn compare(start: &Snapshot, now: &Snapshot) -> Compare {
    let mut c = Compare::default();
    for (name, ok) in &now.items {
        match (start.items.get(name), ok) {
            (Some(true), false) => c.broke.push(name.clone()),
            (None, false) => c.new_failing.push(name.clone()),
            (Some(false), false) => c.known.push(name.clone()),
            (Some(false), true) => c.fixed.push(name.clone()),
            _ => {}
        }
    }
    // A test that passed at the start and is no longer listed, when this runner lists passing tests at all.
    if now.passing() > 0 {
        for (name, ok) in &start.items {
            if *ok && !now.items.contains_key(name) {
                c.gone.push(name.clone());
            }
        }
    }
    let blamed = !c.broke.is_empty() || !c.new_failing.is_empty();
    let fewer = match (start.count, now.count) {
        (Some(a), Some(b)) => b.ran < a.ran,
        _ => now.passing() < start.passing(),
    };
    let gone_fails = !c.gone.is_empty() && fewer;
    let mut more_failing = false;
    if !blamed {
        // Names could not be read (or not all of them): the counts stand in, then the exit code.
        match (start.failed_count(), now.failed_count()) {
            (a, Some(b)) if b > a.unwrap_or(0) => {
                more_failing = true;
                c.notes.push(format!(
                    "{b} failing now, {} at the clean start",
                    a.unwrap_or(0)
                ));
            }
            (_, None) if !now.exit_ok && start.exit_ok => {
                more_failing = true;
                c.notes.push(
                    "passed at the clean start, fails now (no test names or count could be read)"
                        .into(),
                );
            }
            (_, None) if !now.exit_ok => {
                c.notes.push(
                    "failed at the clean start too (count not read); not blamed on this step"
                        .into(),
                );
            }
            _ => {}
        }
    }
    if let (Some(a), Some(b)) = (start.count, now.count)
        && a.ran > 0
        && b.ran == 0
    {
        more_failing = true;
        c.notes
            .push(format!("0 tests ran now, {} at the clean start", a.ran));
    }
    if gone_fails {
        c.notes.push(format!(
            "{} passing test(s) from the clean start no longer run",
            c.gone.len()
        ));
    }
    c.ok = !blamed && !more_failing && !gone_fails;
    c
}

/// Lines naming what a failed compare blames on the step, for the attempt's failures.
pub fn failures(c: &Compare) -> Vec<String> {
    let mut out = Vec::new();
    for n in &c.broke {
        out.push(format!("passed at the clean start, fails now: {n}"));
    }
    for n in &c.new_failing {
        out.push(format!("fails (new): {n}"));
    }
    if !c.gone.is_empty() && !c.ok {
        for n in &c.gone {
            out.push(format!("passed at the clean start, no longer runs: {n}"));
        }
    }
    if !c.ok {
        out.extend(c.notes.iter().cloned());
    }
    out
}

/// After a step (stage d): runs the clean start's test commands again, compares each with its start, and writes
/// one timeline line. A run with no clean start (no test command) passes with a note.
pub fn check_step(db: &Db, plan_id: i64, run_id: &str, step_id: i64, env: &Env) -> Res<Compare> {
    check_kind(db, plan_id, run_id, step_id, env, "tests")
}

/// Runs the clean start's commands of one kind (`tests`, or `static` for stage c) again and compares them.
pub fn check_kind(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    step_id: i64,
    env: &Env,
    kind: &str,
) -> Res<Compare> {
    let starts: Vec<Snapshot> = load(db, run_id)?
        .into_iter()
        .filter(|s| s.kind == kind)
        .collect();
    let mut all = Compare {
        ok: true,
        ..Default::default()
    };
    for start in &starts {
        let now = take(
            &Probe {
                kind: start.kind.clone(),
                command: start.command.clone(),
            },
            env,
        );
        let c = compare(start, &now);
        all.ok &= c.ok;
        all.broke.extend(c.broke);
        all.new_failing.extend(c.new_failing);
        all.known.extend(c.known);
        all.fixed.extend(c.fixed);
        all.gone.extend(c.gone);
        all.notes.extend(
            c.notes
                .into_iter()
                .map(|n| format!("`{}`: {n}", start.command)),
        );
    }
    let (what, prefix) = if kind == "static" {
        ("static checks", "static")
    } else {
        ("whole project", "whole_project")
    };
    if starts.is_empty() {
        all.notes.push(if kind == "static" {
            "no static checks in this project".to_string()
        } else {
            "no clean start (no test command); judged by the step's own checks".to_string()
        });
    }
    let (event, reason) = if all.ok {
        let mut r = format!("{what}: nothing new broken");
        if !all.known.is_empty() {
            r.push_str(&format!(
                " ({} known from the clean start)",
                all.known.len()
            ));
        }
        (format!("{prefix}_passed"), r)
    } else {
        (format!("{prefix}_failed"), failures(&all).join("; "))
    };
    let data = json!({
        "broke": all.broke, "new_failing": all.new_failing, "known": all.known,
        "fixed": all.fixed, "gone": all.gone, "notes": all.notes,
    });
    db::timeline_add(
        db,
        plan_id,
        Some(run_id),
        Some(step_id),
        "runner",
        &event,
        &reason,
        &data,
    )?;
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::v2::db::{NewStep, check_add, plan_open, step_add, timeline};

    fn snap(items: &[(&str, bool)], count: Option<(u64, u64)>, exit_ok: bool) -> Snapshot {
        Snapshot {
            kind: "tests".into(),
            command: "t".into(),
            exit_ok,
            count: count.map(|(ran, failed)| Count { ran, failed }),
            items: items.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            tail: String::new(),
        }
    }

    #[test]
    fn names_from_each_runner() {
        let cargo = "running 3 tests\ntest a::one ... ok\ntest a::two ... FAILED\ntest a::three ... ignored\n";
        let m = per_test(cargo);
        assert_eq!(m.get("a::one"), Some(&true));
        assert_eq!(m.get("a::two"), Some(&false));
        assert!(!m.contains_key("a::three"));

        let go = "=== RUN   TestA\n--- PASS: TestA (0.00s)\n=== RUN   TestB\n--- FAIL: TestB (0.01s)\nFAIL\n";
        let m = per_test(go);
        assert_eq!((m["TestA"], m["TestB"]), (true, false));

        let pytest_v = "tests/test_a.py::test_one PASSED                [ 50%]\ntests/test_a.py::test_two FAILED [100%]\n";
        let m = per_test(pytest_v);
        assert_eq!(
            (
                m["tests/test_a.py::test_one"],
                m["tests/test_a.py::test_two"]
            ),
            (true, false)
        );
        let pytest_short =
            "=== short test summary info ===\nFAILED tests/test_a.py::test_two - assert 1 == 2\n";
        assert!(!per_test(pytest_short)["tests/test_a.py::test_two"]);

        let jest = " PASS  src/a.test.js\n  ✓ adds numbers (3 ms)\n  ✕ subtracts numbers (2 ms)\n";
        let m = per_test(jest);
        assert_eq!((m["adds numbers"], m["subtracts numbers"]), (true, false));
        let vitest = " ✓ src/b.test.ts (2 tests) 4ms\n FAIL  src/c.test.ts > math > divides\n";
        let m = per_test(vitest);
        assert!(!m.keys().any(|k| k.contains("(2 tests)")));
        assert!(!m["src/c.test.ts > math > divides"]);

        let phpunit = "There was 1 failure:\n\n1) Tests\\CartTest::testTotal\nFailed asserting that 3 matches 4.\n";
        assert!(!per_test(phpunit)["Tests\\CartTest::testTotal"]);

        let dotnet = "  Passed Shop.Tests.CartTests.AddsItem [12 ms]\n  Failed Shop.Tests.CartTests.Total [3 ms]\n";
        let m = per_test(dotnet);
        assert_eq!(
            (
                m["Shop.Tests.CartTests.AddsItem"],
                m["Shop.Tests.CartTests.Total"]
            ),
            (true, false)
        );

        let flutter = "00:01 +0: loading /app/test/a_test.dart\n00:02 +1: adds\n00:02 +1 -1: subtracts [E]\n00:02 +1 -1: Some tests failed.\n";
        let m = per_test(flutter);
        assert_eq!((m["adds"], m["subtracts"]), (true, false));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn v15_broken_is_blamed_known_is_not() {
        let start = snap(
            &[("a", true), ("b", false), ("c", true)],
            Some((3, 1)),
            false,
        );
        // b already failed: known, not blamed.
        let now = snap(
            &[("a", true), ("b", false), ("c", true)],
            Some((3, 1)),
            false,
        );
        let c = compare(&start, &now);
        assert!(c.ok, "{c:?}");
        assert_eq!(c.known, vec!["b"]);
        // a broke: the step's fault, and b stays known.
        let now = snap(
            &[("a", false), ("b", false), ("c", true)],
            Some((3, 2)),
            false,
        );
        let c = compare(&start, &now);
        assert!(!c.ok);
        assert_eq!(c.broke, vec!["a"]);
        assert_eq!(c.known, vec!["b"]);
        // A new failing test is the step's fault too; a fixed one is noted.
        let now = snap(
            &[("a", true), ("b", true), ("c", true), ("d", false)],
            Some((4, 1)),
            false,
        );
        let c = compare(&start, &now);
        assert!(!c.ok);
        assert_eq!(c.new_failing, vec!["d"]);
        assert_eq!(c.fixed, vec!["b"]);
    }

    #[test]
    fn counts_and_exit_codes_stand_in_for_names() {
        // No names: one more failing than at the start.
        let c = compare(
            &snap(&[], Some((10, 1)), false),
            &snap(&[], Some((10, 2)), false),
        );
        assert!(!c.ok && c.notes[0].contains("2 failing now, 1 at the clean start"));
        // Same count failing as at the start: known.
        assert!(
            compare(
                &snap(&[], Some((10, 1)), false),
                &snap(&[], Some((10, 1)), false)
            )
            .ok
        );
        // 0 ran now when some ran at the start.
        assert!(
            !compare(
                &snap(&[], Some((10, 0)), true),
                &snap(&[], Some((0, 0)), true)
            )
            .ok
        );
        // Nothing readable: the exit code.
        assert!(!compare(&snap(&[], None, true), &snap(&[], None, false)).ok);
        let c = compare(&snap(&[], None, false), &snap(&[], None, false));
        assert!(c.ok && c.notes[0].contains("not blamed"));
    }

    #[test]
    fn a_passing_test_that_no_longer_runs() {
        let start = snap(&[("a", true), ("b", true)], Some((2, 0)), true);
        // Renamed: same number ran, not a failure.
        let c = compare(
            &start,
            &snap(&[("a", true), ("b2", true)], Some((2, 0)), true),
        );
        assert!(c.ok && c.gone == vec!["b"]);
        // Removed: fewer ran.
        let c = compare(&start, &snap(&[("a", true)], Some((1, 0)), true));
        assert!(!c.ok);
        assert!(failures(&c).iter().any(|l| l.contains("no longer runs: b")));
    }

    #[test]
    fn clean_start_then_a_step_that_breaks_a_test() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            p.id,
            &NewStep {
                number: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
        )
        .unwrap();
        // A fake test runner: prints cargo lines from a file the "step" edits.
        std::fs::write(
            dir.path().join("results"),
            "test a ... ok\ntest b ... FAILED\n",
        )
        .unwrap();
        let cmd = "cat results; echo 'test result: FAILED. 1 passed; 1 failed;'; exit 1";
        check_add(&db, p.id, None, "tests", &json!({"command": cmd})).unwrap();
        let env = Env::new(dir.path());

        let snaps = clean_start(&db, p.id, "run1", &env).unwrap();
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].count, Some(Count { ran: 2, failed: 1 }));
        assert_eq!(load(&db, "run1").unwrap(), snaps);

        // The step leaves things as they were: b is known, nothing blamed.
        let c = check_step(&db, p.id, "run1", s.id, &env).unwrap();
        assert!(c.ok && c.known == vec!["b"], "{c:?}");

        // The step breaks a.
        std::fs::write(
            dir.path().join("results"),
            "test a ... FAILED\ntest b ... FAILED\n",
        )
        .unwrap();
        let c = check_step(&db, p.id, "run1", s.id, &env).unwrap();
        assert!(
            !c.ok && c.broke == vec!["a"] && c.known == vec!["b"],
            "{c:?}"
        );

        let events: Vec<(String, String)> = timeline(&db, p.id, 0)
            .unwrap()
            .into_iter()
            .map(|e| (e.event, e.reason))
            .collect();
        assert_eq!(events[0].0, "clean_start");
        assert!(events[0].1.contains("1 already failing"), "{:?}", events[0]);
        assert_eq!(events[1].0, "whole_project_passed");
        assert_eq!(events[2].0, "whole_project_failed");
        assert!(
            events[2]
                .1
                .contains("passed at the clean start, fails now: a"),
            "{:?}",
            events[2]
        );
    }

    #[test]
    fn no_test_command_means_no_clean_start() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            p.id,
            &NewStep {
                number: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let env = Env::new(dir.path());
        assert!(clean_start(&db, p.id, "r", &env).unwrap().is_empty());
        let c = check_step(&db, p.id, "r", s.id, &env).unwrap();
        assert!(c.ok && c.notes[0].contains("no clean start"));
    }
}
