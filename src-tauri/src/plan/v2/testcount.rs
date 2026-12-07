//! Test counts from the output of the common test runners: cargo, vitest, jest, phpunit, pytest, flutter/dart, go
//! and dotnet (docs/RUNNER-V2.md section 5). A `tests` check passes only when tests really ran: 0 ran is a fail
//! (V-3), fewer than the check's minimum is a fail, any failed test is a fail. A runner whose count can't be read
//! is judged by its exit code, and the timeline says "count not read".

use super::checks::Outcome;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub ran: u64,
    pub failed: u64,
}

fn n(c: &regex::Captures, i: usize) -> u64 {
    c.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0)
}

fn re(s: &str) -> Regex {
    Regex::new(s).unwrap()
}

/// Output with terminal colours taken out.
pub fn plain(output: &str) -> String {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| re(r"\x1b\[[0-9;?]*[A-Za-z]"));
    ANSI.replace_all(output, "").to_string()
}

fn cargo(o: &str) -> Option<Count> {
    static R: LazyLock<Regex> =
        LazyLock::new(|| re(r"test result: \w+\. (\d+) passed; (\d+) failed"));
    let mut c = Count { ran: 0, failed: 0 };
    let mut any = false;
    for m in R.captures_iter(o) {
        any = true;
        c.ran += n(&m, 1) + n(&m, 2);
        c.failed += n(&m, 2);
    }
    any.then_some(c)
}

fn jest(o: &str) -> Option<Count> {
    static R: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^Tests:\s+(.*?)(\d+) total"));
    let m = R.captures_iter(o).last()?;
    let parts = m.get(1).map(|x| x.as_str()).unwrap_or("");
    let get = |w: &str| -> u64 {
        Regex::new(&format!(r"(\d+) {w}"))
            .unwrap()
            .captures(parts)
            .map(|c| n(&c, 1))
            .unwrap_or(0)
    };
    let failed = get("failed");
    let passed = get("passed");
    Some(Count {
        ran: passed + failed,
        failed,
    })
}

fn vitest(o: &str) -> Option<Count> {
    static R: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*Tests\s+(.*)\((\d+)\)"));
    let m = R.captures_iter(o).last()?;
    let parts = m.get(1).map(|x| x.as_str()).unwrap_or("");
    let get = |w: &str| -> u64 {
        Regex::new(&format!(r"(\d+) {w}"))
            .unwrap()
            .captures(parts)
            .map(|c| n(&c, 1))
            .unwrap_or(0)
    };
    let failed = get("failed");
    let passed = get("passed");
    Some(Count {
        ran: passed + failed,
        failed,
    })
}

fn phpunit(o: &str) -> Option<Count> {
    static OK: LazyLock<Regex> = LazyLock::new(|| re(r"OK \((\d+) tests?, \d+ assertions?\)"));
    static BAD: LazyLock<Regex> = LazyLock::new(|| re(r"Tests: (\d+), Assertions: \d+([^\n]*)"));
    static NONE: LazyLock<Regex> = LazyLock::new(|| re(r"No tests executed"));
    if let Some(m) = OK.captures_iter(o).last() {
        return Some(Count {
            ran: n(&m, 1),
            failed: 0,
        });
    }
    if let Some(m) = BAD.captures_iter(o).last() {
        let rest = m.get(2).map(|x| x.as_str()).unwrap_or("");
        let get = |w: &str| -> u64 {
            Regex::new(&format!(r"{w}: (\d+)"))
                .unwrap()
                .captures(rest)
                .map(|c| n(&c, 1))
                .unwrap_or(0)
        };
        let skipped = get("Skipped") + get("Incomplete");
        let total = n(&m, 1);
        return Some(Count {
            ran: total.saturating_sub(skipped),
            failed: get("Failures") + get("Errors"),
        });
    }
    NONE.is_match(o).then_some(Count { ran: 0, failed: 0 })
}

fn pytest(o: &str) -> Option<Count> {
    static SUM: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^=*\s*((?:\d+ \w+(?:, )?)+) in [\d.]+s"));
    static NONE: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)no tests ran in [\d.]+s"));
    if let Some(m) = SUM.captures_iter(o).last() {
        let parts = m.get(1).map(|x| x.as_str()).unwrap_or("");
        let get = |w: &str| -> u64 {
            Regex::new(&format!(r"(\d+) {w}\b"))
                .unwrap()
                .captures(parts)
                .map(|c| n(&c, 1))
                .unwrap_or(0)
        };
        let failed = get("failed") + get("errors?");
        let passed = get("passed") + get("xfailed") + get("xpassed");
        return Some(Count {
            ran: passed + failed,
            failed,
        });
    }
    NONE.is_match(o).then_some(Count { ran: 0, failed: 0 })
}

fn flutter(o: &str) -> Option<Count> {
    static R: LazyLock<Regex> = LazyLock::new(|| re(r"\d\d:\d\d \+(\d+)(?: ~\d+)?(?: -(\d+))?: "));
    static NONE: LazyLock<Regex> =
        LazyLock::new(|| re(r"No tests? (?:ran|were found)|Test directory .* not found"));
    if let Some(m) = R.captures_iter(o).last() {
        let failed = n(&m, 2);
        return Some(Count {
            ran: n(&m, 1) + failed,
            failed,
        });
    }
    NONE.is_match(o).then_some(Count { ran: 0, failed: 0 })
}

fn go(o: &str) -> Option<Count> {
    static PASS: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*--- PASS: "));
    static FAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*--- FAIL: "));
    static NOFILES: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^(?:ok|\?)\s+\S+\s+\[no test files\]"));
    static OKPKG: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^ok\s+\S+\s+[\d.]+s"));
    let pass = PASS.find_iter(o).count() as u64;
    let fail = FAIL.find_iter(o).count() as u64;
    if pass + fail > 0 {
        return Some(Count {
            ran: pass + fail,
            failed: fail,
        });
    }
    // Without -v only packages show; "no test files" everywhere is 0 ran.
    if NOFILES.is_match(o) && !OKPKG.is_match(o) {
        return Some(Count { ran: 0, failed: 0 });
    }
    None
}

fn dotnet(o: &str) -> Option<Count> {
    static NEW: LazyLock<Regex> =
        LazyLock::new(|| re(r"Failed:\s+(\d+), Passed:\s+(\d+), Skipped:\s+\d+, Total:\s+(\d+)"));
    static OLD: LazyLock<Regex> = LazyLock::new(|| re(r"Total tests: (\d+)"));
    static OLDF: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*Failed: (\d+)"));
    static OLDP: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*Passed: (\d+)"));
    let mut c = Count { ran: 0, failed: 0 };
    let mut any = false;
    for m in NEW.captures_iter(o) {
        any = true;
        c.failed += n(&m, 1);
        c.ran += n(&m, 1) + n(&m, 2);
    }
    if any {
        return Some(c);
    }
    if OLD.is_match(o) {
        let f = OLDF.captures(o).map(|m| n(&m, 1)).unwrap_or(0);
        let p = OLDP.captures(o).map(|m| n(&m, 1)).unwrap_or(0);
        return Some(Count {
            ran: f + p,
            failed: f,
        });
    }
    None
}

/// Node's own test runner (`node --test`, often behind `npm test`): the summary lines of its spec reporter
/// ("ℹ tests 5", "ℹ fail 0") or of its TAP reporter ("# tests 5", "# fail 0"). Both lines are needed, so other output
/// with a stray "tests 5" is not read as a count.
fn node(o: &str) -> Option<Count> {
    static TESTS: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*(?:ℹ|#) tests (\d+)\s*$"));
    static FAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*(?:ℹ|#) fail (\d+)\s*$"));
    let ran = TESTS.captures_iter(o).last()?;
    let failed = FAIL.captures_iter(o).last()?;
    Some(Count {
        ran: n(&ran, 1),
        failed: n(&failed, 1),
    })
}

type Parser = fn(&str) -> Option<Count>;

/// The parsers that fit the command first (by name), then all the others.
fn parsers_for(command: &str) -> Vec<(&'static str, Parser)> {
    let all: Vec<(&'static str, Parser, &[&str])> = vec![
        ("cargo", cargo, &["cargo"]),
        ("vitest", vitest, &["vitest"]),
        ("jest", jest, &["jest"]),
        (
            "phpunit",
            phpunit,
            &["phpunit", "artisan test", "pest", "composer test"],
        ),
        ("pytest", pytest, &["pytest", "py.test", "tox"]),
        ("flutter", flutter, &["flutter", "dart test"]),
        ("go", go, &["go test"]),
        ("dotnet", dotnet, &["dotnet"]),
        ("node", node, &["node --test", "node:test"]),
    ];
    let c = command.to_lowercase();
    let mut first: Vec<(&'static str, Parser)> = Vec::new();
    let mut rest: Vec<(&'static str, Parser)> = Vec::new();
    for (name, p, hints) in all {
        if hints.iter().any(|h| c.contains(h)) {
            first.push((name, p));
        } else {
            rest.push((name, p));
        }
    }
    first.extend(rest);
    first
}

/// The count a test run's output shows, and the runner it came from.
pub fn count(command: &str, output: &str) -> Option<(&'static str, Count)> {
    let o = plain(output);
    parsers_for(command)
        .into_iter()
        .find_map(|(name, p)| p(&o).map(|c| (name, c)))
}

/// Judges a `tests` check: 0 ran fails, a failed test fails, fewer than `min` fails. No count read: the exit code
/// stands and the output says so.
pub fn judge(command: &str, spec: &Value, output: &str, o: &mut Outcome) {
    let min = spec["min"].as_u64().unwrap_or(1).max(1);
    match count(command, output) {
        Some((runner, c)) => {
            o.count = Some((c.ran, c.failed));
            let verdict = if c.ran == 0 {
                o.ok = Some(false);
                "0 tests ran".to_string()
            } else if c.failed > 0 {
                o.ok = Some(false);
                format!("{} of {} tests failed", c.failed, c.ran)
            } else if c.ran < min {
                o.ok = Some(false);
                format!("{} tests ran, at least {min} wanted", c.ran)
            } else {
                format!("{} tests ran, 0 failed", c.ran)
            };
            o.output.push_str(&format!("\n({runner}: {verdict})"));
        }
        None => o.output.push_str("\n(count not read)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn c(ran: u64, failed: u64) -> Option<Count> {
        Some(Count { ran, failed })
    }

    /// Real output samples of each runner.
    #[test]
    fn counts_of_each_runner() {
        let cargo_out = "running 34 tests\ntest a ... ok\n\ntest result: ok. 34 passed; 0 failed; 0 ignored; 0 measured; 980 filtered out; finished in 0.25s\n\n   Doc-tests\n\ntest result: ok. 2 passed; 0 failed; 0 ignored\n";
        assert_eq!(count("cargo test", cargo_out).map(|x| x.1), c(36, 0));
        let cargo_bad = "test result: FAILED. 6 passed; 1 failed; 0 ignored; 0 measured; 991 filtered out; finished in 0.01s";
        assert_eq!(count("cargo test", cargo_bad).map(|x| x.1), c(7, 1));
        let cargo_zero = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1009 filtered out; finished in 0.00s";
        assert_eq!(count("cargo test x", cargo_zero).map(|x| x.1), c(0, 0));

        let jest_out = "Test Suites: 1 failed, 3 passed, 4 total\nTests:       1 failed, 2 skipped, 10 passed, 13 total\nSnapshots:   0 total\nTime:        2.1 s";
        assert_eq!(count("npx jest", jest_out).map(|x| x.1), c(11, 1));

        let vitest_out = " ✓ src/a.test.ts (3 tests) 4ms\n\n Test Files  2 passed (2)\n      Tests  12 passed (12)\n   Start at  14:02:11\n";
        assert_eq!(count("npx vitest run", vitest_out).map(|x| x.1), c(12, 0));
        let vitest_bad =
            " Test Files  1 failed | 1 passed (2)\n      Tests  1 failed | 11 passed (12)\n";
        assert_eq!(count("npm test", vitest_bad).map(|x| x.1), c(12, 1));

        let php_ok = "PHPUnit 10.5.2 by Sebastian Bergmann and contributors.\n\n....                                                                4 / 4 (100%)\n\nTime: 00:00.012, Memory: 8.00 MB\n\nOK (4 tests, 10 assertions)\n";
        assert_eq!(
            count("php vendor/bin/phpunit", php_ok).map(|x| x.1),
            c(4, 0)
        );
        let php_bad = "FAILURES!\nTests: 5, Assertions: 9, Errors: 1, Failures: 2, Skipped: 1.\n";
        assert_eq!(count("vendor/bin/phpunit", php_bad).map(|x| x.1), c(4, 3));
        let php_none = "PHPUnit 9.6.0\n\nNo tests executed!\n";
        assert_eq!(count("phpunit", php_none).map(|x| x.1), c(0, 0));

        let py = "============================= test session starts ==============================\ncollected 6 items\n\ntests/test_a.py ....F.\n\n========================= 1 failed, 5 passed, 2 skipped in 0.12s =========================\n";
        assert_eq!(count("pytest -q", py).map(|x| x.1), c(6, 1));
        assert_eq!(
            count("python -m pytest -q", "5 passed in 0.30s\n").map(|x| x.1),
            c(5, 0)
        );
        assert_eq!(
            count("pytest", "=== no tests ran in 0.01s ===").map(|x| x.1),
            c(0, 0)
        );

        let fl = "00:01 +3: loading test/a_test.dart\n00:02 +12: All tests passed!\n";
        assert_eq!(count("flutter test", fl).map(|x| x.1), c(12, 0));
        let fl_bad = "00:03 +10 -2: Some tests failed.\n";
        assert_eq!(count("flutter test", fl_bad).map(|x| x.1), c(12, 2));

        let go_v = "=== RUN   TestA\n--- PASS: TestA (0.00s)\n=== RUN   TestB\n--- FAIL: TestB (0.00s)\nFAIL\nFAIL\texample.com/x\t0.01s\n";
        assert_eq!(count("go test -v ./...", go_v).map(|x| x.1), c(2, 1));
        assert_eq!(
            count("go test ./...", "?   \texample.com/x\t[no test files]\n").map(|x| x.1),
            c(0, 0)
        );
        assert_eq!(
            count("go test ./...", "ok  \texample.com/x\t0.012s\n"),
            None
        );

        let dn = "Passed!  - Failed:     0, Passed:    12, Skipped:     0, Total:    12, Duration: 1 s - App.Tests.dll (net8.0)";
        assert_eq!(count("dotnet test", dn).map(|x| x.1), c(12, 0));
        let dn_old = "Total tests: 7\n     Passed: 6\n     Failed: 1\n";
        assert_eq!(count("dotnet test", dn_old).map(|x| x.1), c(7, 1));

        // Node's own runner, spec and TAP reporters (live proof on the laptop: `node --test` was "count not read").
        let nd =
            "✔ trims dashes (0.13ms)\nℹ tests 5\nℹ suites 0\nℹ pass 5\nℹ fail 0\nℹ cancelled 0\n";
        assert_eq!(
            count("node --test test/slug.test.js", nd).map(|x| x.1),
            c(5, 0)
        );
        assert_eq!(
            count("npm test", nd),
            Some(("node", Count { ran: 5, failed: 0 }))
        );
        let nd_tap = "TAP version 13\nnot ok 1 - b\n1..2\n# tests 2\n# pass 1\n# fail 1\n";
        assert_eq!(count("node --test", nd_tap).map(|x| x.1), c(2, 1));
        assert_eq!(
            count("node --test", "ℹ tests 0\nℹ pass 0\nℹ fail 0\n").map(|x| x.1),
            c(0, 0)
        );
        assert_eq!(count("node --test", "ℹ tests 5\n"), None);

        // Colours don't hide a count.
        let coloured = "\x1b[32mOK (3 tests, 3 assertions)\x1b[0m";
        assert_eq!(count("phpunit", coloured).map(|x| x.1), c(3, 0));
    }

    /// V-3: 0 tests ran fails the tests check; PHP counts are read; fewer than the minimum fails.
    #[test]
    fn v3_zero_ran_fails_and_minimums_hold() {
        let judge_it = |cmd: &str, spec: Value, out: &str, exit_ok: bool| {
            let mut o = Outcome {
                ok: Some(exit_ok),
                output: out.to_string(),
                count: None,
            };
            judge(cmd, &spec, out, &mut o);
            o
        };
        let o = judge_it(
            "cargo test nothing",
            json!({"min": 1}),
            "test result: ok. 0 passed; 0 failed; 0 ignored",
            true,
        );
        assert_eq!(o.ok, Some(false));
        assert!(o.output.contains("0 tests ran"));
        let o = judge_it(
            "php vendor/bin/phpunit tests/SettingsTest.php",
            json!({"min": 3}),
            "OK (4 tests, 10 assertions)",
            true,
        );
        assert_eq!((o.ok, o.count), (Some(true), Some((4, 0))));
        let o = judge_it(
            "php vendor/bin/phpunit",
            json!({"min": 5}),
            "OK (4 tests, 10 assertions)",
            true,
        );
        assert_eq!(o.ok, Some(false));
        let o = judge_it(
            "node --test test/slug.test.js",
            json!({"min": 3}),
            "ℹ tests 2\nℹ pass 2\nℹ fail 0\n",
            true,
        );
        assert_eq!((o.ok, o.count), (Some(false), Some((2, 0))));
        assert!(o.output.contains("2 tests ran, at least 3 wanted"));
        let o = judge_it("make check", json!({}), "all good", true);
        assert_eq!(o.ok, Some(true));
        assert!(o.output.contains("count not read"));
        let o = judge_it("make check", json!({}), "broken", false);
        assert_eq!(o.ok, Some(false));
    }

    /// The tests check kind uses it end to end.
    #[test]
    fn the_tests_check_kind_counts() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = crate::plan::v2::checks::Env::new(dir.path());
        let spec =
            json!({"command": "echo 'test result: ok. 0 passed; 0 failed; 0 ignored'", "min": 1});
        let o = crate::plan::v2::checks::run_spec("tests", &spec, &mut env);
        assert_eq!(o.ok, Some(false), "{}", o.output);
        let spec = json!({"command": "echo 'OK (4 tests, 10 assertions)'", "min": 3});
        let o = crate::plan::v2::checks::run_spec("tests", &spec, &mut env);
        assert_eq!((o.ok, o.count), (Some(true), Some((4, 0))), "{}", o.output);
    }
}
