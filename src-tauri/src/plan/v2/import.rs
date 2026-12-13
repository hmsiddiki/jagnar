//! One-time import of a v1 Markdown plan (docs/RUNNER-V2.md section 1): the file's steps, sub-steps, Needs and Model
//! lines become rows, its `Validate:` / `Check:` / `Done when:` lines become checks the runner runs itself, and every
//! heading and line of prose is kept where it was, so the view written from the database loses nothing. Steps in the
//! plan's archive file come in as done (never shown again, but their numbers are never reused). After the import
//! the database is the truth: the file is not read again.

use super::db::{self, Brief, NewStep, Plan, Status};
use crate::plan::tasklist::{self, StepStatus};
use crate::store::Db;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

/// The hash the runner keeps of the text it last wrote or read, to see an edit made from outside.
pub fn text_hash(text: &str) -> String {
    let d = Sha256::digest(text.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// The commands a check line names in backticks, in order (a line with two of them is two checks). Empty when it names
/// none the runner could run; a line with one gives that one.
pub fn command_spans(text: &str) -> Vec<String> {
    static TICKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
    static MIN_TESTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bat least\s+(\d+)\s+tests?\b").unwrap());
    let t = text.trim();
    let min = MIN_TESTS.is_match(t);
    let mut out: Vec<String> = Vec::new();
    for c in TICKS.captures_iter(t) {
        let span = c[1].trim().to_string();
        if span_is_command(t, &span, min) && !is_file_name(&span) && !out.contains(&span) {
            out.push(span);
        }
    }
    out
}

/// The check line's words without a leading "Done when:" (or "Validate:" / "Check:"), which the form adds itself.
pub fn strip_check_label(text: &str) -> &str {
    let t = text.trim();
    for label in ["done when", "validate", "checks", "check"] {
        if let Some(head) = t.get(..label.len())
            && head.eq_ignore_ascii_case(label)
        {
            let rest = t[label.len()..].trim_start();
            if let Some(r) = rest.strip_prefix(':') {
                return r.trim();
            }
        }
    }
    t
}

/// A check read from a line of words: its kind and spec. The original words stay in `spec.text`, so the view writes
/// them back as the owner wrote them. Words that name nothing runnable become `words`, which the start form turns
/// into a real check with the owner (section 3).
pub fn check_from_words(text: &str) -> (String, Value) {
    static TICKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)(?:\b(GET|HEAD)\s+)?(https?://[^\s`"')]+)"#).unwrap());
    static CONTAINS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\bcontains\s+["“]([^"”]+)["”]"#).unwrap());
    static STATUS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:answers|returns|status)\s+(\d{3})\b").unwrap());
    static MIN_TESTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bat least\s+(\d+)\s+tests?\b").unwrap());
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:the\s+)?file\s+`([^`]+)`\s+(exists|does\s+not\s+exist|is\s+gone)")
            .unwrap()
    });

    let t = text.trim();
    // "eyes: <what>" can only be seen by a person: it goes to the review list, in a plan file as from the planner
    // (STABLE-FLOWS 0.1.86, Mac: an owner's eyes line was read as words and stopped the step as not runnable).
    if t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("eyes:")) && !t[5..].trim().is_empty() {
        return ("eyes".into(), json!({"text": t}));
    }
    if let Some(f) = FILE.captures(t) {
        let exists = f[2].eq_ignore_ascii_case("exists");
        return (
            "file".into(),
            json!({"text": t, "path": f[1].trim(), "exists": exists}),
        );
    }
    let min = MIN_TESTS.captures(t).and_then(|m| m[1].parse::<u64>().ok());
    if let Some(command) = TICKS
        .captures_iter(t)
        .map(|c| c[1].trim().to_string())
        .find(|span| span_is_command(t, span, min.is_some()))
    {
        // A lone file name ("`fruit.txt` holds the owner's fruit name") names a file, not a program to run: it is
        // checked as that file (STABLE-FLOWS 0.1.86, Mac: sh ran `fruit.txt` and the step could never pass).
        if is_file_name(&command) {
            let mut spec = json!({"text": t, "path": command, "exists": true});
            if let Some(c) = CONTAINS.captures(t) {
                spec["contains"] = json!(c[1].to_string());
            }
            return ("file".into(), spec);
        }
        if is_test_command(&command) || min.is_some() {
            return (
                "tests".into(),
                json!({"text": t, "command": command, "min": min.unwrap_or(1)}),
            );
        }
        let mut spec = json!({"text": t, "command": command});
        // `<command>` contains "<text>": the output must have it (read outside the command, which may quote too).
        if let Some(c) = CONTAINS.captures(&t.replacen(&format!("`{command}`"), "", 1)) {
            spec["contains"] = json!(c[1].to_string());
        }
        return ("command".into(), spec);
    }
    if let Some(u) = URL.captures(t) {
        let mut spec =
            json!({"text": t, "url": u[2].trim_end_matches(['.', ',', ';']), "status": 200});
        if let Some(m) = u.get(1) {
            spec["method"] = json!(m.as_str().to_uppercase());
        }
        if let Some(s) = STATUS.captures(t).and_then(|s| s[1].parse::<u16>().ok()) {
            spec["status"] = json!(s);
        }
        if let Some(c) = CONTAINS.captures(t) {
            spec["contains"] = json!(c[1].to_string());
        }
        return ("url".into(), spec);
    }
    ("words".into(), json!({"text": t}))
}

/// Whether a backticked span of a check line is a program to run, not a word of prose that happens to be quoted
/// (STABLE-FLOWS bank b8 on 0.1.92: `/login`, `false` and `tests/fixtures/telegram/` were run as commands and those
/// steps could never pass). A span is a command when the line starts with it (after an optional "Run"), when it is
/// a test command, when the line asks for "at least N tests", or when the span itself reads as an invocation: a
/// program name followed by arguments. Never a command: a lone `true`/`false`, a path that starts or ends with "/",
/// a URL (alone or after its method), or a call such as `qp_login_url()`.
fn span_is_command(line: &str, span: &str, has_min_tests: bool) -> bool {
    if span.is_empty()
        || span.starts_with('/')
        || span.ends_with('/')
        // A URL alone or after its method is a URL check; a program given a URL (`curl -s http://...`) is a command.
        || span.contains("://")
            && (!span.contains(char::is_whitespace)
                || ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH"]
                    .contains(&span.split_whitespace().next().unwrap_or("").to_uppercase().as_str()))
        || span.ends_with(')') && !span.contains(char::is_whitespace)
        || matches!(
            span.to_lowercase().as_str(),
            "true" | "false" | "null" | "none"
        )
    {
        // A backticked URL is a URL check, not a program; the rest are values.
        return false;
    }
    // "Run `x`" and "file `x` contains ..." start with their span too.
    let rest = ["run ", "file "]
        .iter()
        .find_map(|w| {
            line.get(..w.len())
                .filter(|p| p.eq_ignore_ascii_case(w))
                .map(|_| line[w.len()..].trim_start())
        })
        .unwrap_or(line);
    if rest.starts_with(&format!("`{span}`")) || is_test_command(span) || has_min_tests {
        return true;
    }
    let mut words = span.split_whitespace();
    let first = words.next().unwrap_or("");
    words.next().is_some()
        && first.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '.')
        && first.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '\\' | '~')
        })
}

/// One word that reads as a file in the project (a name with an extension, maybe in folders), not as a command: no
/// spaces or shell signs, not a script run by its path (`./build.sh`) and no URL.
fn is_file_name(w: &str) -> bool {
    let name = w.rsplit('/').next().unwrap_or(w);
    !w.is_empty()
        && !w.contains(char::is_whitespace)
        && !w.starts_with(['.', '/', '~', '-', '$'])
        && !w.contains("://")
        && !w.contains(['|', '&', ';', '<', '>', '(', ')', '=', '*', '?', '"', '\''])
        && name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric())
        })
        && !name.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// A Done when line that is one shell command written without backticks (`python3 x.py a.csv | tail -n 1`), as a
/// plan agent writes a check it proposes on its own line: the command, without a leading "Done when". None for words.
/// It reads as a command when its first word is shaped like a program (lower case, no sentence signs) and the line
/// has a shell sign (a pipe, `&&`, `;`, a redirect), a flag, a file argument, or runs a script by its path. Prose
/// ("the page looks right", "npm test passes") stays words.
pub fn plain_command(text: &str) -> Option<String> {
    let mut t = text.trim();
    if t.get(..9)
        .is_some_and(|p| p.eq_ignore_ascii_case("done when"))
    {
        t = t[9..].trim_start_matches(':').trim();
    }
    if t.is_empty() || t.contains(['`', '\n']) {
        return None;
    }
    let mut words = t.split_whitespace();
    let first = words.next()?;
    let program = first.chars().all(|c| {
        c.is_ascii_lowercase()
            || c.is_ascii_digit()
            || matches!(c, '.' | '_' | '-' | '/' | '~' | '+')
    }) && first
        .starts_with(|c: char| c.is_ascii_lowercase() || matches!(c, '.' | '/' | '~'))
        && !first.ends_with('.');
    if !program {
        return None;
    }
    let by_path = first.starts_with("./") || first.starts_with('/') || first.starts_with("~/");
    let sign = [" | ", " && ", " || ", "; ", " > ", " >> ", " < ", " 2>"]
        .iter()
        .any(|s| t.contains(s));
    let rest: Vec<&str> = words.collect();
    let flag = rest.iter().any(|w| w.len() > 1 && w.starts_with('-'));
    let file = rest.first().is_some_and(|w| is_file_name(w));
    (by_path || sign || flag || file).then(|| t.to_string())
}

/// A command that runs a test suite (its count is read, and 0 tests ran is a failure).
pub fn is_test_command(command: &str) -> bool {
    let c = command.to_lowercase();
    [
        "cargo test",
        "cargo nextest",
        "npm test",
        "npm run test",
        "pnpm test",
        "yarn test",
        "vitest",
        "jest",
        "phpunit",
        "pytest",
        "flutter test",
        "go test",
        "dotnet test",
    ]
    .iter()
    .any(|k| c.contains(k))
}

/// The typed parts of a v1 step's detail lines.
#[derive(Default)]
pub(super) struct Parts {
    pub(super) goal: String,
    pub(super) requirements: Vec<String>,
    pub(super) design: Vec<String>,
    pub(super) checks: Vec<String>,
    pub(super) allowed: Vec<String>,
    pub(super) done: Vec<String>,
    pub(super) details: Vec<String>,
    /// The step's `- Waiting: owner (...)` line (what is ready for the owner), when it has one.
    pub(super) waiting: Option<String>,
    /// The step has the `- Skipped: owner chose ...` line.
    pub(super) skipped: bool,
}

pub(super) fn split_details(details: &[String]) -> Parts {
    static KEYED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^-\s+(goal|design|done when|validate|checks?|allowed|needs|model)\s*:\s*(.*)$",
        )
        .unwrap()
    });
    static NUMBERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s+(\d+)\.\s+(.+)$").unwrap());
    static DONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^-\s+\**done\b").unwrap());
    // The keyed line the next indented line (not a new `- ` item) wraps from: Goal, Design, a check or Allowed.
    #[derive(Clone, Copy)]
    enum Wrap {
        Goal,
        Design,
        Check,
        Allowed,
    }
    let mut p = Parts::default();
    let mut in_goal = false;
    let mut wrap: Option<Wrap> = None;
    for line in details {
        if in_goal && let Some(n) = NUMBERED.captures(line) {
            p.requirements.push(n[2].trim().to_string());
            wrap = None;
            continue;
        }
        let cont = line.trim_start();
        if let Some(w) = wrap
            && line.starts_with(char::is_whitespace)
            && !cont.is_empty()
            && !cont.starts_with("- ")
        {
            let last = match w {
                Wrap::Goal => Some(&mut p.goal),
                Wrap::Design => p.design.last_mut(),
                Wrap::Check => p.checks.last_mut(),
                Wrap::Allowed => p.allowed.last_mut(),
            };
            if let Some(last) = last {
                if !last.is_empty() {
                    last.push(' ');
                }
                last.push_str(cont.trim_end());
                continue;
            }
        }
        in_goal = false;
        wrap = None;
        if let Some(k) = KEYED.captures(line) {
            let rest = k[2].trim().to_string();
            match k[1].to_lowercase().as_str() {
                "goal" => {
                    p.goal = rest;
                    in_goal = true;
                    wrap = Some(Wrap::Goal);
                }
                "design" => {
                    p.design.push(rest);
                    wrap = Some(Wrap::Design);
                }
                "done when" | "validate" | "check" | "checks" => {
                    p.checks.push(rest);
                    wrap = Some(Wrap::Check);
                }
                "allowed" => {
                    p.allowed.push(rest);
                    wrap = Some(Wrap::Allowed);
                }
                // Needs and Model are read by the v1 parser already.
                _ => {}
            }
            continue;
        }
        // The two lines the view writes for an owner step: the step's state, not detail lines.
        let bare = line.trim_start_matches(['-', ' ']);
        if let Some(rest) = bare.strip_prefix(super::view::WAITING_LINE) {
            let ready = rest.trim().trim_start_matches('(').trim_end_matches(')');
            p.waiting = Some(ready.trim().to_string());
            continue;
        }
        if bare.eq_ignore_ascii_case(super::view::SKIPPED_LINE)
            || bare.eq_ignore_ascii_case(super::view::OLD_SKIPPED_LINE)
        {
            p.skipped = true;
            continue;
        }
        if DONE.is_match(line) {
            p.done.push(line.trim_start_matches(['-', ' ']).to_string());
            continue;
        }
        p.details.push(line.clone());
    }
    p
}

fn status_of(s: StepStatus) -> Status {
    match s {
        StepStatus::Done => Status::Done,
        // A v1 step marked blocked waits for the owner; in v2 that is a set-aside step until its question is asked
        // again as a typed blocker.
        StepStatus::Blocked => Status::SetAside,
        // A v1 step left started is simply not done: v2 works on it again with its own checks.
        StepStatus::Open | StepStatus::Started => Status::Open,
    }
}

/// The plan's own goal: a `Goal:` line in the prose under its title, before its first section or step.
fn plan_goal(lines: &[String], parsed: &tasklist::Plan) -> Option<String> {
    static GOAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^\s*(?:[-*]\s+)?(?:\*\*|__)?goal(?:\*\*|__)?\s*:\s*(?:\*\*|__)?\s*(.+?)\s*$",
        )
        .unwrap()
    });
    static SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{2,6}\s").unwrap());
    let first_step = parsed.steps.first().map_or(lines.len(), |s| s.line);
    lines
        .iter()
        .take(first_step)
        .take_while(|l| !SECTION.is_match(l))
        .find_map(|l| GOAL.captures(l).map(|c| c[1].trim().to_string()))
        .filter(|g| !g.is_empty())
}

/// Imports a v1 plan once. A plan that already has steps in the database is returned as it is: the database is
/// the truth from the first import on, and the file is not read again.
pub fn import_v1(
    db: &Db,
    project_id: &str,
    file: &str,
    text: &str,
    archive: Option<&str>,
) -> db::Res<Plan> {
    import_with(db, project_id, file, text, archive, true).map(|(p, _)| p)
}

/// The plan file's layout only (headings, prose, each step's block, number, title, mark and lines), for the plan's
/// judge to read (`judgeread.rs`): no meaning is guessed here, every check line is kept as the plan's words until the
/// judge says what each one is.
pub fn import_layout(
    db: &Db,
    project_id: &str,
    file: &str,
    text: &str,
    archive: Option<&str>,
) -> db::Res<Plan> {
    import_with(db, project_id, file, text, archive, false).map(|(p, _)| p)
}

/// `import_layout`, also answering whether this call laid the plan out (false when it was already there), so only
/// the call that imported says so in the timeline.
pub fn import_layout_once(
    db: &Db,
    project_id: &str,
    file: &str,
    text: &str,
    archive: Option<&str>,
) -> db::Res<(Plan, bool)> {
    import_with(db, project_id, file, text, archive, false)
}

/// One import at a time: the window may ask for a plan's start form several times at once and every ask imports
/// the plan; without this each one added the plan's prose again before its first step was refused (bank b10).
static IMPORTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn import_with(
    db: &Db,
    project_id: &str,
    file: &str,
    text: &str,
    archive: Option<&str>,
    read_checks: bool,
) -> db::Res<(Plan, bool)> {
    let _one = IMPORTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = db::plan_find(db, project_id, file)? {
        if !db::steps(db, p.id)?.is_empty() {
            return Ok((p, false));
        }
        // A plan row without steps (an import that failed part way) keeps no prose: the file is laid out again.
        db::texts_clear(db, p.id)?;
    }
    let parsed = tasklist::parse_plan(text);
    let (lines, _) = tasklist::split_lines(text);
    let title = parsed
        .sections
        .iter()
        .find(|s| s.level == 1 && !s.title.is_empty())
        .map(|s| s.title.clone())
        .unwrap_or_else(|| {
            file.rsplit('/')
                .next()
                .unwrap_or(file)
                .trim_end_matches(".md")
                .to_string()
        });
    let plan = db::plan_open(db, project_id, file, &title)?;

    // The archive's steps first: done, hidden, numbers kept.
    if let Some(a) = archive {
        for s in tasklist::parse_plan(a).steps {
            let Some(number) = s.number.clone() else {
                continue;
            };
            if db::step_by_number(db, plan.id, &number)?.is_some() {
                continue;
            }
            db::step_add(
                db,
                plan.id,
                &NewStep {
                    number,
                    title: s.title.clone(),
                    section: s.section.clone(),
                    status: Some(Status::Done),
                    archived: true,
                    ..Default::default()
                },
            )?;
        }
    }

    // Headings, prose and steps in file order. A step without a number gets the next free one, so every step can
    // be named in Needs and the timeline.
    let starts: std::collections::HashMap<usize, usize> = parsed
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| (s.line, i))
        .collect();
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.*?)\s*#*\s*$").unwrap());
    let mut used: std::collections::HashSet<String> = db::steps(db, plan.id)?
        .into_iter()
        .map(|s| s.number)
        .collect();
    let mut auto = 0u32;
    let mut prose: Vec<String> = Vec::new();
    let flush = |prose: &mut Vec<String>| -> db::Res<()> {
        if !prose.is_empty() {
            db::text_add(db, plan.id, "text", 0, &prose.join("\n"))?;
            prose.clear();
        }
        Ok(())
    };
    let mut i = 0;
    while i < lines.len() {
        if let Some(&k) = starts.get(&i) {
            flush(&mut prose)?;
            let s = &parsed.steps[k];
            let number = match &s.number {
                Some(n) if !used.contains(n) => n.clone(),
                _ => loop {
                    auto += 1;
                    let n = format!("u{auto}");
                    if !used.contains(&n) {
                        break n;
                    }
                },
            };
            used.insert(number.clone());
            let parts = split_details(&s.details);
            // An open step with the view's owner lines is an owner step the owner chose to leave open or to do it themselves.
            let owner_mode = if s.status == StepStatus::Open && parts.skipped {
                Some(db::OwnerMode::Skip)
            } else if s.status == StepStatus::Open && parts.waiting.is_some() {
                Some(db::OwnerMode::LeaveOpen)
            } else {
                None
            };
            // A letter is only a unique number between two steps (12, 12a, 12b): every step of a file is top-level
            // and worked in plan order. Only a judge's split makes sub-steps.
            let parent_id = None;
            let step = db::step_add(
                db,
                plan.id,
                &NewStep {
                    number,
                    title: s.title.clone(),
                    section: s.section.clone(),
                    note: s.note.clone(),
                    status: Some(match owner_mode {
                        Some(db::OwnerMode::Skip) => Status::Skipped,
                        Some(_) => Status::Waiting,
                        None => status_of(s.status),
                    }),
                    goal: parts.goal,
                    requirements: parts.requirements,
                    design: parts.design.join("\n"),
                    details: parts.details,
                    model: s.model.clone().unwrap_or_default(),
                    needs: s.needs.clone(),
                    parent_id,
                    done_note: parts.done.join("\n"),
                    archived: false,
                },
            )?;
            if let Some(mode) = owner_mode {
                db::owner_step_set(db, step.id, mode)?;
                if let Some(ready) = &parts.waiting {
                    db::owner_step_ready(db, step.id, ready)?;
                }
            }
            for words in &parts.checks {
                let (kind, spec) = if read_checks {
                    check_from_words(words)
                } else {
                    ("words".to_string(), json!({"text": words}))
                };
                db::check_add(db, plan.id, Some(step.id), &kind, &spec)?;
            }
            for words in &parts.allowed {
                // Read into target + action by the grants step; kept as the owner's words until then.
                db::grant_add(
                    db,
                    plan.id,
                    &db::NewGrant {
                        step_id: Some(step.id),
                        target_kind: "words",
                        target: words,
                        action: "",
                        granted_by: "plan",
                        why: "Allowed line in the plan",
                    },
                )?;
            }
            i = s.end.max(i + 1);
            continue;
        }
        if let Some(h) = HEADING.captures(&lines[i]) {
            flush(&mut prose)?;
            db::text_add(db, plan.id, "heading", h[1].len() as i64, &h[2])?;
        } else {
            prose.push(lines[i].clone());
        }
        i += 1;
    }
    flush(&mut prose)?;
    if db::plan_get(db, plan.id)?.brief == Brief::default() {
        db::plan_set_status(db, plan.id, "imported")?;
    }
    // A Goal line under the plan's title is the brief's goal (the spec review reads it), when it has none.
    if let Some(goal) = plan_goal(&lines, &parsed) {
        let mut brief = db::plan_get(db, plan.id)?.brief;
        if brief.goal.trim().is_empty() {
            brief.goal = goal;
            db::plan_set_brief(db, plan.id, &brief)?;
        }
    }
    db::plan_set_md_hash(db, plan.id, &text_hash(text))?;
    Ok((db::plan_get(db, plan.id)?, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# Release tool\n\nIntro line.\n\n## A. Settings\n\n- [x] **11. Make the table**\n  - Done 2026-12-01: table made\n- [ ] **12. Save the release settings** (settings page)\n  - Goal: the form stores its values\n    1. values saved in qrt_settings\n    2. shown after a reload\n  - Done when: `php vendor/bin/phpunit tests/SettingsTest.php` passes with at least 3 tests\n  - Validate: GET http://qpfixbase.local/qadmin/release-settings contains \"Saved values\"\n  - Allowed: host qpfixbase.local (read and write)\n  - Design: PHP under WNMP\n  - Edit settings.php\n  - Needs: 11\n  - Model: claude-sonnet-5-5\n- [!] **12a. Sub step**\n  - Check: the page looks right\n\nA note between steps.\n\n## B. Later\n\n- [-] Unnumbered step\n";

    #[test]
    fn a_v1_plan_comes_in_with_its_parts_checks_grants_and_prose() {
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(
            &db,
            "proj",
            "docs/PLAN.md",
            PLAN,
            Some("- [x] **10. Old step**\n"),
        )
        .unwrap();
        assert_eq!(p.title, "Release tool");
        let steps = db::steps(&db, p.id).unwrap();
        let numbers: Vec<&str> = steps.iter().map(|s| s.number.as_str()).collect();
        assert_eq!(numbers, vec!["10", "11", "12", "12a", "u1"]);
        assert!(steps[0].archived && steps[0].status == Status::Done);
        assert_eq!(steps[1].done_note, "Done 2026-12-01: table made");

        let s12 = &steps[2];
        assert_eq!(s12.goal, "the form stores its values");
        assert_eq!(
            s12.requirements,
            vec!["values saved in qrt_settings", "shown after a reload"]
        );
        assert_eq!(s12.design, "PHP under WNMP");
        assert_eq!(s12.details, vec!["- Edit settings.php"]);
        assert_eq!(s12.needs, vec!["11"]);
        assert_eq!(s12.model, "claude-sonnet-5-5");
        assert_eq!(s12.note, "(settings page)");

        let checks = db::checks(&db, p.id, Some(s12.id)).unwrap();
        assert_eq!(checks[0].kind, "tests");
        assert_eq!(checks[0].spec["min"], 3);
        assert_eq!(checks[1].kind, "url");
        assert_eq!(checks[1].spec["contains"], "Saved values");
        assert_eq!(checks[1].spec["method"], "GET");
        assert_eq!(
            db::grants_for(&db, p.id, Some(s12.id)).unwrap()[0].target,
            "host qpfixbase.local (read and write)"
        );

        assert_eq!(steps[3].parent_id, None);
        assert_eq!(steps[3].status, Status::SetAside);
        assert_eq!(
            db::checks(&db, p.id, Some(steps[3].id)).unwrap()[0].kind,
            "words"
        );
        assert_eq!(steps[4].status, Status::Open);
        assert_eq!(steps[4].title, "Unnumbered step");

        let texts = db::texts(&db, p.id).unwrap();
        assert!(
            texts
                .iter()
                .any(|t| t.kind == "heading" && t.text == "A. Settings" && t.level == 2)
        );
        assert!(
            texts
                .iter()
                .any(|t| t.text.contains("A note between steps."))
        );
        assert_eq!(p.md_hash, text_hash(PLAN));
    }

    #[test]
    fn a_plan_is_imported_once_and_the_file_is_not_read_again() {
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", PLAN, None).unwrap();
        let again = import_v1(
            &db,
            "proj",
            "PLAN.md",
            "- [ ] **1. Something else**\n",
            None,
        )
        .unwrap();
        assert_eq!(p.id, again.id);
        assert_eq!(db::steps(&db, p.id).unwrap().len(), 4);
    }

    #[test]
    fn words_become_the_right_check_kinds() {
        assert_eq!(check_from_words("`cargo test plan::v2`").0, "tests");
        assert_eq!(check_from_words("`npm run check`").0, "command");
        // A command's wanted output is read outside its backticks only.
        let (k, s) = check_from_words("`curl -s -w '%{http_code}' http://x/hook` contains \"200\"");
        assert_eq!(
            (k.as_str(), s["contains"].as_str()),
            ("command", Some("200"))
        );
        assert!(
            check_from_words("`grep 'contains \"x\"' a.txt`")
                .1
                .get("contains")
                .is_none()
        );
        assert_eq!(
            check_from_words("`GET http://x.local/health` answers 200").0,
            "url"
        );
        assert_eq!(
            check_from_words("`http://x.local/health` answers 200").0,
            "url"
        );
        assert_eq!(
            check_from_words("`./build.sh` and at least 5 tests").1["min"],
            5
        );
        let (k, s) = check_from_words("https://x.local/health answers 204");
        assert_eq!((k.as_str(), s["status"].as_u64()), ("url", Some(204)));
        assert_eq!(check_from_words("file `dist/app.js` exists").0, "file");
        assert_eq!(check_from_words("the page looks right").0, "words");
        assert_eq!(check_from_words("Eyes: the logo looks right").0, "eyes");
        assert_eq!(check_from_words("eyes:").0, "words");
    }

    /// STABLE-FLOWS 0.1.86 (Mac): "Validate: `fruit.txt` holds the owner's fruit name." became the command
    /// `fruit.txt`, which sh can never run, so the step could not pass. A lone file name is a file check.
    #[test]
    fn a_backticked_lone_file_name_is_a_file_check_not_a_command() {
        let (k, s) = check_from_words("`fruit.txt` holds the owner's fruit name.");
        assert_eq!(
            (k.as_str(), s["path"].as_str()),
            ("file", Some("fruit.txt"))
        );
        let (k, s) = check_from_words("`docs/notes.md` contains \"mango\"");
        assert_eq!(
            (k.as_str(), s["contains"].as_str()),
            ("file", Some("mango"))
        );
        for c in [
            "`sh greet.sh Ana` prints `hello Ana`.",
            "`./build.sh`",
            "`make`",
            "`node.exe --version`",
            "`ls *.txt`",
        ] {
            assert_eq!(check_from_words(c).0, "command", "{c}");
        }
        assert_eq!(check_from_words("`1.2.3` is the version").0, "command");
    }

    /// Prose lines that merely quote a path, a value or a call are words, not commands (bank b8 on 0.1.92).
    #[test]
    fn quoted_values_in_prose_are_not_commands() {
        for c in [
            "tests with pages on and off for the `/login`, `/register` and `/login/forgot` answers, `qp_login_url()`, the confirm and reset landings",
            "tests with the setting on and off, and with a test filter returning `false` and an address:",
            "tests: status of a token from another browser refused; a second call finds it used. The page cache stores nothing under `/login/`.",
            "tests that post saved payloads from `tests/fixtures/telegram/`: good; wrong or missing secret header",
        ] {
            assert_eq!(check_from_words(c).0, "words", "{c}");
        }
        let (k, s) = check_from_words(
            "`php content/plugins/qp-auth/tests/run.php secrets` (at least 5 tests)",
        );
        assert_eq!((k.as_str(), s["min"].as_u64()), ("tests", Some(5)));
        let (k, s) = check_from_words(
            "`php content/plugins/qp-auth/tests/run.php` passes. `grep -riE \"x\" content/plugins/qp-auth` finds nothing",
        );
        assert_eq!(
            (k.as_str(), s["command"].as_str()),
            ("command", Some("php content/plugins/qp-auth/tests/run.php"))
        );
        assert_eq!(check_from_words("Run `make all` first").0, "command");
        assert_eq!(
            check_from_words("then `php x.php a` prints it").0,
            "command"
        );
    }

    /// Every plan this repository has (docs/*.md plans, the tasklist) imports with no step lost.
    #[test]
    fn the_repositorys_own_plans_import_without_losing_a_step() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files: Vec<std::path::PathBuf> = vec![root.join("DEVELOPMENT-TASKLIST.md")];
        if let Ok(dir) = std::fs::read_dir(root.join("docs")) {
            files.extend(dir.flatten().map(|e| e.path()).filter(|p| {
                let n = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                n.ends_with(".md") && n.contains("plan") && !n.contains(".archive.")
            }));
        }
        let db = Db::open_in_memory().unwrap();
        for f in files.iter().filter(|f| f.exists()) {
            let text = std::fs::read_to_string(f).unwrap();
            let name = f.to_string_lossy().to_string();
            let p = import_v1(&db, "repo", &name, &text, None).unwrap();
            let want = tasklist::parse_plan(&text).steps.len();
            assert_eq!(db::steps(&db, p.id).unwrap().len(), want, "{name}");
        }
    }

    /// Linux pass retro (step 41): the spec review said "no goal" although the plan had a Goal line under its title.
    #[test]
    fn a_goal_line_under_the_title_is_the_briefs_goal() {
        let db = Db::open_in_memory().unwrap();
        let text = "# Greeter\n\nGoal: a friendly greeting script\n\n## Steps\n\n- [ ] **1. Write greet.sh**\n  - Goal: prints hello\n";
        let p = import_v1(&db, "proj", "PLAN.md", text, None).unwrap();
        assert_eq!(p.brief.goal, "a friendly greeting script");
        // The plan still counts as imported (no brief was agreed in an interview).
        assert_eq!(p.status, "imported");
        // A Goal line inside a section or a step is not the plan's.
        let text = "# Greeter\n\n## Steps\n\nGoal: not the plan's\n\n- [ ] **1. Write greet.sh**\n  - Goal: prints hello\n";
        let p = import_v1(&db, "proj", "OTHER-PLAN.md", text, None).unwrap();
        assert_eq!(p.brief.goal, "");
        let text = "# Greeter\n\n**Goal:** bold goal\n\n- [ ] **1. Write greet.sh**\n";
        let p = import_v1(&db, "proj", "THIRD-PLAN.md", text, None).unwrap();
        assert_eq!(p.brief.goal, "bold goal");
    }

    /// Bank b10 live run (Mac, 2026-12-13): the window asked for the start form several times at once, every ask
    /// imported the plan, and each import added the plan's title and prose again before its first step was refused,
    /// so the plan file came out with its preamble four times over.
    #[test]
    fn imports_of_one_plan_at_the_same_time_lay_it_out_once() {
        let text = "# Notes board\n\nA small notes board.\n\n## Steps\n\n- [ ] **1. Server**\n  - Done when: `npm test` passes\n- [ ] **2. Page**\n";
        let one = Db::open_in_memory().unwrap();
        let p1 = import_layout(&one, "proj", "PLAN.md", text, None).unwrap();
        let want = db::texts(&one, p1.id).unwrap().len();
        let db = Db::open_in_memory().unwrap();
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let db = db.clone();
                std::thread::spawn(move || {
                    import_layout(&db, "proj", "PLAN.md", text, None).map(|p| p.id)
                })
            })
            .collect();
        let ids: Vec<i64> = threads
            .into_iter()
            .map(|t| t.join().unwrap().unwrap())
            .collect();
        assert!(ids.iter().all(|&i| i == ids[0]));
        assert_eq!(db::texts(&db, ids[0]).unwrap().len(), want);
        assert_eq!(db::steps(&db, ids[0]).unwrap().len(), 2);
        assert_eq!(
            super::super::view::render(&db, ids[0]).unwrap(),
            super::super::view::render(&one, p1.id).unwrap()
        );
    }

    /// A plan row left without steps by an import that failed keeps no prose of its own: the next import lays the
    /// file out from the start instead of adding its prose after the old one.
    #[test]
    fn an_import_after_a_failed_one_does_not_repeat_the_prose() {
        let text = "# Notes board\n\nIntro.\n\n## Steps\n\n- [ ] **1. Server**\n";
        let db = Db::open_in_memory().unwrap();
        let p = db::plan_open(&db, "proj", "PLAN.md", "Notes board").unwrap();
        db::text_add(&db, p.id, "heading", 1, "Notes board").unwrap();
        db::text_add(&db, p.id, "text", 0, "\nIntro.\n").unwrap();
        let p = import_layout(&db, "proj", "PLAN.md", text, None).unwrap();
        assert_eq!(super::super::view::render(&db, p.id).unwrap(), text);
    }

    /// Bank b10 live run: a Done when line wrapped onto a second line kept only its first line as the check, and the
    /// second line stayed behind as a detail line above it, so the view showed the check cut and its end elsewhere.
    #[test]
    fn a_wrapped_keyed_line_is_one_line_with_its_continuation() {
        let text = "# P\n\n## Steps\n\n- [ ] **2. Running board**\n  - With `npm start` running, add one note.\n  - Done when: `GET http://127.0.0.1:4310/health` answers 200 and the page at\n    `http://127.0.0.1:4310/` shows the note\n  - Design: keep it\n    small\n  - Needs: 1\n";
        let db = Db::open_in_memory().unwrap();
        let p = import_layout(&db, "proj", "PLAN.md", text, None).unwrap();
        let s = db::step_by_number(&db, p.id, "2").unwrap().unwrap();
        assert_eq!(
            s.details,
            vec!["- With `npm start` running, add one note.".to_string()]
        );
        assert_eq!(s.design, "keep it small");
        let checks = db::checks(&db, p.id, Some(s.id)).unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(
            checks[0].spec["text"],
            "`GET http://127.0.0.1:4310/health` answers 200 and the page at `http://127.0.0.1:4310/` shows the note"
        );
        // Written and read again, the view is the same text.
        let view = super::super::view::render(&db, p.id).unwrap();
        let db2 = Db::open_in_memory().unwrap();
        let p2 = import_layout(&db2, "proj", "PLAN.md", &view, None).unwrap();
        assert_eq!(super::super::view::render(&db2, p2.id).unwrap(), view);
    }
}
