//! Static checks and the secret scan (docs/RUNNER-V2.md section 5, stage c; V-17).
//!
//! The project's own type check and lint (clippy, tsc, eslint, phpstan, mypy, ruff, go vet, dart/flutter analyze)
//! run when the project has them. They are part of the clean start (baseline.rs), and after a step only a **new**
//! error fails the attempt: an error that was there at the clean start does not. Issues are keyed by file and message,
//! not line, so code moving down a file does not make an old error look new.
//!
//! The secret scan always runs on the step's diff: private keys, cloud and service tokens, passwords and keys written
//! as values, and the project's own secret values. A secret fails the step at once, with the file and line named;
//! the value itself is never shown.

use super::baseline::{self, Compare};
use super::checks::Env;
use super::db::{self, Res};
use super::redproof::Changed;
use super::testcount::plain;
use crate::store::Db;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

fn re(s: &str) -> Regex {
    Regex::new(s).unwrap()
}

fn has(root: &Path, name: &str) -> bool {
    root.join(name).exists()
}

fn read(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap_or_default()
}

/// The project's static check commands, from what its files show. None guessed: a tool is used only when the
/// project has it (its config, its script or its installed binary).
pub fn commands(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if has(root, "Cargo.toml") {
        out.push("cargo clippy --all-targets --message-format=short".to_string());
    }
    if has(root, "package.json") {
        let scripts: Value = serde_json::from_str::<Value>(&read(root, "package.json"))
            .ok()
            .and_then(|v| v.get("scripts").cloned())
            .unwrap_or_default();
        let script = |n: &str| {
            scripts
                .get(n)
                .and_then(|s| s.as_str())
                .is_some_and(|s| !s.trim().is_empty())
        };
        if let Some(n) = ["typecheck", "type-check", "check-types", "tsc"]
            .into_iter()
            .find(|n| script(n))
        {
            out.push(format!("npm run -s {n}"));
        } else if has(root, "tsconfig.json") && has(root, "node_modules/.bin/tsc") {
            out.push("node_modules/.bin/tsc --noEmit -p .".into());
        }
        let eslint_config = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("eslint.config.") || n.starts_with(".eslintrc")
            });
        if script("lint") {
            out.push("npm run -s lint".into());
        } else if eslint_config && has(root, "node_modules/.bin/eslint") {
            out.push("node_modules/.bin/eslint .".into());
        }
    }
    if has(root, "vendor/bin/phpstan")
        && (has(root, "phpstan.neon") || has(root, "phpstan.neon.dist"))
    {
        out.push("vendor/bin/phpstan analyse --error-format=raw --no-progress".into());
    }
    if has(root, "go.mod") {
        out.push("go vet ./...".into());
    }
    if has(root, "pubspec.yaml") {
        let flutter = read(root, "pubspec.yaml").contains("sdk: flutter");
        out.push(
            if flutter {
                "flutter analyze"
            } else {
                "dart analyze"
            }
            .into(),
        );
    }
    let pyproject = read(root, "pyproject.toml");
    if has(root, "mypy.ini")
        || pyproject.contains("[tool.mypy]")
        || read(root, "setup.cfg").contains("[mypy")
    {
        out.push("mypy .".into());
    }
    if has(root, "ruff.toml") || has(root, ".ruff.toml") || pyproject.contains("[tool.ruff") {
        out.push("ruff check --output-format=concise .".into());
    }
    out
}

/// Errors in a static check's output, keyed by file (relative to `root`) and message, without line numbers.
/// Warnings are not counted: only errors fail a step.
pub fn issues(output: &str, root: &Path) -> BTreeMap<String, bool> {
    // rustc/clippy, long form: "error[E0308]: mismatched types" then "  --> src/a.rs:3:5".
    static RUST: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^(error(?:\[[\w:]+\])?: .+)\n\s*--> ([^:\n]+):\d+"));
    // rustc/clippy short form, mypy, gcc and the like: "src/a.rs:3:5: error[E0308]: msg", "a.py:3: error: msg".
    static GEN: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^([^\s:]+\.\w+):\d+(?::\d+)?:\s*(error(?:\[[\w:]+\])?:?\s*.+)$"));
    // tsc: "src/a.ts(3,5): error TS2322: ..." and "src/a.ts:3:5 - error TS2322: ...".
    static TSC: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^([^\s(:]+)(?:\(\d+,\d+\)|:\d+:\d+ -) ?:? ?(error TS\d+: .+)$"));
    // eslint (stylish): a file line, then "  3:5  error  message  rule".
    static ESLINT_FILE: LazyLock<Regex> =
        LazyLock::new(|| re(r"^(/|[A-Za-z]:\\|\.{0,2}/?)\S+\.\w+$"));
    static ESLINT: LazyLock<Regex> =
        LazyLock::new(|| re(r"^\s+\d+:\d+\s+error\s+(.+?)(?:\s{2,}(\S+))?\s*$"));
    // phpstan raw: "/path/a.php:12:Message".
    static PHPSTAN: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^(\S+\.php):\d+:(.+)$"));
    // go vet: "a.go:3:2: message".
    static GO: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^(?:vet: )?(\S+\.go):\d+:\d+: (.+)$"));
    // dart/flutter analyze: "  error - lib/a.dart:3:5 - message - code" (also "error • message • lib/a.dart:3:5 • code").
    static DART: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^\s*error - (\S+?):\d+:\d+ - (.+?)(?: - \w+)?$"));
    static DART2: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^\s*error • (.+?) • (\S+?):\d+:\d+(?: • \w+)?$"));
    // ruff concise: "a.py:3:1: F401 `os` imported but unused".
    static RUFF: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^(\S+\.py):\d+:\d+: ([A-Z]+\d+ .+)$"));

    let o = plain(output);
    let root_s = root.to_string_lossy().replace('\\', "/");
    let rel = |p: &str| {
        let p = p.replace('\\', "/");
        let p = p
            .strip_prefix(&format!("{root_s}/"))
            .map(str::to_string)
            .unwrap_or(p);
        p.strip_prefix("./").map(str::to_string).unwrap_or(p)
    };
    let mut m = BTreeMap::new();
    let mut add = |file: &str, msg: &str| {
        m.insert(format!("{}: {}", rel(file), msg.trim()), false);
    };
    for c in RUST.captures_iter(&o) {
        add(&c[2], &c[1]);
    }
    for c in GEN.captures_iter(&o) {
        add(&c[1], &c[2]);
    }
    for c in TSC.captures_iter(&o) {
        add(&c[1], &c[2]);
    }
    let mut file = String::new();
    for line in o.lines() {
        if ESLINT_FILE.is_match(line) {
            file = line.trim().to_string();
        } else if let Some(c) = ESLINT.captures(line).filter(|_| !file.is_empty()) {
            let msg = match c.get(2) {
                Some(rule) => format!("{} ({})", c[1].trim(), rule.as_str()),
                None => c[1].trim().to_string(),
            };
            add(&file.clone(), &msg);
        }
    }
    for c in PHPSTAN.captures_iter(&o) {
        add(&c[1], &c[2]);
    }
    for c in GO.captures_iter(&o) {
        add(&c[1], &c[2]);
    }
    for c in DART.captures_iter(&o) {
        add(&c[1], &c[2]);
    }
    for c in DART2.captures_iter(&o) {
        add(&c[2], &c[1]);
    }
    for c in RUFF.captures_iter(&o) {
        add(&c[1], &c[2]);
    }
    m
}

/// Stage c, static part: the clean start's static checks again; only new errors fail.
pub fn check_static(db: &Db, plan_id: i64, run_id: &str, step_id: i64, env: &Env) -> Res<Compare> {
    baseline::check_kind(db, plan_id, run_id, step_id, env, "static")
}

/// A secret found in a step's diff. The value is never kept, only its kind and a hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Secret {
    pub file: String,
    pub line: usize,
    pub kind: String,
    /// The first characters and the length, e.g. "AKIA… (20 chars)".
    pub hint: String,
}

fn hint(v: &str) -> String {
    let head: String = v.chars().take(4).collect();
    format!("{head}… ({} chars)", v.chars().count())
}

/// Values that are clearly not real secrets.
fn placeholder(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    const WORDS: &[&str] = &[
        "example",
        "changeme",
        "change_me",
        "change-me",
        "your",
        "xxx",
        "placeholder",
        "dummy",
        "fake",
        "sample",
        "redacted",
        "***",
        "...",
        "${",
        "{{",
        "<",
        "env(",
        "getenv",
        "process.env",
        "os.environ",
        "todo",
        "secret_here",
        "password_here",
        "not_a_",
        "notreal",
        "test",
    ];
    WORDS.iter().any(|w| l.contains(w))
}

/// A value set to a secret-sounding key that is not a secret itself: an address without a password in it (an OAuth
/// provider's `'token' => 'https://oauth2.googleapis.com/token'`) or a bare name (a settings key read by name,
/// `'secret' : 'app_secret'`). Seen 2026-12-16: these failed four steps of one run on a plugin they never wrote.
fn named_not_secret(v: &str) -> bool {
    static URL: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z][a-z0-9+.-]*://[^\s@]+$"));
    static NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z]+(?:[_.-][A-Za-z]+)+$"));
    URL.is_match(v) || NAME.is_match(v)
}

const LOCKFILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "Cargo.lock",
    "composer.lock",
    "Gemfile.lock",
    "poetry.lock",
    "pubspec.lock",
    "go.sum",
];

/// Scans the lines a diff adds. `own`: the project's secret values (name, value), found anywhere.
pub fn scan_text(file: &str, diff: &str, own: &[(String, String)]) -> Vec<Secret> {
    static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        vec![
            (
                "private key",
                re(
                    r"-----BEGIN (?:RSA |EC |DSA |OPENSSH |PGP |ENCRYPTED )?PRIVATE KEY( BLOCK)?-----",
                ),
            ),
            ("AWS access key", re(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")),
            (
                "GitHub token",
                re(r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{50,})"),
            ),
            ("Slack token", re(r"\bxox[abposr]-[A-Za-z0-9-]{10,}")),
            ("Stripe live key", re(r"\b[rs]k_live_[0-9A-Za-z]{16,}")),
            ("Google API key", re(r"\bAIza[0-9A-Za-z_-]{35}\b")),
            (
                "model API key",
                re(r"\bsk-(?:ant-[A-Za-z0-9_-]{20,}|proj-[A-Za-z0-9_-]{20,}|[A-Za-z0-9]{40,})"),
            ),
            (
                "JSON web token",
                re(r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"),
            ),
        ]
    });
    // password = "…", api_key: '…', "secret": "…", DB_PASSWORD=… (env files).
    static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r#"(?i)(pass(?:word|wd)?|pwd|secret|api[_-]?key|apikey|access[_-]?key|auth[_-]?token|token|private[_-]?key|client[_-]?secret)["']?\s*(?:=>|[:=])\s*["']([^"'\s]{8,})["']"#,
        )
    });
    static ENVLINE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)^\s*(?:export\s+)?[A-Z0-9_]*(PASSWORD|SECRET|TOKEN|API_KEY|PRIVATE_KEY)[A-Z0-9_]*\s*=\s*([^\s#]{8,})",
        )
    });
    static HUNK: LazyLock<Regex> = LazyLock::new(|| re(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@"));

    let name = file.rsplit('/').next().unwrap_or(file);
    if LOCKFILES.contains(&name) {
        return Vec::new();
    }
    let env_file = name.starts_with(".env") || name.ends_with(".env");
    let mut found = Vec::new();
    let mut line_no = 0usize;
    let mut in_hunk = false;
    for l in diff.lines() {
        if let Some(c) = HUNK.captures(l) {
            line_no = c[1].parse().unwrap_or(1);
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        let Some(added) = l.strip_prefix('+') else {
            if l.starts_with(' ') {
                line_no += 1;
            }
            continue;
        };
        let mut push = |kind: &str, value: &str| {
            if !found
                .iter()
                .any(|s: &Secret| s.line == line_no && s.kind == kind)
            {
                found.push(Secret {
                    file: file.to_string(),
                    line: line_no,
                    kind: kind.to_string(),
                    hint: hint(value),
                });
            }
        };
        for (k, v) in own {
            if v.len() >= 6 && added.contains(v.as_str()) {
                push(&format!("the project's secret {k}"), v);
            }
        }
        for (kind, r) in PATTERNS.iter() {
            if let Some(m) = r.find(added)
                && (*kind == "private key" || !placeholder(m.as_str()))
            {
                push(kind, m.as_str());
            }
        }
        for c in ASSIGN.captures_iter(added) {
            let v = &c[2];
            let mixed = v.chars().any(|c| c.is_ascii_alphabetic())
                && v.chars().any(|c| !c.is_ascii_alphabetic());
            if mixed && !placeholder(v) && !named_not_secret(v) {
                push(&format!("{} value", c[1].to_ascii_lowercase()), v);
            }
        }
        if env_file && let Some(c) = ENVLINE.captures(added) {
            let v = c[2].trim_matches(['"', '\'']);
            if v.len() >= 8 && !placeholder(v) {
                push(&format!("{} value", c[1].to_ascii_lowercase()), v);
            }
        }
        line_no += 1;
    }
    found
}

/// The secret scan of a step's whole diff.
pub fn scan(changes: &[Changed], own: &[(String, String)]) -> Vec<Secret> {
    changes
        .iter()
        .filter(|c| c.kind != "deleted")
        .flat_map(|c| scan_text(&c.path, &c.diff, own))
        .collect()
}

/// Stage c, secret part: scans the step's diff and writes one timeline line. Any secret fails the step at once.
pub fn scan_step(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    step_id: i64,
    changes: &[Changed],
    env: &Env,
) -> Res<Vec<Secret>> {
    let found = scan(changes, &env.vars);
    let (event, reason) = if found.is_empty() {
        ("secret_scan_passed", "no secret in the diff".to_string())
    } else {
        let list: Vec<String> = found
            .iter()
            .map(|s| format!("{}:{} ({})", s.file, s.line, s.kind))
            .collect();
        (
            "secret_found",
            format!("secret in the diff: {}", list.join(", ")),
        )
    };
    let data = json!({
        "found": found.iter().map(|s| json!({"file": s.file, "line": s.line, "kind": s.kind, "hint": s.hint}))
            .collect::<Vec<_>>(),
    });
    db::timeline_add(
        db,
        plan_id,
        Some(run_id),
        Some(step_id),
        "runner",
        event,
        &reason,
        &data,
    )?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::plan::v2::baseline::clean_start;
    use crate::plan::v2::db::{NewStep, plan_open, step_add, timeline};

    fn ch(path: &str, before: &str, after: &str) -> Changed {
        Changed {
            path: path.into(),
            kind: if before.is_empty() {
                "added"
            } else {
                "changed"
            }
            .into(),
            diff: crate::snapshots::unified(path, before, after),
        }
    }

    #[test]
    fn commands_only_for_tools_the_project_has() {
        let d = tempfile::tempdir().unwrap();
        assert!(commands(d.path()).is_empty());
        std::fs::write(d.path().join("Cargo.toml"), "[package]\n").unwrap();
        std::fs::write(
            d.path().join("package.json"),
            r#"{"scripts":{"typecheck":"tsc --noEmit","lint":"eslint ."}}"#,
        )
        .unwrap();
        std::fs::write(d.path().join("go.mod"), "module x\n").unwrap();
        std::fs::write(
            d.path().join("pyproject.toml"),
            "[tool.ruff]\nline-length = 100\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("pubspec.yaml"),
            "dependencies:\n  flutter:\n    sdk: flutter\n",
        )
        .unwrap();
        let c = commands(d.path());
        assert_eq!(
            c,
            vec![
                "cargo clippy --all-targets --message-format=short",
                "npm run -s typecheck",
                "npm run -s lint",
                "go vet ./...",
                "flutter analyze",
                "ruff check --output-format=concise .",
            ]
        );
        // phpstan only with its binary and its config.
        std::fs::create_dir_all(d.path().join("vendor/bin")).unwrap();
        std::fs::write(d.path().join("vendor/bin/phpstan"), "").unwrap();
        assert!(!commands(d.path()).iter().any(|c| c.contains("phpstan")));
        std::fs::write(d.path().join("phpstan.neon"), "").unwrap();
        assert!(commands(d.path()).iter().any(|c| c.contains("phpstan")));
    }

    #[test]
    fn errors_of_each_tool_without_line_numbers() {
        let root = Path::new("/work/shop");
        let out = "\
error[E0308]: mismatched types\n  --> src/a.rs:3:5\n\
src/b.rs:9:1: error: unused variable `x`\n\
src/b.rs:10:1: warning: unused import\n\
src/c.ts(4,2): error TS2322: Type 'string' is not assignable to type 'number'.\n\
/work/shop/src/d.js\n  3:5  error  'x' is not defined  no-undef\n  4:1  warning  Unexpected console  no-console\n\
/work/shop/app/E.php:12:Undefined variable $x\n\
pkg/f.go:3:2: fmt.Printf format %d has arg s of wrong type string\n\
  error - lib/g.dart:3:5 - Undefined name 'y' - undefined_identifier\n\
app/h.py:7: error: Incompatible return value type\n\
app/i.py:1:1: F401 `os` imported but unused\n";
        let m = issues(out, root);
        for key in [
            "src/a.rs: error[E0308]: mismatched types",
            "src/b.rs: error: unused variable `x`",
            "src/c.ts: error TS2322: Type 'string' is not assignable to type 'number'.",
            "src/d.js: 'x' is not defined (no-undef)",
            "app/E.php: Undefined variable $x",
            "pkg/f.go: fmt.Printf format %d has arg s of wrong type string",
            "lib/g.dart: Undefined name 'y'",
            "app/h.py: error: Incompatible return value type",
            "app/i.py: F401 `os` imported but unused",
        ] {
            assert!(m.contains_key(key), "missing {key} in {m:#?}");
        }
        assert!(
            !m.keys()
                .any(|k| k.contains("warning") || k.contains("console")),
            "{m:#?}"
        );
        // The same error on another line is the same issue.
        assert_eq!(issues(&out.replace("3:5", "30:1"), root).len(), m.len());
    }

    #[test]
    #[cfg(unix)]
    fn only_new_static_errors_fail_a_step() {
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
        // A project with ruff configured; a fake ruff prints the issues in a file.
        std::fs::write(dir.path().join("ruff.toml"), "").unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin/ruff"), "#!/bin/sh\ncat \"$(dirname \"$0\")/../issues\"; [ ! -s \"$(dirname \"$0\")/../issues\" ]\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                dir.path().join("bin/ruff"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        std::fs::write(
            dir.path().join("issues"),
            "app/a.py:1:1: F401 `os` imported but unused\n",
        )
        .unwrap();
        let mut env = Env::new(dir.path());
        let path = format!(
            "{}:{}",
            dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        env.vars = vec![("PATH".into(), path)];
        let snaps = clean_start(&db, p.id, "r", &env).unwrap();
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].kind, "static");

        // The old error moved down a few lines: known, not new.
        std::fs::write(
            dir.path().join("issues"),
            "app/a.py:4:1: F401 `os` imported but unused\n",
        )
        .unwrap();
        let c = check_static(&db, p.id, "r", s.id, &env).unwrap();
        assert!(c.ok, "{c:?}");
        assert_eq!(c.known.len(), 1);

        // A new error: the step's fault.
        std::fs::write(
            dir.path().join("issues"),
            "app/a.py:4:1: F401 `os` imported but unused\napp/b.py:2:5: F821 Undefined name `y`\n",
        )
        .unwrap();
        let c = check_static(&db, p.id, "r", s.id, &env).unwrap();
        assert!(!c.ok);
        assert_eq!(c.new_failing, vec!["app/b.py: F821 Undefined name `y`"]);
        let ev: Vec<String> = timeline(&db, p.id, 0)
            .unwrap()
            .into_iter()
            .map(|e| e.event)
            .collect();
        assert_eq!(ev, vec!["clean_start", "static_passed", "static_failed"]);
    }

    #[test]
    fn v17_secrets_in_the_diff_with_file_and_line() {
        let before = "a = 1\nb = 2\nc = 3\n";
        let after =
            "a = 1\nb = 2\naws = \"AKIAIOSFODNN7REALKEY\"\nc = 3\npassword = \"Hx7#kd92LmQ\"\n";
        let found = scan(&[ch("app/config.py", before, after)], &[]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            (
                found[0].file.as_str(),
                found[0].line,
                found[0].kind.as_str()
            ),
            ("app/config.py", 3, "AWS access key")
        );
        assert_eq!(
            (found[1].line, found[1].kind.as_str()),
            (5, "password value")
        );
        // The value is never shown whole.
        assert!(
            !found[0].hint.contains("AKIAIOSFODNN7REALKEY") && found[0].hint.starts_with("AKIA")
        );

        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
        let found = scan(&[ch("deploy/id_ed25519", "", key)], &[]);
        assert_eq!((found[0].line, found[0].kind.as_str()), (1, "private key"));

        let env = "APP_NAME=shop\nDB_PASSWORD=s3cr3tPass99\n";
        let found = scan(&[ch(".env", "", env)], &[]);
        assert_eq!(
            (found[0].line, found[0].kind.as_str()),
            (2, "password value")
        );

        // The project's own secret value, wherever it lands.
        let own = vec![("SMTP_PASS".to_string(), "qwerty-778899".to_string())];
        let found = scan(&[ch("README.md", "", "log in with qwerty-778899\n")], &own);
        assert_eq!(found[0].kind, "the project's secret SMTP_PASS");
    }

    #[test]
    fn addresses_and_setting_names_are_not_secret_values() {
        // The lines that failed four steps of one run (2026-12-16): OAuth token endpoints and a settings key name.
        let after = "'token' => 'https://oauth2.googleapis.com/token',\n\
            'token' => 'https://login.microsoftonline.com/common/oauth2/v2.0/token',\n\
            'token' => 'https://github.com/login/oauth/access_token',\n\
            return (string) ($wa[qpa_wa_mode($wa) === 'bridge' ? 'bridge_secret' : 'app_secret'] ?? '');\n";
        let found = scan(&[ch("inc/oauth-providers.php", "", after)], &[]);
        assert!(found.is_empty(), "{found:?}");
        // A password inside an address, or a real value, still counts.
        let after = "'token' => 'https://bot:Hx7kd92LmQ@example.org/hook',\n'secret' => 'Hx7kd92_LmQ',\n'secret' => 'sk_9f8e7d6c5b4a',\n";
        let found = scan(&[ch("inc/a.php", "", after)], &[]);
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn placeholders_lockfiles_and_removed_lines_are_not_secrets() {
        let after = "password = \"changeme123\"\napi_key = \"${API_KEY}\"\ntoken = \"your-token-here\"\npassword = \"short\"\nkey = os.environ[\"API_KEY\"]\n";
        assert!(scan(&[ch("app/a.py", "", after)], &[]).is_empty());
        let lock = "\"integrity\": \"sha512-AKIAIOSFODNN7REALKEYabc\"\n";
        assert!(scan(&[ch("package-lock.json", "", lock)], &[]).is_empty());
        // A secret the step removes is not a secret it added.
        let found = scan(
            &[ch(
                "app/b.py",
                "aws = \"AKIAIOSFODNN7REALKEY\"\n",
                "aws = None\n",
            )],
            &[],
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn scan_step_writes_the_timeline() {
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
        assert!(
            scan_step(&db, p.id, "r", s.id, &[ch("a.py", "", "x = 1\n")], &env)
                .unwrap()
                .is_empty()
        );
        let bad = ch(
            "src/keys.ts",
            "",
            "export const k = \"ghp_abcdefghijklmnopqrstuvwxyz0123456789AB\";\n",
        );
        assert_eq!(
            scan_step(&db, p.id, "r", s.id, &[bad], &env).unwrap().len(),
            1
        );
        let ev = timeline(&db, p.id, 0).unwrap();
        assert_eq!(ev[0].event, "secret_scan_passed");
        assert_eq!(ev[1].event, "secret_found");
        assert!(
            ev[1].reason.contains("src/keys.ts:1 (GitHub token)"),
            "{}",
            ev[1].reason
        );
        assert!(!ev[1].data.to_string().contains("ghp_abcdefghijklmnop"));
    }
}
