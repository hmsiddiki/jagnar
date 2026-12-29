//! O3 / 24v: Jagnar's own context compression, for any AI, no Python. Tool output a model reads (logs, JSON, search
//! results, diffs, web pages) is cut down before it is sent; what was left out is kept on this machine and the model can
//! ask for it back with the `jagnar_retrieve` tool. Headroom's ideas (a router by content type, errors kept byte for
//! byte, statistics instead of keyword lists for JSON, originals kept for retrieval) were studied; this is our own code.
//!
//! Rules every compressor keeps:
//! - deterministic: the same text always gives the same result, so a conversation's earlier parts stay byte-identical
//!   from request to request and the provider's prompt cache keeps hitting;
//! - error lines (error, fail, fatal, panic, exception, traceback, denied ...) are kept as they are, with a line on
//!   each side;
//! - small output (under [`MIN_CHARS`]) and code read from files are never touched: an agent edits code by its exact
//!   text (a Read of a command's saved output, [`is_saved_output`], is output, not code);
//! - a failing test (TAP "not ok", expected/got, assertions) counts as an error line;
//! - the result says what was left out and how to get it back, in one line a model understands.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Output shorter than this is sent as it is (too small to be worth a retrieval).
pub const MIN_CHARS: usize = 2_000;
/// What a compressed result may still hold, at most, in characters (about 1,500 tokens).
const TARGET_CHARS: usize = 6_000;
/// The retrieval tool's name, for Jagnar's own agent and the proxy's MCP tool.
pub const RETRIEVE_TOOL: &str = "jagnar_retrieve";
/// How long originals are kept for retrieval.
const KEEP_SECS: u64 = 24 * 3600;

/// The machine setting for Jagnar's built-in compression (Settings, Agents). Owner 2026-11-27: off until it is proven.
/// "" or "off": off everywhere (Claude Code goes where its own settings send it, for example Headroom); "free":
/// Jagnar's own agent (its free and paid models) only, Claude Code untouched; "all": every model, Claude Code too,
/// through the built-in proxy instead of Headroom. 0.1.50's "builtin" reads as "all", its other values as off.
pub const SETTING: &str = "compression";

/// What the built-in compression covers on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    /// Jagnar's own agent only.
    Free,
    /// Every model: Jagnar's own agent and Claude Code (Headroom skipped).
    All,
}

/// The mode from the machine's settings.
pub fn mode_of(settings: &serde_json::Map<String, Value>) -> Mode {
    match settings.get(SETTING).and_then(Value::as_str) {
        Some("free") => Mode::Free,
        Some("all") | Some("builtin") => Mode::All,
        _ => Mode::Off,
    }
}

/// Whether Jagnar's own agent compresses tool output.
pub fn own_on(settings: &serde_json::Map<String, Value>) -> bool {
    mode_of(settings) != Mode::Off
}

/// An address that is a Headroom proxy (its usual port or name).
pub fn looks_like_headroom(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains(":8787") || u.contains("headroom")
}

/// What kind of text a tool output is; the router picks the compressor by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Json,
    Log,
    Search,
    Diff,
    Html,
    Code,
    Text,
}

/// One compression: the text to send, what it was, and how much it saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Compressed {
    pub text: String,
    pub kind: Kind,
    /// The original's retrieval id when something was left out (its text is kept in the store).
    pub id: Option<String>,
    pub before: usize,
    pub after: usize,
}

impl Compressed {
    fn unchanged(text: &str, kind: Kind) -> Self {
        Compressed {
            text: text.to_string(),
            kind,
            id: None,
            before: text.len(),
            after: text.len(),
        }
    }
}

/// Where the text came from, as far as the caller knows: the tool's name and, for a shell tool, its command.
#[derive(Clone, Debug, Default)]
pub struct Hint<'a> {
    pub tool: &'a str,
    pub command: &'a str,
    pub path: &'a str,
}

/// The tools whose answers are Jagnar's own words or code read through its index: the plan run's tools (`jagnar-run`)
/// and the code index (`read_lines`, `outline`, `find_symbol`, `index_get`, `project_map`) and the earlier chat's turns (`chat_turns`).
pub fn is_own_words(tool: &str) -> bool {
    let t = tool.to_ascii_lowercase();
    t.contains("jagnar-run__")
        || [
            "read_lines",
            "outline",
            "find_symbol",
            "index_get",
            "project_map",
            "chat_turns",
        ]
        .iter()
        .any(|n| t == *n || t.ends_with(&format!("__{n}")))
}

/// A line that must reach the model as it is.
pub fn is_error_line(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    [
        "error",
        "fail",
        "fatal",
        "panic",
        "exception",
        "traceback",
        "denied",
        "refused",
        "cannot ",
        "can't ",
        "not found",
        "undefined",
        "segfault",
        "abort",
        "critical",
        "warning",
        // Test runners: TAP's "not ok", the expected/got pair under it, assertions, and the marks jest and
        // others print for a failed test. A failing test must never be cut from a run's output.
        "not ok",
        "expected",
        "assert",
        "\u{2715}",
        "\u{2717}",
        "\u{2718}",
    ]
    .iter()
    .any(|w| l.contains(w))
}

/// A file read that is really an earlier command's output: Claude Code saves a big output to
/// `~/.claude/projects/<project>/<session>/tool-results/<id>.txt` and the agent reads it back with Read. It is
/// command output (a test run, a log), not code the agent edits, so it is judged by its content.
pub fn is_saved_output(hint: &Hint) -> bool {
    let tool = hint.tool.to_ascii_lowercase();
    let path = hint.path.replace('\\', "/").to_ascii_lowercase();
    tool == "read" && path.contains("/.claude/projects/") && path.contains("/tool-results/")
}

/// Whether a result is a file read (its text carries line numbers), not a saved command output.
pub fn is_file_read(hint: &Hint) -> bool {
    let tool = hint.tool.to_ascii_lowercase();
    (tool == "read" || tool.ends_with("read_file") || tool == "view") && !is_saved_output(hint)
}

/// A Read's text without its line numbers, with the first number, when nearly every line has one.
pub fn strip_line_numbers(text: &str) -> Option<(String, u64)> {
    without_line_numbers(text).map(|(plain, first, _)| (plain, first))
}

/// A Read's text without its line numbers ("     12\tok 12 - ..."), with the first and last number, when nearly every
/// line has one (at least 9 in 10); None otherwise, and the text is left as it is.
fn without_line_numbers(text: &str) -> Option<(String, u64, u64)> {
    let mut out = String::with_capacity(text.len());
    let (mut numbered, mut total) = (0usize, 0usize);
    let (mut first, mut last) = (None, 0u64);
    for line in text.lines() {
        total += 1;
        let t = line.trim_start();
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        let rest = &t[digits..];
        let body = rest
            .strip_prefix('\t')
            .or_else(|| rest.strip_prefix('\u{2192}'));
        match (digits > 0, body, t[..digits].parse::<u64>()) {
            (true, Some(body), Ok(n)) => {
                numbered += 1;
                first.get_or_insert(n);
                last = n;
                out.push_str(body);
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    (total > 0 && numbered * 10 >= total * 9).then(|| (out, first.unwrap_or(1), last))
}

/// Files an agent reads as source or text it may edit, by extension.
const SOURCE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "php", "go", "java", "kt", "kts", "swift",
    "dart", "c", "h", "cc", "cpp", "hpp", "cs", "rb", "css", "scss", "html", "htm", "vue",
    "svelte", "sql", "sh", "zsh", "toml", "yaml", "yml", "json", "md", "xml", "gradle", "ini",
    "conf",
];

/// Whether a shell command shows a source file (cat, sed -n, head, tail, nl, bat, less of a file with a source
/// extension): that is code read through the shell, and it stays whole like a Read (an agent edits by its exact text;
/// a cut view makes it read the file again).
pub fn shows_source(command: &str) -> bool {
    const VIEWERS: [&str; 7] = ["cat", "sed", "head", "tail", "nl", "bat", "less"];
    command.split(['|', ';', '&', '\n']).any(|segment| {
        let mut words = segment.split_whitespace();
        let Some(first) = words.next() else {
            return false;
        };
        let name = first.rsplit('/').next().unwrap_or(first);
        VIEWERS.contains(&name)
            && words.any(|w| {
                let w = w.trim_matches(|c| c == '"' || c == '\'');
                !w.starts_with('-')
                    && w.rsplit_once('.').is_some_and(|(stem, ext)| {
                        !stem.is_empty() && SOURCE_EXTS.contains(&ext.to_ascii_lowercase().as_str())
                    })
            })
    })
}

/// The router: what kind of text this is.
pub fn kind_of(text: &str, hint: &Hint) -> Kind {
    let tool = hint.tool.to_ascii_lowercase();
    let path = hint.path.to_ascii_lowercase();
    // Jagnar's own words (the run's step brief, notes, handover) and its code-index reads are never cut: an agent
    // cannot work from half a brief and fetched it back whole, paying twice (dirova run 2026-12-16, B18, B19).
    if is_own_words(&tool) {
        return Kind::Code;
    }
    // Files read for work: code and data an agent may edit stay whole (a .json file read is code here too). A read of
    // an earlier command's saved output is not code: it goes on to be judged by its content.
    if (tool == "read" || tool.ends_with("read_file") || tool == "view") && !is_saved_output(hint) {
        return Kind::Code;
    }
    if shows_source(hint.command) {
        return Kind::Code;
    }
    if tool == "grep" || tool == "search" || tool.contains("search") || tool.contains("find") {
        return Kind::Search;
    }
    let t = text.trim_start();
    if (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<Value>(t).is_ok() {
        return Kind::Json;
    }
    if t.starts_with("diff --git")
        || (t.starts_with("--- ") && t.contains("\n+++ "))
        || t.contains("\n@@ -")
    {
        return Kind::Diff;
    }
    let low = t.chars().take(400).collect::<String>().to_ascii_lowercase();
    if low.starts_with("<!doctype html")
        || low.starts_with("<html")
        || (low.contains("<div") && low.contains("</"))
    {
        return Kind::Html;
    }
    if path.ends_with(".html") || path.ends_with(".htm") {
        return Kind::Html;
    }
    let lines: Vec<&str> = t.lines().take(200).collect();
    if lines.len() >= 5 {
        let grep_like = lines.iter().filter(|l| looks_like_match(l)).count();
        if grep_like * 10 >= lines.len() * 7 {
            return Kind::Search;
        }
    }
    if lines.len() >= 20 {
        return Kind::Log;
    }
    Kind::Text
}

/// A line without its Windows drive ("C:"), so its first ':' is the one after the path.
fn without_drive(line: &str) -> (&str, &str) {
    match line.as_bytes() {
        [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => (&line[..2], &line[2..]),
        _ => ("", line),
    }
}

/// The path of a "path:12:text" line, drive included.
fn match_file(line: &str) -> &str {
    let (drive, rest) = without_drive(line);
    let path = rest.split(':').next().unwrap_or("");
    &line[..drive.len() + path.len()]
}

/// "path:12:text" or "path:12: text" (grep, ripgrep, many search tools). The path must look like one (a separator or a
/// dot, not a date): "2026-11-27T08:00:00 INFO" is a log line, not a match. A Windows "C:" drive is skipped first.
fn looks_like_match(line: &str) -> bool {
    let (_, rest) = without_drive(line);
    let mut parts = rest.splitn(3, ':');
    let (Some(file), Some(num), Some(_)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let date = file.as_bytes().first().is_some_and(u8::is_ascii_digit) && file.contains('-');
    !file.is_empty()
        && !file.contains(' ')
        && (file.contains('/') || file.contains('\\') || file.contains('.'))
        && !date
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
}

/// Compresses one tool output. Originals of anything left out go to `store` (when given) for retrieval.
pub fn compress(text: &str, hint: &Hint, store: Option<&Store>) -> Compressed {
    // A saved command output read back: compressed without the Read's line numbers, and said where it came from, so
    // the agent knows which lines of the saved file it has seen. Not worth it: the read is sent as it came.
    if is_saved_output(hint) {
        let Some((plain, first, last)) = without_line_numbers(text) else {
            return Compressed::unchanged(text, Kind::Code);
        };
        let as_output = Hint {
            tool: "saved-output",
            ..hint.clone()
        };
        let mut c = compress_plain(&plain, &as_output, store);
        if c.after >= c.before {
            return Compressed::unchanged(text, c.kind);
        }
        // 24w drive: an agent reads a big saved output in parts (lines 1-2000, then the next part). A retrieval of
        // one part searched only that part ("No line holds \"not ok\"" while a failure sat in the next one), so the
        // whole saved file is what retrieval gives back; when it cannot be read, the note says it is this part only.
        if let Some(chunk_id) = c.id.clone() {
            let whole = std::fs::read_to_string(hint.path).ok();
            let whole_id = whole.as_ref().and_then(|w| {
                let id = id_of(w);
                store.and_then(|s| s.put(&id, w).is_ok().then_some(id))
            });
            let note = match (&whole_id, &whole) {
                (Some(id), Some(w)) => format!(
                    "({RETRIEVE_TOOL} id \"{id}\" gives the whole saved output, all {} lines, not only this part; \
                     or only its lines matching a search)",
                    w.lines().count()
                ),
                _ => format!(
                    "({RETRIEVE_TOOL} id \"{chunk_id}\" gives lines {first}-{last} only, or those of them matching a \
                     search; Read the file at other offsets for the rest)"
                ),
            };
            c.text = c.text.replace(&retrieve_note(&chunk_id), &note);
            if whole_id.is_some() {
                c.id = whole_id;
            }
        }
        let out = format!(
            "[Lines {first}-{last} of {}, a command's saved output, shortened for reading:]\n{}",
            hint.path, c.text
        );
        return Compressed {
            after: out.len(),
            text: out,
            before: text.len(),
            ..c
        };
    }
    compress_plain(text, hint, store)
}

fn compress_plain(text: &str, hint: &Hint, store: Option<&Store>) -> Compressed {
    let kind = kind_of(text, hint);
    // PLAN-COMPRESS step 2: medium and long output first loses only what no reader needs (colour codes, overwritten
    // progress lines, trailing spaces, extra blank lines, a line repeated in a row said once with a count).
    if text.len() >= LOSSLESS_MIN_CHARS
        && matches!(kind, Kind::Log | Kind::Search | Kind::Text | Kind::Html)
        && let Some(clean) = lossless(text)
    {
        let mut c = compress_lossy(&clean, store, kind);
        c.before = text.len();
        // What a retrieval gives back is the cleaned text: the same lines, nothing a reader needs left out.
        return c;
    }
    compress_lossy(text, store, kind)
}

/// Output from this size gets the lossless pass.
pub const LOSSLESS_MIN_CHARS: usize = 300;

/// Lines repeated in a row this many times or more are said once with a count (when the count line is shorter).
const REPEAT_FOLD: usize = 3;

/// The lossless pass: ANSI escape sequences removed, a line overwritten with carriage returns (a progress bar) kept as
/// its last state, trailing spaces cut, blank-line runs folded to one, a line repeated in a row [`REPEAT_FOLD`] times
/// or more said once with a count. Deterministic. None when it changes nothing.
pub fn lossless(text: &str) -> Option<String> {
    let plain = strip_ansi(text);
    let mut lines: Vec<String> = Vec::new();
    for raw in plain.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        // The last state a terminal would show of a line rewritten with \r.
        let shown = raw
            .rsplit('\r')
            .find(|p| !p.trim().is_empty())
            .unwrap_or("");
        lines.push(shown.trim_end().to_string());
    }
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let mut run = 1;
        while i + run < lines.len() && lines[i + run] == *line {
            run += 1;
        }
        if line.is_empty() {
            if out.last().is_none_or(|l| !l.is_empty()) {
                out.push(String::new());
            }
        } else if run >= REPEAT_FOLD
            && (run - 1) * (line.len() + 1)
                > format!("[the line above repeated {} more times]", run - 1).len()
        {
            out.push(line.clone());
            out.push(format!("[the line above repeated {} more times]", run - 1));
        } else {
            out.extend(std::iter::repeat_n(line.clone(), run));
        }
        i += run;
    }
    let result = out.join("\n");
    (result.len() < text.len()).then_some(result)
}

/// Removes terminal escape sequences: CSI (`ESC [ ... final byte`), OSC (`ESC ] ... BEL` or `ESC \`) and two-byte
/// escapes.
fn strip_ansi(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\u{1b}') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(n) = chars.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    std::borrow::Cow::Owned(out)
}

fn compress_lossy(text: &str, store: Option<&Store>, kind: Kind) -> Compressed {
    if text.len() < MIN_CHARS || kind == Kind::Code || kind == Kind::Text {
        return Compressed::unchanged(text, kind);
    }
    let id = id_of(text);
    let cut = match kind {
        Kind::Json => json(text, &id),
        Kind::Log => log(text, &id),
        Kind::Search => search(text, &id),
        Kind::Diff => diff(text, &id),
        Kind::Html => html(text, &id),
        Kind::Code | Kind::Text => None,
    };
    match cut {
        // Worth it only when it saves at least a fifth.
        Some(out) if out.len() * 5 < text.len() * 4 => {
            let kept = store.map(|s| s.put(&id, text).is_ok()).unwrap_or(false);
            let out = if !kept {
                // Nothing to retrieve from: the note must not promise it.
                out.replace(&retrieve_note(&id), "(the rest was left out)")
            } else if let Some(gone) = cut_by_agent(text) {
                // 24w drive: the agent's own tool had already cut the middle ("... [20012 characters truncated] ..."),
                // so retrieval cannot give "the whole output": said plainly, with the way to see all of it.
                out.replace(
                    &retrieve_note(&id),
                    &format!(
                        "({RETRIEVE_TOOL} id \"{id}\" gives back what arrived here, or its lines matching a search; \
                         the tool that ran the command had already left out {gone} characters in the middle, so to \
                         see all of it, run the command again with its output sent to a file and read that file)"
                    ),
                )
            } else {
                out
            };
            Compressed {
                after: out.len(),
                text: out,
                kind,
                id: kept.then_some(id),
                before: text.len(),
            }
        }
        _ => Compressed::unchanged(text, kind),
    }
}

/// How many characters the agent's own tool cut from the middle of an output before it reached Jagnar, when it says
/// so: Claude Code's Bash writes a line "... [20012 characters truncated] ...".
fn cut_by_agent(text: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let l = l.trim();
        let rest = l.strip_prefix("... [")?;
        let (n, tail) = rest.split_once(' ')?;
        (tail == "characters truncated] ...").then(|| n.parse().ok())?
    })
}

/// The id of an original: its content hash (the same text always gets the same id).
pub fn id_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(text.as_bytes());
    h.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

fn retrieve_note(id: &str) -> String {
    format!(
        "({RETRIEVE_TOOL} id \"{id}\" gives the whole output, or only the lines matching a search)"
    )
}

/// Logs and long command output: repeated lines said once with a count, error lines and their neighbours kept, the
/// start and the end kept, the middle left out.
fn log(text: &str, id: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    // Output that fits the target is sent whole: cutting it saves little and an agent that misses the middle runs
    // another call to see it, which costs far more than the lines saved (live 2026-12-08: 60-line outputs cut to 40).
    if lines.len() < 20 || text.len() <= TARGET_CHARS {
        return None;
    }
    // Repeats: a line equal to the one before once digits are ignored (timestamps, counters, ids).
    let shape = |l: &str| {
        l.chars()
            .filter(|c| !c.is_ascii_digit())
            .collect::<String>()
    };
    let mut runs: Vec<(usize, usize)> = Vec::new(); // (first line, how many)
    for (i, l) in lines.iter().enumerate() {
        match runs.last_mut() {
            Some((start, n)) if shape(lines[*start]) == shape(l) && !is_error_line(l) => *n += 1,
            _ => runs.push((i, 1)),
        }
    }
    // Lines that must stay: errors with one line around them, and the start and the end: at least the first 15 and
    // the last 25, more while they fit two fifths and three fifths of the target.
    let mut keep = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if is_error_line(l) {
            let end = (i + 1).min(lines.len() - 1);
            keep[i.saturating_sub(1)..=end].fill(true);
        }
    }
    let fill = |it: &mut dyn Iterator<Item = &&str>, least: usize, budget: usize| {
        let mut used = 0;
        it.enumerate()
            .take_while(|(i, l)| {
                used += l.len() + 1;
                *i < least || used <= budget
            })
            .count()
    };
    let head = fill(&mut lines.iter(), 15, TARGET_CHARS * 2 / 5);
    let tail_n = fill(&mut lines.iter().rev(), 25, TARGET_CHARS * 3 / 5);
    for k in keep.iter_mut().take(head) {
        *k = true;
    }
    let tail = lines.len().saturating_sub(tail_n);
    for k in keep.iter_mut().skip(tail) {
        *k = true;
    }
    let mut out = String::new();
    let mut skipped = 0usize;
    for &(start, n) in &runs {
        let wanted = (start..start + n).any(|k| keep[k]);
        if !wanted {
            skipped += n;
            continue;
        }
        if skipped > 0 {
            out.push_str(&format!("[... {skipped} lines left out ...]\n"));
            skipped = 0;
        }
        out.push_str(lines[start]);
        out.push('\n');
        if n > 1 {
            out.push_str(&format!(
                "[... the line above {} more times, numbers changing ...]\n",
                n - 1
            ));
        }
    }
    if skipped > 0 {
        out.push_str(&format!("[... {skipped} lines left out ...]\n"));
    }
    // Still too long (errors everywhere): keep the error lines only, after the head.
    if out.len() > TARGET_CHARS * 2 {
        let mut short = String::new();
        for l in lines.iter().take(10) {
            short.push_str(l);
            short.push('\n');
        }
        let errors: Vec<&&str> = lines.iter().skip(10).filter(|l| is_error_line(l)).collect();
        let mut seen = std::collections::BTreeSet::new();
        for l in errors {
            if seen.insert(shape(l)) {
                short.push_str(l);
                short.push('\n');
            }
        }
        out = short;
    }
    Some(format!(
        "{out}[{} lines in all; repeats and the middle were left out; error lines are whole. {}]",
        lines.len(),
        retrieve_note(id)
    ))
}

/// Search results (grep, ripgrep): every file named, its first matches kept, the count of the rest said.
fn search(text: &str, id: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut files: Vec<(String, Vec<&str>)> = Vec::new();
    let mut other: Vec<&str> = Vec::new();
    for l in &lines {
        if looks_like_match(l) {
            let file = match_file(l).to_string();
            match files.iter_mut().find(|(f, _)| *f == file) {
                Some((_, v)) => v.push(l),
                None => files.push((file, vec![l])),
            }
        } else if !l.trim().is_empty() {
            other.push(l);
        }
    }
    if files.is_empty() {
        return log(text, id);
    }
    let per_file = if files.len() > 40 { 2 } else { 5 };
    let mut out = String::new();
    for l in other.iter().take(10) {
        out.push_str(l);
        out.push('\n');
    }
    for (file, hits) in &files {
        for h in hits.iter().take(per_file) {
            out.push_str(&clip(h, 300));
            out.push('\n');
        }
        if hits.len() > per_file {
            out.push_str(&format!(
                "{file}: [... {} more matches ...]\n",
                hits.len() - per_file
            ));
        }
    }
    let total: usize = files.iter().map(|(_, h)| h.len()).sum();
    Some(format!(
        "{out}[{total} matches in {} files; only the first ones per file are shown. {}]",
        files.len(),
        retrieve_note(id)
    ))
}

/// Diffs: file headers, hunk headers and changed lines kept, unchanged context cut to one line around changes.
fn diff(text: &str, id: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let changed = |l: &str| {
        (l.starts_with('+') || l.starts_with('-')) && !l.starts_with("+++") && !l.starts_with("---")
    };
    let header = |l: &str| {
        l.starts_with("diff ")
            || l.starts_with("index ")
            || l.starts_with("+++")
            || l.starts_with("---")
            || l.starts_with("@@")
            || l.starts_with("new file")
            || l.starts_with("deleted file")
            || l.starts_with("rename ")
    };
    let mut keep = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if header(l) {
            keep[i] = true;
        }
        if changed(l) {
            let end = (i + 1).min(lines.len().saturating_sub(1));
            keep[i.saturating_sub(1)..=end].fill(true);
        }
    }
    let mut out = String::new();
    let mut skipped = 0;
    for (i, l) in lines.iter().enumerate() {
        if keep[i] {
            if skipped > 0 {
                out.push_str(&format!(" [... {skipped} unchanged lines ...]\n"));
                skipped = 0;
            }
            out.push_str(l);
            out.push('\n');
        } else {
            skipped += 1;
        }
    }
    Some(format!(
        "{out}[unchanged lines were cut. {}]",
        retrieve_note(id)
    ))
}

/// Web pages: scripts, styles and comments gone, tags to plain text, blank runs closed up.
fn html(text: &str, id: &str) -> Option<String> {
    let mut s = text.to_string();
    for (open, close) in [
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<!--", "-->"),
        ("<svg", "</svg>"),
    ] {
        loop {
            let low = s.to_ascii_lowercase();
            let Some(a) = low.find(open) else { break };
            let Some(b) = low[a..].find(close) else { break };
            s.replace_range(a..a + b + close.len(), " ");
        }
    }
    let mut plain = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                plain.push(' ');
            }
            _ if !in_tag => plain.push(c),
            _ => {}
        }
    }
    let plain = plain
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"");
    let mut out = String::new();
    let mut blank = false;
    for l in plain.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() {
            if !blank && !out.is_empty() {
                out.push('\n');
            }
            blank = true;
        } else {
            out.push_str(&l);
            out.push('\n');
            blank = false;
        }
    }
    let out = if out.len() > TARGET_CHARS * 2 {
        format!(
            "{}\n[... the rest of the page ...]\n",
            clip(&out, TARGET_CHARS * 2)
        )
    } else {
        out
    };
    Some(format!(
        "{out}[the page as plain text. {}]",
        retrieve_note(id)
    ))
}

/// JSON: written compactly; long arrays keep their first and last items, items with errors, and items whose numbers
/// or texts stand out from the rest (by the array's own statistics); the count of the rest is said in their place.
fn json(text: &str, id: &str) -> Option<String> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    let cut = thin(&v, 0);
    let out = serde_json::to_string(&cut).ok()?;
    Some(format!(
        "{out}\n[JSON written compactly; long lists thinned. {}]",
        retrieve_note(id)
    ))
}

fn thin(v: &Value, depth: usize) -> Value {
    match v {
        Value::Array(items) if items.len() > 12 && depth < 8 => {
            let keep = chosen(items);
            let mut out = Vec::new();
            let mut gap = 0usize;
            for (i, item) in items.iter().enumerate() {
                if keep.contains(&i) {
                    if gap > 0 {
                        out.push(Value::String(format!(
                            "[... {gap} similar items left out ...]"
                        )));
                        gap = 0;
                    }
                    out.push(thin(item, depth + 1));
                } else {
                    gap += 1;
                }
            }
            if gap > 0 {
                out.push(Value::String(format!(
                    "[... {gap} similar items left out ...]"
                )));
            }
            Value::Array(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|i| thin(i, depth + 1)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, x)| (k.clone(), thin(x, depth + 1)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Which items of a long array stay: the first 3, the last 2, items that mention an error, and items with a number
/// field more than 2 standard deviations from that field's mean, or a text field whose value is rare (one in twenty).
fn chosen(items: &[Value]) -> std::collections::BTreeSet<usize> {
    let mut keep: std::collections::BTreeSet<usize> = (0..3.min(items.len())).collect();
    keep.extend(items.len().saturating_sub(2)..items.len());
    for (i, item) in items.iter().enumerate() {
        let s = item.to_string();
        if is_error_line(&s) {
            keep.insert(i);
        }
    }
    // Field statistics, over objects only.
    let mut fields: std::collections::BTreeMap<&str, Vec<(usize, &Value)>> = Default::default();
    for (i, item) in items.iter().enumerate() {
        if let Value::Object(m) = item {
            for (k, x) in m {
                fields.entry(k.as_str()).or_default().push((i, x));
            }
        }
    }
    for vals in fields.values() {
        let nums: Vec<(usize, f64)> = vals
            .iter()
            .filter_map(|(i, x)| x.as_f64().map(|n| (*i, n)))
            .collect();
        if nums.len() >= 8 {
            let mean = nums.iter().map(|(_, n)| n).sum::<f64>() / nums.len() as f64;
            let var = nums.iter().map(|(_, n)| (n - mean).powi(2)).sum::<f64>() / nums.len() as f64;
            let sd = var.sqrt();
            if sd > 0.0 {
                for (i, n) in &nums {
                    if (n - mean).abs() > 2.0 * sd {
                        keep.insert(*i);
                    }
                }
            }
        }
        let texts: Vec<(usize, &str)> = vals
            .iter()
            .filter_map(|(i, x)| x.as_str().map(|s| (*i, s)))
            .collect();
        if texts.len() >= 20 {
            let mut count: std::collections::HashMap<&str, usize> = Default::default();
            for (_, t) in &texts {
                *count.entry(t).or_default() += 1;
            }
            // A field where most values repeat (a status, a level): its rare values stand out.
            if count.len() * 4 <= texts.len() {
                for (i, t) in &texts {
                    if count[t] * 20 <= texts.len() {
                        keep.insert(*i);
                    }
                }
            }
        }
    }
    // Never more than 40 kept: the earliest of the rest win.
    while keep.len() > 40 {
        let Some(&last) = keep.iter().rev().nth(2) else {
            break;
        };
        keep.remove(&last);
    }
    keep
}

fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// The originals of compressed output, kept in the data folder for `jagnar_retrieve` (24 hours).
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Store {
            dir: data_dir.join("compress-store"),
        }
    }

    pub fn put(&self, id: &str, text: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let file = self.dir.join(format!("{id}.txt"));
        if !file.exists() {
            std::fs::write(file, text)?;
        }
        Ok(())
    }

    /// The original, or with `search` only its lines that hold it (case-insensitive), each with its line number.
    pub fn get(&self, id: &str, search: Option<&str>) -> Result<String, String> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("\"{id}\" is not a {RETRIEVE_TOOL} id."));
        }
        let text = std::fs::read_to_string(self.dir.join(format!("{id}.txt"))).map_err(|_| {
            format!("Nothing is kept under id \"{id}\" any more (originals are kept for a day).")
        })?;
        match search.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(text),
            Some(s) => {
                let want = s.to_lowercase();
                let hits: Vec<String> = text
                    .lines()
                    .enumerate()
                    .filter(|(_, l)| l.to_lowercase().contains(&want))
                    .map(|(n, l)| format!("{}: {l}", n + 1))
                    .collect();
                Ok(if hits.is_empty() {
                    format!("No line holds \"{s}\".")
                } else {
                    hits.join("\n")
                })
            }
        }
    }

    /// Removes originals older than a day.
    pub fn tidy(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > KEEP_SECS);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// The tool definition for `jagnar_retrieve` (OpenAI-style function), for Jagnar's own agent.
pub fn retrieve_tool_definition() -> Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": RETRIEVE_TOOL,
            "description": "Gets back the whole of a tool output that was shortened (the note at its end gives the id). With `search`, only the lines that hold that text, with their line numbers.",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "The id from the note."},
                    "search": {"type": "string", "description": "Optional: only lines holding this text."}
                },
                "required": ["id"]
            }
        }
    })
}

#[cfg(test)]
mod tests;
