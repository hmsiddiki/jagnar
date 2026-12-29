//! Red proof (docs/RUNNER-V2.md section 5, stage b; V-14): for a step that changes code, the tests it added or
//! changed must **fail on the code from before the step** and pass now. A test that passes either way proves nothing,
//! and the step is not done.
//!
//! How: the project is copied to a temp folder (dependency folders such as node_modules are linked, not copied;
//! build folders such as target get a copy-on-write clone where the disk offers one, else start empty, so the old
//! code's build never lands in the project's own build folder: bank F31), every code file the step changed is put back as it was at the step's return point while the step's test
//! files keep their new content, and the project's test command runs there and in the project. Rust files that keep
//! their tests inside (`#[cfg(test)]`) get the old code with the new tests. Steps that change no code skip this.

use super::baseline::per_test;
use super::checks::{Env, hide, tail};
use super::db::{self, Res};
use crate::store::Db;
use regex::Regex;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One changed file, as `snapshots::changes` gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub path: String,
    /// "added", "changed" or "deleted".
    pub kind: String,
    pub diff: String,
}

impl From<&crate::snapshots::Change> for Changed {
    fn from(c: &crate::snapshots::Change) -> Self {
        Changed {
            path: c.path.clone(),
            kind: c.kind.to_string(),
            diff: c.diff.clone(),
        }
    }
}

/// One of the step's tests, before and now (None: not seen in that run).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestProof {
    pub name: String,
    pub before: Option<bool>,
    pub now: Option<bool>,
}

/// The red proof's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedProof {
    /// `skipped` (no code changed), `proved`, `refused` (a test passes both ways, or does not pass now), `no_tests`
    /// (code changed, no test added or changed), `no_command` (the project has no test command) or `not_run` (the copy from before could not be made or run).
    pub status: &'static str,
    pub reason: String,
    pub tests: Vec<TestProof>,
    /// The tail of the run on the code from before the step.
    pub before_tail: String,
}

impl RedProof {
    fn new(status: &'static str, reason: impl Into<String>) -> RedProof {
        RedProof {
            status,
            reason: reason.into(),
            tests: Vec::new(),
            before_tail: String::new(),
        }
    }
    /// Whether the step may be done as far as the red proof goes. `no_tests` passes unless the step must bring
    /// tests (a bug fix, a step whose checks name tests): the caller says.
    pub fn passes(&self, tests_required: bool) -> bool {
        match self.status {
            "skipped" | "proved" => true,
            "no_tests" | "no_command" => !tests_required,
            _ => false,
        }
    }
}

const CODE_EXT: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "vue", "svelte", "php", "py", "go", "dart", "cs",
    "java", "kt", "kts", "swift", "rb", "c", "h", "cc", "cpp", "hpp", "m", "mm", "scala", "ex",
    "exs", "lua",
];

/// Folders linked into the copy rather than copied: dependencies, which the test command reads but does not build.
const LINKED: &[&str] = &["node_modules", "vendor", ".venv", "venv", "Pods"];
/// Build folders the test command writes (Rust's target, Dart's and Gradle's build caches). Never linked: the
/// old code built there would be taken by the project's next build as up to date (bank F31). The copy gets its
/// own: a copy-on-write clone where the disk offers one (fast), else none and the build starts from scratch.
const BUILT: &[&str] = &["target", ".dart_tool", ".gradle"];
/// Folders left out of the copy.
const LEFT_OUT: &[&str] = &[".git", "dist", "build", ".jagnar"];

fn ext(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

/// A code file (a source file of some language).
pub fn is_code(path: &str) -> bool {
    CODE_EXT.contains(&ext(path).to_ascii_lowercase().as_str())
}

/// A test file, by the usual names and folders.
pub fn is_test_file(path: &str) -> bool {
    let p = path.replace('\\', "/");
    let lower = p.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let in_dir = |d: &str| lower.starts_with(&format!("{d}/")) || lower.contains(&format!("/{d}/"));
    is_code(&p)
        && (in_dir("tests")
            || in_dir("test")
            || in_dir("__tests__")
            || in_dir("spec")
            || name == "tests.rs"
            || name.contains("_test.")
            || name.contains(".test.")
            || name.contains(".spec.")
            || name.contains("_spec.")
            || (name.starts_with("test_") && name.ends_with(".py"))
            || p.rsplit('/').next().is_some_and(|n| {
                let stem = n.rsplit_once('.').map(|(s, _)| s).unwrap_or(n);
                stem.ends_with("Test") || stem.ends_with("Tests")
            }))
}

/// Rust code with its tests inside: the part from `#[cfg(test)]` on.
fn rust_test_part(text: &str) -> Option<usize> {
    text.find("#[cfg(test)]")
}

/// Lines a diff adds (without the `+`).
fn added_lines(diff: &str) -> String {
    diff.lines()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
        .map(|l| &l[1..])
        .collect::<Vec<_>>()
        .join("\n")
}

/// The last part of a test's name (`a::tests::one` → `one`, `math > divides` → `divides`), without parameters.
fn short_name(name: &str) -> String {
    let n = name.split(['[', '(']).next().unwrap_or(name).trim();
    let n = n.rsplit(" > ").next().unwrap_or(n);
    let n = n.rsplit("::").next().unwrap_or(n);
    let n = if n.contains(' ') {
        n
    } else {
        n.rsplit('.').next().unwrap_or(n)
    };
    n.trim().to_string()
}

/// The step's tests among a run's names: those whose name the step's test changes add.
pub fn step_tests(names: &BTreeMap<String, bool>, test_added: &str) -> Vec<String> {
    names
        .keys()
        .filter(|name| {
            let s = short_name(name);
            if s.len() < 2 {
                return false;
            }
            let word = Regex::new(&format!(r"(^|[^\w]){}($|[^\w])", regex::escape(&s))).unwrap();
            word.is_match(test_added)
        })
        .cloned()
        .collect()
}

/// The run's own temp folder for the copy from before the step; removed when dropped.
struct TempCopy(PathBuf);

impl TempCopy {
    fn new() -> TempCopy {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        TempCopy(
            std::env::temp_dir().join(format!("jagnar-redproof-{}-{nanos}", std::process::id())),
        )
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        // Links (node_modules) are removed as links; what they point to stays.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file's content at the step's return point: Ok(None) when it was not there.
pub type Before<'a> = &'a dyn Fn(&str) -> Result<Option<Vec<u8>>, String>;

/// Copies the project into `to`: bulky folders are linked, `.git` and build output left out.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        let n = name.to_string_lossy();
        let (src, dst) = (e.path(), to.join(&name));
        let ft = e.file_type()?;
        if ft.is_dir() {
            if LEFT_OUT.contains(&n.as_ref()) {
                continue;
            }
            if LINKED.contains(&n.as_ref()) {
                link_dir(&src, &dst);
                continue;
            }
            if BUILT.contains(&n.as_ref()) {
                clone_dir(&src, &dst);
                continue;
            }
            copy_tree(&src, &dst)?;
        } else if ft.is_file() {
            std::fs::copy(&src, &dst)?;
        } else if ft.is_symlink()
            && let Ok(t) = std::fs::read_link(&src)
        {
            link_any(&t, &dst);
        }
    }
    Ok(())
}

/// A copy-on-write clone of a build folder (APFS on the Mac; btrfs or XFS on Linux). Where the disk cannot clone,
/// nothing is left behind and the copy builds from scratch: a full copy of a build folder could be gigabytes.
fn clone_dir(src: &Path, dst: &Path) {
    let args: &[&str] = if cfg!(target_os = "macos") {
        &["-c", "-R"]
    } else if cfg!(target_os = "linux") {
        &["-R", "--reflink=always"]
    } else {
        return;
    };
    let ok = std::process::Command::new("cp")
        .args(args)
        .arg(src)
        .arg(dst)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        let _ = std::fs::remove_dir_all(dst);
    }
}

#[cfg(unix)]
fn link_dir(src: &Path, dst: &Path) {
    let _ = std::os::unix::fs::symlink(src, dst);
}
#[cfg(unix)]
fn link_any(target: &Path, dst: &Path) {
    let _ = std::os::unix::fs::symlink(target, dst);
}
#[cfg(windows)]
fn link_dir(src: &Path, dst: &Path) {
    // A directory link needs no admin rights as a junction; without one the copy runs without the folder.
    let _ = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dst)
        .arg(src)
        .output();
}
#[cfg(windows)]
fn link_any(target: &Path, dst: &Path) {
    let _ = std::os::windows::fs::symlink_file(target, dst);
}

/// Puts the code the step changed back as it was before the step, in the copy. `before(path)` gives the file's
/// content at the return point (Ok(None): it was not there).
fn put_back(copy: &Path, changes: &[Changed], before: Before) -> Result<(), String> {
    for c in changes {
        if !is_code(&c.path) || is_test_file(&c.path) {
            continue;
        }
        let dst = copy.join(&c.path);
        let old = before(&c.path)?;
        let now_text = std::fs::read_to_string(&dst).ok();
        let bytes = match (old, ext(&c.path)) {
            (None, _) => {
                let _ = std::fs::remove_file(&dst);
                continue;
            }
            // Rust with its tests inside: the old code with the new tests.
            (Some(old), "rs") => match now_text
                .as_deref()
                .and_then(|t| rust_test_part(t).map(|i| &t[i..]))
            {
                Some(tests) => {
                    let old = String::from_utf8_lossy(&old).to_string();
                    let code = &old[..rust_test_part(&old).unwrap_or(old.len())];
                    format!("{code}{tests}").into_bytes()
                }
                None => old,
            },
            (Some(old), _) => old,
        };
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&dst, bytes).map_err(|e| format!("{}: {e}", c.path))?;
    }
    Ok(())
}

/// One run of the test command: whether it passed, its output, and whether it finished at all (it could not start,
/// or it timed out: no verdict either way).
fn run(dir: &Path, command: &str, env: &Env, extra: &[(String, String)]) -> (bool, String, bool) {
    let vars: Vec<(String, String)> = env.vars.iter().chain(extra).cloned().collect();
    match crate::checks::run_with_env(dir, command, env.timeout, &vars) {
        Ok(r) => (
            r.ok && !r.timed_out,
            hide(&r.output, &env.vars),
            !r.timed_out,
        ),
        Err(e) => (false, format!("could not run `{command}`: {e}"), false),
    }
}

/// The red proof of one step. `changes`: what the step changed (from its return point); `before`: a file's content
/// at the return point; `command`: the project's test command.
pub fn prove(env: &Env, changes: &[Changed], before: Before, command: &str) -> RedProof {
    let code: Vec<&Changed> = changes
        .iter()
        .filter(|c| is_code(&c.path) && !is_test_file(&c.path))
        .collect();
    let tests: Vec<&Changed> = changes.iter().filter(|c| is_test_file(&c.path)).collect();
    // Test changes: test files, and the test part of Rust files with their tests inside.
    let mut test_added = String::new();
    for c in changes.iter().filter(|c| is_code(&c.path)) {
        let added = added_lines(&c.diff);
        if is_test_file(&c.path) {
            test_added.push_str(&added);
            test_added.push('\n');
        } else if ext(&c.path) == "rs" {
            let after = std::fs::read_to_string(env.root.join(&c.path)).unwrap_or_default();
            if let Some(i) = rust_test_part(&after) {
                let test_part = &after[i..];
                for l in added.lines() {
                    if !l.trim().is_empty() && test_part.contains(l) {
                        test_added.push_str(l);
                        test_added.push('\n');
                    }
                }
            }
        }
    }
    if code.is_empty() {
        return RedProof::new("skipped", "no code changed");
    }
    if tests.is_empty() && test_added.trim().is_empty() {
        return RedProof::new("no_tests", "code changed, no test added or changed");
    }
    if command.trim().is_empty() {
        return RedProof::new(
            "no_command",
            "the project has no test command; the step is judged by its own checks",
        );
    }

    let tmp = TempCopy::new();
    let copy: PathBuf = tmp.0.join("project");
    if let Err(e) = copy_tree(&env.root, &copy) {
        return RedProof::new("not_run", format!("could not copy the project: {e}"));
    }
    if let Err(e) = put_back(&copy, changes, before) {
        return RedProof::new(
            "not_run",
            format!("could not put the code from before the step back: {e}"),
        );
    }
    // A Cargo build folder set for all projects (CARGO_TARGET_DIR) would be shared again: the copy gets its own.
    let shared_target = env.vars.iter().any(|(k, _)| k == "CARGO_TARGET_DIR")
        || std::env::var_os("CARGO_TARGET_DIR").is_some();
    let extra = if shared_target {
        vec![(
            "CARGO_TARGET_DIR".to_string(),
            tmp.0.join("cargo-target").to_string_lossy().to_string(),
        )]
    } else {
        Vec::new()
    };
    let (before_ok, before_out, finished) = run(&copy, command, env, &extra);
    // A run that could not start or timed out says nothing about the old code: never counted as red.
    if !finished {
        let mut p = RedProof::new(
            "not_run",
            "the tests on the code from before the step did not finish (could not start or timed out)",
        );
        p.before_tail = tail(&before_out, 2000);
        return p;
    }
    let (now_ok, now_out, _) = run(&env.root, command, env, &[]);
    let (b, n) = (per_test(&before_out), per_test(&now_out));
    let mut proof = RedProof::new("proved", "");
    proof.before_tail = tail(&before_out, 2000);

    let mine = step_tests(&n, &test_added);
    if mine.is_empty() {
        // No names to go by: the whole command must fail before and pass now.
        proof.status = match (before_ok, now_ok) {
            (false, true) => "proved",
            _ => "refused",
        };
        proof.reason = match (before_ok, now_ok) {
            (false, true) => {
                "the tests fail on the code from before the step and pass now (by exit code)".into()
            }
            (true, _) => {
                "the tests pass on the code from before the step too: they prove nothing".into()
            }
            (false, false) => "the tests do not pass now".into(),
        };
        return proof;
    }
    let mut both = Vec::new();
    let mut not_now = Vec::new();
    for name in mine {
        let t = TestProof {
            before: b.get(&name).copied(),
            now: n.get(&name).copied(),
            name,
        };
        // Red before: failed, or did not run because the old code did not build.
        let red = t.before == Some(false) || (t.before.is_none() && !before_ok);
        if !red {
            both.push(t.name.clone());
        } else if t.now != Some(true) {
            not_now.push(t.name.clone());
        }
        proof.tests.push(t);
    }
    if !both.is_empty() {
        proof.status = "refused";
        proof.reason = format!(
            "passes on the code from before the step too, so it proves nothing: {}",
            both.join(", ")
        );
    } else if !not_now.is_empty() {
        proof.status = "refused";
        proof.reason = format!("does not pass now: {}", not_now.join(", "));
    } else {
        proof.reason = format!(
            "{} test(s) fail before the step and pass now",
            proof.tests.len()
        );
    }
    proof
}

/// The red proof against a snapshot (the step's return point), with one timeline line.
#[allow(clippy::too_many_arguments)]
pub fn prove_step(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    step_id: i64,
    env: &Env,
    before_snapshot: &str,
    changes: &[Changed],
    command: &str,
) -> Res<RedProof> {
    let before = |p: &str| crate::snapshots::file_at(before_snapshot, p);
    let proof = prove(env, changes, &before, command);
    let event = match proof.status {
        "proved" => "red_proof_passed",
        "skipped" | "no_tests" | "no_command" => "red_proof_skipped",
        "refused" => "red_proof_failed",
        _ => "red_proof_not_run",
    };
    let data = json!({
        "status": proof.status,
        "tests": proof.tests.iter().map(|t| json!({"name": t.name, "before": t.before, "now": t.now})).collect::<Vec<_>>(),
        "before_tail": tail(&proof.before_tail, 600),
    });
    db::timeline_add(
        db,
        plan_id,
        Some(run_id),
        Some(step_id),
        "runner",
        event,
        &proof.reason,
        &data,
    )?;
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::v2::db::{NewStep, plan_open, step_add, timeline};
    use std::fs;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn changed(path: &str, kind: &str, before: &str, after: &str) -> Changed {
        Changed {
            path: path.into(),
            kind: kind.into(),
            diff: crate::snapshots::unified(path, before, after),
        }
    }

    /// A fake test runner in shell: `src/lib.py` holds the code (shell variables), `tests/*.test.py` the tests;
    /// each test prints "test NAME ... ok|FAILED" in cargo's form.
    const RUNNER: &str = "f=0; for t in tests/*.test.py; do . ./$t; done; exit $f";

    #[test]
    fn names_and_kinds() {
        assert!(
            is_test_file("tests/a.rs")
                && is_test_file("src/a.test.ts")
                && is_test_file("pkg/x_test.go")
        );
        assert!(is_test_file("tests/test_cart.py") && is_test_file("Shop.Tests/CartTests.cs"));
        assert!(is_test_file("src/snapshots/tests.rs") && is_test_file("tests/CartTest.php"));
        assert!(
            !is_test_file("src/cart.rs")
                && !is_test_file("README.md")
                && !is_test_file("tests/data.json")
        );
        assert!(is_code("src/a.php") && !is_code("docs/a.md") && !is_code("config.toml"));
        assert_eq!(short_name("a::tests::one"), "one");
        assert_eq!(short_name("src/c.test.ts > math > divides"), "divides");
        assert_eq!(short_name("tests/test_a.py::test_x[1]"), "test_x");
        assert_eq!(short_name("Shop.Tests.CartTests.Total"), "Total");
        assert_eq!(short_name("adds numbers"), "adds numbers");
    }

    #[test]
    fn non_code_steps_skip_and_code_without_tests_is_noted() {
        let dir = tempfile::tempdir().unwrap();
        let env = Env::new(dir.path());
        let none = |_: &str| Ok(None);
        let p = prove(
            &env,
            &[changed("README.md", "changed", "a\n", "b\n")],
            &none,
            "true",
        );
        assert_eq!(p.status, "skipped");
        assert!(p.passes(true));
        let p = prove(
            &env,
            &[changed("src/a.py", "changed", "x = 1\n", "x = 2\n")],
            &none,
            "true",
        );
        assert_eq!(p.status, "no_tests");
        assert!(p.passes(false) && !p.passes(true));
    }

    /// Live on Windows 2026-12-10 (qpfixbase, qp-auth step 1): the step's own checks passed, but the project has no
    /// test command, so the red proof could not run and the step was failed again and again — nothing the step's
    /// agent could do about it, ten tries and a doctor. Without a test command the step is judged by its own checks.
    #[test]
    fn no_test_command_leaves_the_step_to_its_own_checks() {
        let (dir, changes) = project("x=1\n", "x=2\n", "t=1\n");
        let env = Env::new(dir.path());
        let none = |_: &str| Ok(None);
        let p = prove(&env, &changes, &none, "");
        assert_eq!(p.status, "no_command");
        assert!(p.passes(false), "a step whose checks name no tests passes");
        assert!(
            !p.passes(true),
            "a step whose checks name tests still needs them run"
        );
    }

    fn project(code_before: &str, code_now: &str, test: &str) -> (tempfile::TempDir, Vec<Changed>) {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.py", code_now);
        write(dir.path(), "tests/total.test.py", test);
        fs::create_dir_all(dir.path().join("node_modules/dep")).unwrap();
        let changes = vec![
            changed("src/lib.py", "changed", code_before, code_now),
            changed("tests/total.test.py", "added", "", test),
        ];
        (dir, changes)
    }

    fn old_code(p: &str) -> Result<Option<Vec<u8>>, String> {
        Ok((p == "src/lib.py").then(|| b"TOTAL=3\n".to_vec()))
    }

    #[test]
    fn v14_a_test_that_fails_before_and_passes_now_is_proof() {
        let test = ". ./src/lib.py; if [ \"$TOTAL\" = 4 ]; then echo 'test cart::total_adds_tax ... ok'; else echo 'test cart::total_adds_tax ... FAILED'; f=1; fi\n";
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", test);
        let p = prove(&Env::new(dir.path()), &changes, &old_code, RUNNER);
        assert_eq!(p.status, "proved", "{p:?}");
        assert_eq!(
            p.tests,
            vec![TestProof {
                name: "cart::total_adds_tax".into(),
                before: Some(false),
                now: Some(true)
            }]
        );
        // The project itself is untouched, and its linked folder is still there.
        assert_eq!(
            fs::read_to_string(dir.path().join("src/lib.py")).unwrap(),
            "TOTAL=4\n"
        );
        assert!(dir.path().join("node_modules/dep").is_dir());
    }

    /// Bank F31 (Mac and Zorin, b3 rust-wordfreq, 2026-12-11): the copy from before the step had the project's
    /// `target/` linked in, so building the old code there wrote the old build into the project's own build folder,
    /// and the step's next `cargo test` failed on it ("cannot find function `count`") until `cargo clean`.
    /// The fake build logs each build into the build folder (cargo's `CARGO_TARGET_DIR`, else `target`).
    #[test]
    fn f31_the_build_from_before_the_step_never_writes_into_the_projects_build_folders() {
        let build = "for d in \"${CARGO_TARGET_DIR:-target}\" .dart_tool .gradle; do mkdir -p \"$d\"; echo \"$TOTAL\" >> \"$d/built.log\"; done; ";
        let test = format!(
            ". ./src/lib.py; {build}if [ \"$TOTAL\" = 4 ]; then echo 'test cart::total_four ... ok'; else echo 'test cart::total_four ... FAILED'; f=1; fi\n"
        );
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", &test);
        for d in ["target", ".dart_tool", ".gradle"] {
            write(dir.path(), &format!("{d}/built.log"), "4\n");
        }
        let p = prove(&Env::new(dir.path()), &changes, &old_code, RUNNER);
        assert_eq!(p.status, "proved", "{p:?}");
        for d in ["target", ".dart_tool", ".gradle"] {
            assert_eq!(
                fs::read_to_string(dir.path().join(d).join("built.log")).unwrap(),
                "4\n4\n",
                "{d}: only the project's own builds land in its build folder"
            );
        }
        // Dependencies stay linked, not copied.
        assert!(dir.path().join("node_modules/dep").is_dir());

        // A build folder set for all projects (CARGO_TARGET_DIR) is not shared with the copy either.
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", &test);
        let shared = tempfile::tempdir().unwrap();
        let mut env = Env::new(dir.path());
        env.vars.push((
            "CARGO_TARGET_DIR".into(),
            shared.path().to_string_lossy().to_string(),
        ));
        let p = prove(&env, &changes, &old_code, RUNNER);
        assert_eq!(p.status, "proved", "{p:?}");
        assert_eq!(
            fs::read_to_string(shared.path().join("built.log")).unwrap(),
            "4\n"
        );
    }

    /// The old code's run that could not start or did not finish is no red: not run, never proved (the full test
    /// run 2026-12-30 saw "proved" for a test that passes both ways when the old run could not start under load).
    #[test]
    fn an_old_run_that_did_not_finish_is_not_run_not_proved() {
        let test = "echo 'test cart::always_true ... ok'\n";
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", test);
        let mut env = Env::new(dir.path());
        env.timeout = std::time::Duration::from_millis(300);
        let p = prove(&env, &changes, &old_code, &format!("sleep 3; {RUNNER}"));
        assert_eq!(p.status, "not_run", "{p:?}");
        assert!(p.reason.contains("did not finish"), "{}", p.reason);
    }

    #[test]
    fn v14_a_test_that_passes_both_ways_is_refused() {
        let test = "echo 'test cart::always_true ... ok'\n";
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", test);
        let p = prove(&Env::new(dir.path()), &changes, &old_code, RUNNER);
        assert_eq!(p.status, "refused");
        assert!(
            p.reason.contains("proves nothing") && p.reason.contains("cart::always_true"),
            "{}",
            p.reason
        );
        assert!(!p.passes(false));
    }

    #[test]
    fn without_names_the_exit_codes_decide() {
        // A runner that prints no names: exit code only.
        let test = ". ./src/lib.py; [ \"$TOTAL\" = 4 ] || f=1\n";
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", test);
        assert_eq!(
            prove(&Env::new(dir.path()), &changes, &old_code, RUNNER).status,
            "proved"
        );
        let (dir, changes) = project("TOTAL=3\n", "TOTAL=4\n", "true\n");
        assert_eq!(
            prove(&Env::new(dir.path()), &changes, &old_code, RUNNER).status,
            "refused"
        );
    }

    #[test]
    fn rust_files_keep_their_new_tests_on_the_old_code() {
        let dir = tempfile::tempdir().unwrap();
        let old = "pub fn total() -> i32 { 3 }\n";
        let now = "pub fn total() -> i32 { 4 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn total_is_four() {}\n}\n";
        write(dir.path(), "src/cart.rs", now);
        // The fake runner reads the code part of cart.rs and reports the test only when the test is in the file.
        let cmd = "grep -q total_is_four src/cart.rs || exit 2; if grep -q '{ 4 }' src/cart.rs; then echo 'test cart::tests::total_is_four ... ok'; else echo 'test cart::tests::total_is_four ... FAILED'; exit 1; fi";
        let changes = vec![changed("src/cart.rs", "changed", old, now)];
        let o = old.to_string();
        let before = move |_: &str| Ok(Some(o.clone().into_bytes()));
        let p = prove(&Env::new(dir.path()), &changes, &before, cmd);
        assert_eq!(p.status, "proved", "{p:?}");
        assert_eq!(p.tests[0].before, Some(false));
    }

    #[test]
    fn a_code_file_not_kept_means_not_run_and_the_timeline_says_so() {
        let db = Db::open_in_memory().unwrap();
        let pl = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            pl.id,
            &NewStep {
                number: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/a.py", "x = 2\n");
        write(dir.path(), "tests/test_a.py", "def test_x(): pass\n");
        let changes = vec![
            changed("src/a.py", "changed", "x = 1\n", "x = 2\n"),
            changed("tests/test_a.py", "added", "", "def test_x(): pass\n"),
        ];
        let p = prove_step(
            &db,
            pl.id,
            "r1",
            s.id,
            &Env::new(dir.path()),
            "no-such-snapshot",
            &changes,
            "true",
        )
        .unwrap();
        assert_eq!(p.status, "not_run");
        let ev = timeline(&db, pl.id, 0).unwrap();
        assert_eq!(ev[0].event, "red_proof_not_run");
    }

    #[test]
    fn against_a_real_snapshot() {
        let db = Db::open_in_memory().unwrap();
        let pl = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            pl.id,
            &NewStep {
                number: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.py", "TOTAL=3\n");
        let taken = crate::snapshots::take(dir.path(), &[]).unwrap();
        // The step: new code and a new test.
        write(dir.path(), "src/lib.py", "TOTAL=4\n");
        let test = ". ./src/lib.py; if [ \"$TOTAL\" = 4 ]; then echo 'test cart::total_four ... ok'; else echo 'test cart::total_four ... FAILED'; f=1; fi\n";
        write(dir.path(), "tests/total.test.py", test);
        let ch = crate::snapshots::changes(dir.path(), &taken.id, &[], false, &|_| false).unwrap();
        let changes: Vec<Changed> = ch.changes.iter().map(Changed::from).collect();
        assert_eq!(changes.len(), 2, "{changes:?}");
        let p = prove_step(
            &db,
            pl.id,
            "r1",
            s.id,
            &Env::new(dir.path()),
            &taken.id,
            &changes,
            RUNNER,
        )
        .unwrap();
        assert_eq!(p.status, "proved", "{p:?}");
        assert_eq!(
            timeline(&db, pl.id, 0).unwrap()[0].event,
            "red_proof_passed"
        );
    }
}
