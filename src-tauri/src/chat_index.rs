//! Step 8 (PLAN-JUDGE-CHAT): an index over an old chat and a way to read its turns.
//!
//! At a handover the whole old conversation stays in `session_events`. Built by code from those lines (no model call):
//! one entry per owner turn (the user's words in short, the files changed and read, the agent's last reply in short),
//! and the user's own words lifted word for word. The new session reads the exact turns it needs with the `chat_turns`
//! tool of Jagnar's MCP server. Turns are numbered across the whole handover chain (oldest session first, following
//! `continues_from`), so the index of a session and the reads from the session after it use the same numbers.
//!
//! Which owner words are lifted: all of them. The user's turns are the only place the user's instructions and
//! corrections come from, and telling an instruction from a plain request by meaning needs a model (word lists are
//! not used for the user's words). So every turn is lifted as written; only long pastes are cut, and short turns are
//! never cut, however long the chat.

use crate::store::Db;
use serde_json::Value;

/// The name of the read tool on Jagnar's MCP server.
pub const READ_TOOL: &str = "chat_turns";
/// The most characters of the index, the lifted words and one read.
pub const INDEX_MAX: usize = 24_000;
pub const LIFT_MAX: usize = 20_000;
pub const READ_MAX: usize = 24_000;
/// The most turns one read gives.
pub const READ_TURNS: usize = 30;

/// One owner turn of a chat: the user's words and what the agent did until the next turn.
#[derive(Clone, Debug, Default)]
pub struct Turn {
    /// From 1, across the whole handover chain.
    pub n: usize,
    pub session: String,
    pub owner: String,
    /// Files the agent wrote or edited, then the ones it only read (project-relative where possible).
    pub changed: Vec<String>,
    pub read: Vec<String>,
    /// The agent's last text in the turn.
    pub reply: String,
    lines: Vec<String>,
}

/// What a handover gets: the user's words lifted word for word, and the index (with how to read a turn).
#[derive(Clone, Debug, Default)]
pub struct ChatIndex {
    pub lifted: String,
    pub index: String,
    pub turns: usize,
}

/// The sessions of `id`'s chat up to and including `id`, oldest first.
fn chain(db: &Db, id: &str) -> Vec<String> {
    let mut out = vec![id.to_string()];
    let mut at = id.to_string();
    while let Ok(s) = crate::agent::get(db, &at) {
        match s.continues_from {
            Some(from) if !out.contains(&from) => {
                out.push(from.clone());
                at = from;
            }
            _ => break,
        }
    }
    out.reverse();
    out
}

fn session_lines(db: &Db, id: &str) -> Vec<String> {
    let conn = db.conn();
    let Ok(mut q) =
        conn.prepare("SELECT line FROM session_events WHERE session_id = ?1 ORDER BY seq")
    else {
        return Vec::new();
    };
    q.query_map([id], |r| r.get::<_, String>(0))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// The project folder of session `id`, to show paths inside it short.
fn root_of(db: &Db, id: &str) -> String {
    crate::agent::get(db, id)
        .ok()
        .and_then(|s| crate::projects::get(db, &s.project_id).ok())
        .map(|p| p.path)
        .unwrap_or_default()
}

fn short_path(root: &str, path: &str) -> String {
    let root = root.trim_end_matches(['/', '\\']);
    if !root.is_empty()
        && let Some(rest) = path.strip_prefix(root)
        && rest.starts_with(['/', '\\'])
    {
        return rest[1..].replace('\\', "/");
    }
    path.to_string()
}

/// The tools whose path argument is a file they change.
fn changes_files(tool: &str) -> bool {
    let t = tool.rsplit("__").next().unwrap_or(tool);
    matches!(t, "Edit" | "Write" | "MultiEdit" | "NotebookEdit")
}

fn tool_path(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|k| input[*k].as_str())
        .filter(|p| !p.trim().is_empty())
}

/// The owner turns of the chain ending at session `id` (inclusive). Lines before a session's first owner turn (the
/// resume message and the work answering it) belong to the turn before.
pub fn turns(db: &Db, id: &str) -> Vec<Turn> {
    let root = root_of(db, id);
    let mut out: Vec<Turn> = Vec::new();
    for session in chain(db, id) {
        for line in session_lines(db, &session) {
            if let Some(words) = crate::chat_handover::owner_words(&line) {
                out.push(Turn {
                    n: out.len() + 1,
                    session: session.clone(),
                    owner: words,
                    ..Default::default()
                });
                continue;
            }
            let Some(turn) = out.last_mut() else {
                continue;
            };
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["type"] == "assistant"
            {
                for c in v["message"]["content"].as_array().into_iter().flatten() {
                    if c["type"] == "text"
                        && let Some(t) = c["text"].as_str()
                        && !t.trim().is_empty()
                    {
                        turn.reply = t.to_string();
                    }
                    if c["type"] == "tool_use"
                        && let Some(p) = tool_path(&c["input"])
                    {
                        let p = short_path(&root, p);
                        let name = c["name"].as_str().unwrap_or("");
                        if changes_files(name) {
                            turn.read.retain(|r| *r != p);
                            if !turn.changed.contains(&p) {
                                turn.changed.push(p);
                            }
                        } else if !turn.changed.contains(&p) && !turn.read.contains(&p) {
                            turn.read.push(p);
                        }
                    }
                }
            }
            turn.lines.push(line);
        }
    }
    out
}

/// `text` on one line, cut to `n` characters.
fn short(text: &str, n: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        return one;
    }
    let cut: String = one.chars().take(n).collect();
    format!("{}…", cut.trim_end())
}

fn files(list: &[String], n: usize) -> String {
    let mut s = list.iter().take(n).cloned().collect::<Vec<_>>().join(", ");
    if list.len() > n {
        s.push_str(&format!(" (+{})", list.len() - n));
    }
    s
}

fn index_line(t: &Turn, words: usize, nfiles: usize, reply: bool) -> String {
    let mut line = format!("{}. {}", t.n, short(&t.owner, words));
    if !t.changed.is_empty() {
        line.push_str(&format!(" | changed: {}", files(&t.changed, nfiles)));
    }
    if !t.read.is_empty() && nfiles > 2 {
        line.push_str(&format!(" | read: {}", files(&t.read, nfiles)));
    }
    if reply && !t.reply.trim().is_empty() {
        line.push_str(&format!(" | reply: {}", short(&t.reply, words)));
    }
    line
}

fn index_text(turns: &[Turn]) -> String {
    let head = format!(
        "# Index of the earlier chat ({} turns)\n\nOne line per turn of the user's: what they said, the files changed \
         and read, the reply. Read a turn in full with the {READ_TOOL} tool (from, to: turn numbers).\n\n",
        turns.len()
    );
    let budget = INDEX_MAX.saturating_sub(head.chars().count() + 120);
    for (words, nfiles, reply) in [(120, 4, true), (60, 2, false)] {
        let body: Vec<String> = turns
            .iter()
            .map(|t| index_line(t, words, nfiles, reply))
            .collect();
        let body = body.join("\n");
        if body.chars().count() <= budget {
            return format!("{head}{body}");
        }
    }
    // Still too long: the newest turns that fit, and where the older ones are.
    let mut kept: Vec<String> = Vec::new();
    let mut size = 0;
    for t in turns.iter().rev() {
        let line = index_line(t, 60, 2, false);
        size += line.chars().count() + 1;
        if size > budget {
            break;
        }
        kept.push(line);
    }
    let older = turns.len() - kept.len();
    kept.reverse();
    format!(
        "{head}Turns 1-{older}: not listed here (too many); read them with {READ_TOOL}.\n{}",
        kept.join("\n")
    )
}

fn lifted_one(t: &Turn, cap: usize) -> String {
    let n = t.owner.chars().count();
    if n <= cap {
        return format!("Turn {}: {}", t.n, t.owner.trim());
    }
    let cut: String = t.owner.chars().take(cap).collect();
    format!(
        "Turn {}: {} … (cut: {} more characters; read turn {} for all)",
        t.n,
        cut.trim_end(),
        n - cap,
        t.n
    )
}

fn lifted_text(turns: &[Turn]) -> String {
    let head = "# The user's own words in the earlier chat, word for word (long pastes cut)\n\n";
    let budget = LIFT_MAX.saturating_sub(head.len() + 120);
    for cap in [2000, 800, 300] {
        let body = turns
            .iter()
            .map(|t| lifted_one(t, cap))
            .collect::<Vec<_>>()
            .join("\n\n");
        if body.chars().count() <= budget {
            return format!("{head}{body}");
        }
    }
    // Still too long: newest first, every turn that still fits (short ones get in even when long ones before do not).
    let mut kept: Vec<String> = Vec::new();
    let mut size = 0;
    for t in turns.iter().rev() {
        let one = lifted_one(t, 300);
        let n = one.chars().count() + 2;
        if size + n <= budget {
            size += n;
            kept.push(one);
        }
    }
    let left = turns.len() - kept.len();
    kept.reverse();
    format!(
        "{head}{}\n\n({left} older turns did not fit; they are in the index.)",
        kept.join("\n\n")
    )
}

/// The index of session `id`'s chat (the whole chain up to `id`), for the new session that takes it over.
pub fn index_of(db: &Db, id: &str) -> ChatIndex {
    let turns = turns(db, id);
    ChatIndex {
        lifted: lifted_text(&turns),
        index: index_text(&turns),
        turns: turns.len(),
    }
}

/// One line for a tool call: its name and its main argument.
fn tool_line(root: &str, c: &Value) -> String {
    let name = c["name"].as_str().unwrap_or("tool");
    let input = &c["input"];
    let arg = tool_path(input)
        .map(|p| short_path(root, p))
        .or_else(|| {
            ["command", "pattern", "query", "url", "description"]
                .iter()
                .find_map(|k| input[*k].as_str().map(str::to_string))
        })
        .unwrap_or_else(|| input.to_string());
    format!("- {name}: {}", short(&arg, 160))
}

fn result_text(c: &Value) -> String {
    match &c["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn cut(text: &str, n: usize) -> String {
    let len = text.chars().count();
    if len <= n {
        return text.trim().to_string();
    }
    let head: String = text.chars().take(n).collect();
    format!("{} … ({} more characters)", head.trim_end(), len - n)
}

fn turn_text(root: &str, t: &Turn) -> String {
    let mut out = vec![
        format!("## Turn {}\n", t.n),
        format!("User: {}", cut(&t.owner, 3000)),
    ];
    for line in &t.lines {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let parts = v["message"]["content"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for c in &parts {
            match (v["type"].as_str(), c["type"].as_str()) {
                (Some("assistant"), Some("text")) => {
                    let t = c["text"].as_str().unwrap_or("");
                    if !t.trim().is_empty() {
                        out.push(format!("Agent: {}", cut(t, 2000)));
                    }
                }
                (Some("assistant"), Some("tool_use")) => out.push(tool_line(root, c)),
                (Some("user"), Some("tool_result")) => {
                    let r = result_text(c);
                    if !r.trim().is_empty() {
                        out.push(format!("  -> {}", short(&r, 160)));
                    }
                }
                _ => {}
            }
        }
    }
    out.join("\n")
}

/// Turns `from`..=`to` of the chat session `id` continues from (its whole handover chain before it), for `chat_turns`.
pub fn read(db: &Db, id: &str, from: usize, to: usize) -> Result<String, String> {
    let Some(prev) = crate::agent::get(db, id)
        .map_err(|e| e.to_string())?
        .continues_from
    else {
        return Err(
            "This chat does not continue an earlier session, so it has no earlier turns.".into(),
        );
    };
    let turns = turns(db, &prev);
    let from = from.max(1);
    let to = to.max(from);
    if from > turns.len() {
        return Err(format!(
            "The earlier chat has {} turns; ask for turns 1 to {}.",
            turns.len(),
            turns.len()
        ));
    }
    let to = to.min(turns.len()).min(from + READ_TURNS - 1);
    let root = root_of(db, &prev);
    let mut out = String::new();
    let mut last = from - 1;
    for t in &turns[from - 1..to] {
        let text = turn_text(&root, t);
        if !out.is_empty() && out.chars().count() + text.chars().count() > READ_MAX {
            break;
        }
        let room = READ_MAX.saturating_sub(out.chars().count());
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&cut(&text, room));
        last = t.n;
    }
    if last < turns.len() {
        out.push_str(&format!(
            "\n\n(Shown up to turn {last} of {}; ask for {} onwards next when you need them.)",
            turns.len(),
            last + 1
        ));
    }
    Ok(out)
}
