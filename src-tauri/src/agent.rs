//! Agent sessions: runs Claude Code (`claude -p` with streamed JSON in and out) in a project folder, passes its
//! messages to the interface, asks the user before tools that need permission, and records tokens and cost.

use crate::projects::Project;
use crate::sink::Sink;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Jagnar's own agent (Milestone 24); sessions of the command-line agent are "claude-code".
pub const OWN_AGENT: &str = "jagnar";

/// Permission modes offered in the interface (a subset of what the agent supports; never "bypass all").
pub const MODES: [&str; 4] = ["default", "acceptEdits", "auto", "plan"];

/// Tools a lean session keeps (comma-separated, as `--tools` expects).
pub const LEAN_TOOLS: &str = "Read,Edit,Write,Bash,Glob,Grep";

/// Where the browser tools of a session note the page the agent is on (for the preview tab to follow).
pub fn browser_state_file(session_id: &str) -> Result<std::path::PathBuf, String> {
    let safe: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    Ok(crate::paths::data_dir()
        .join("browser")
        .join(format!("{safe}.json")))
}

/// Writes the MCP config for a session (Jagnar's code-index tools, its test browser, or both) and returns its path.
fn mcp_config(
    project: &Project,
    session_id: &str,
    index: bool,
    browser: bool,
) -> Result<std::path::PathBuf, String> {
    let exe = crate::data_location::current_exe().map_err(|e| e.to_string())?;
    let dir = crate::paths::data_dir().join("mcp");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Old configs (one per session) are removed after a week.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(7 * 86400));
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let file = dir.join(format!("{session_id}.json"));
    let state = browser_state_file(session_id)?;
    let db_file = crate::paths::data_dir().join("jagnar.db");
    let memory_db = db_file
        .is_file()
        .then(|| db_file.to_string_lossy().to_string());
    let config = mcp_config_json(
        &exe.to_string_lossy(),
        &project.path,
        index,
        browser
            .then(|| state.to_string_lossy().to_string())
            .as_deref(),
        memory_db.as_deref().map(|db| (db, project.id.as_str())),
    );
    let config = with_session_arg(&config, session_id);
    std::fs::write(&file, config).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Step 8 (PLAN-JUDGE-CHAT): Jagnar's own server, when it has the memory, is told its chat session (`--session`), so it
/// can offer `chat_turns`: the turns of the session the chat continues from.
pub fn with_session_arg(config: &str, session_id: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(config) else {
        return config.to_string();
    };
    if let Some(args) = v["mcpServers"]["jagnar"]["args"].as_array_mut()
        && args.iter().any(|a| a == "--memory")
    {
        args.extend([json!("--session"), json!(session_id)]);
    }
    v.to_string()
}

/// O3: the session's MCP config file with Jagnar's own server told where the kept originals are (`jagnar_retrieve`).
fn with_retrieve_env(file: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let mut v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let dir = crate::paths::data_dir().to_string_lossy().to_string();
    if let Some(server) = v["mcpServers"].get_mut("jagnar") {
        server["env"] = json!({ "JAGNAR_RETRIEVE_DIR": dir });
    }
    std::fs::write(file, v.to_string()).map_err(|e| e.to_string())?;
    Ok(file.to_path_buf())
}

/// In a server's args given to `start_with_servers`: the session's id (not known before the session is made).
pub const SESSION_ARG: &str = "{session}";

/// Adds more servers to a session's MCP config file, `SESSION_ARG` in their args replaced by the session's id.
fn with_servers(
    file: &std::path::Path,
    servers: &[(String, Value)],
    session_id: &str,
) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let mut v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    add_servers(&mut v, servers, session_id);
    std::fs::write(file, v.to_string()).map_err(|e| e.to_string())
}

fn add_servers(config: &mut Value, servers: &[(String, Value)], session_id: &str) {
    for (name, entry) in servers {
        let mut entry = entry.clone();
        if let Some(args) = entry["args"].as_array_mut() {
            for a in args.iter_mut() {
                if a.as_str() == Some(SESSION_ARG) {
                    *a = json!(session_id);
                }
            }
        }
        config["mcpServers"][name] = entry;
    }
}

/// The MCP config: the code-index tools and/or the test browser (with the file it notes the page in).
pub fn mcp_config_json(
    exe: &str,
    project_path: &str,
    index: bool,
    browser_state: Option<&str>,
    memory: Option<(&str, &str)>,
) -> String {
    let mut servers = serde_json::Map::new();
    if index {
        let mut args = vec![json!("--mcp"), json!(project_path)];
        // The user's memory for this project: search it, and suggest entries for the user to approve.
        if let Some((db, scope)) = memory {
            args.extend([json!("--memory"), json!(db), json!("--scope"), json!(scope)]);
        }
        servers.insert(
            "jagnar".into(),
            json!({"type": "stdio", "command": exe, "args": args}),
        );
    }
    if let Some(state) = browser_state {
        servers.insert(
            "jagnar-browser".into(),
            json!({"type": "stdio", "command": exe, "args": ["--mcp-browser", project_path, state]}),
        );
    }
    json!({"mcpServers": servers}).to_string()
}

/// Effort levels the agent accepts (`--effort`).
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Checks the address of a proxy the agent should talk to (for example a local context optimiser). Empty means the
/// agent's own setting is used.
pub fn check_base_url(url: &str) -> Result<Option<String>, String> {
    let url = url.trim();
    if url.is_empty() {
        return Ok(None);
    }
    let ok = (url.starts_with("http://") || url.starts_with("https://"))
        && url.len() <= 300
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if !ok {
        return Err(format!(
            "The agent address must start with http:// or https:// and have no spaces: {url}"
        ));
    }
    Ok(Some(url.to_string()))
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentInfo {
    pub available: bool,
    pub path: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Session {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub agent: String,
    pub model: String,
    pub mode: String,
    /// running, waiting (for the user's approval), idle (ready for the next message), stopped, failed or ended.
    pub status: String,
    pub agent_session_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_usd: f64,
    pub duration_ms: i64,
    pub created_at: i64,
    pub updated_at: i64,
    /// The session this one goes on from after a chat handover (24s); the chat shows them as one timeline.
    pub continues_from: Option<String>,
    /// This chat never hands over by itself (24s).
    pub handover_off: bool,
    /// The chat is starred (24s part 2): listed under Saved and not deleted while starred.
    pub saved: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AgentEvent {
    /// One JSON message from the agent, as received.
    Line {
        line: String,
    },
    /// The session record changed (status, tokens, cost).
    Session {
        session: Box<Session>,
    },
    /// Something the agent printed on its error stream.
    Error {
        text: String,
    },
    Exit {
        code: Option<i32>,
    },
    /// Where the chat's handover is (step 59): run by the master, shown by every app; null when none is under way.
    Handover {
        handover: Value,
    },
}

struct Running {
    stdin: ChildStdin,
    child: Child,
    project_id: String,
    /// Permission requests waiting for an answer: request id -> the request (tool name and the input to pass back).
    pending: Arc<Mutex<HashMap<String, Value>>>,
    channel: Arc<Mutex<Sink<AgentEvent>>>,
    /// "Stop this command, read my message now" was asked: the turn's end is no failure (24r).
    interrupted: Arc<AtomicBool>,
}

/// The note stored in front of the result of a turn the user interrupted: the steps still running show as stopped.
pub const INTERRUPTED_LINE: &str = r#"{"type":"jagnar_interrupted"}"#;

/// How long a "for a few minutes" approval lasts.
pub const GRANT_MINUTES: u64 = 10;

/// How many minutes a "minutes" answer allows: "minutes:15" → 15, "minutes" → the default; between 1 and 240.
fn grant_minutes(remember: &str) -> Option<u64> {
    let rest = remember.strip_prefix("minutes")?;
    let n = rest
        .strip_prefix(':')
        .and_then(|n| n.trim().parse::<u64>().ok());
    Some(n.unwrap_or(GRANT_MINUTES).clamp(1, 240))
}

/// Approvals the user gave once for more than one request: session id -> group -> until (None: the whole session).
type Grants = Arc<Mutex<HashMap<String, HashMap<String, Option<Instant>>>>>;

/// What one "allow without asking" covers: all file changes together, otherwise the tool itself.
pub fn grant_group(tool: &str) -> String {
    match tool {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "edits".into(),
        t => t.to_string(),
    }
}

/// Jagnar's own read-only tools (the code index and the memory search): they change nothing, so they never wait for an
/// answer. In plan mode (the check before a run) the agent asks for them despite `--allowedTools mcp__jagnar`, and the
/// check sat waiting for an Approve nobody was there to give (e2e1 drive, 2026-11-24).
pub fn own_read_only(tool: &str) -> bool {
    matches!(
        tool.strip_prefix("mcp__jagnar__"),
        Some(
            "project_map"
                | "find_symbol"
                | "outline"
                | "read_lines"
                | "search"
                | "memory_search"
                | "reminders_list"
                | "jagnar_help"
        )
    )
}

/// Sessions a plan run asks to read only (its judge, reviewers and planner): nobody is there to answer their
/// permission requests, so each one is answered at once (lanes plan step 12: the judge's `screen_look` sat waiting
/// for an answer, and the run with it, for over ten minutes).
type Readers = Arc<Mutex<HashSet<String>>>;

/// A run's read-only session's answer to a permission request (None: not such a session): Jagnar's own read-only
/// tools and a look at the screen go ahead, anything else is refused with why, never left waiting.
fn by_reader(
    readers: &Readers,
    session_id: &str,
    request_id: &str,
    request: &Value,
) -> Option<(String, String)> {
    if !readers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(session_id)
    {
        return None;
    }
    let tool = request["tool_name"].as_str().unwrap_or("");
    let allow = own_read_only(tool)
        || matches!(
            tool,
            "mcp__jagnar__screen_look" | "mcp__jagnar__screen_wait"
        );
    let line = if allow {
        allow_line(request_id, &request["input"])
    } else {
        deny_line(
            request_id,
            &format!(
                "This session only reads for the plan run: {tool} is not available here and nobody is there to \
                 allow it. Answer from what you can read."
            ),
        )
    };
    let note =
        json!({"type": "jagnar_permission", "request_id": request_id, "allow": allow, "auto": true,
                      "by": "read-only run session"})
        .to_string();
    Some((line, note))
}

/// The tool a plan-mode session calls to hand its plan over for approval.
pub const EXIT_PLAN_TOOL: &str = "ExitPlanMode";

/// A plan run's read-only session the owner talks to after its run turn: it has nothing to build, so its call to hand
/// a plan over for approval is answered at once and it answers in words (None: not such a session or request).
/// dirova 2026-12-17: the owner asked a reviewer's session to describe its findings and got an Approve card.
fn by_run_chat(
    db: &Db,
    session_id: &str,
    request_id: &str,
    request: &Value,
) -> Option<(String, String)> {
    if request["tool_name"].as_str() != Some(EXIT_PLAN_TOOL) || !run_reader(db, session_id) {
        return None;
    }
    let line = deny_line(
        request_id,
        "This conversation only reads: there is no plan to approve and nothing will be built here. Give the owner your \
         answer in plain words instead, in this reply.",
    );
    let note =
        json!({"type": "jagnar_permission", "request_id": request_id, "allow": false, "auto": true,
                      "by": "read-only run session"})
        .to_string();
    Some((line, note))
}

/// Whether the session was started by a plan run to read only (its judge, a reviewer, the planner).
pub fn run_reader(db: &Db, session_id: &str) -> bool {
    db.conn()
        .query_row(
            "SELECT run_reader FROM sessions WHERE id = ?1",
            params![session_id],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false)
}

/// Whether a permission request is covered by an earlier "allow without asking". Risky commands always ask.
fn granted(grants: &Grants, session_id: &str, request: &Value) -> bool {
    let tool = request["tool_name"].as_str().unwrap_or("");
    if own_read_only(tool) {
        return true;
    }
    // A question card needs the user's answers: an earlier "allow" never answers it blank.
    if tool == QUESTION_TOOL {
        return false;
    }
    let command = request["input"]["command"].as_str().unwrap_or("");
    if !command.is_empty() && crate::agent_tools::risky(command) {
        return false;
    }
    grants
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .and_then(|g| g.get(&grant_group(tool)))
        .is_some_and(|until| until.is_none_or(|t| Instant::now() < t))
}

/// PLAN-SELF 2: whether the user's grant for this chat covers a `machine_run` request's machine (still in time).
fn machine_granted(grants: &Grants, session_id: &str, request: &Value) -> bool {
    let Some(group) = machine_grant(
        request["tool_name"].as_str().unwrap_or(""),
        &request["input"],
    ) else {
        return false;
    };
    grants
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .and_then(|g| g.get(&group))
        .is_some_and(|until| until.is_none_or(|t| Instant::now() < t))
}

/// The agent's question tool: its card waits for the user's answers.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// The question tool's input with the user's answers put in (`answers`: question text -> answer).
fn answered_input(input: &Value, answers: &Value) -> Value {
    let mut out = if input.is_object() {
        input.clone()
    } else {
        json!({})
    };
    out["answers"] = if answers.is_object() {
        answers.clone()
    } else {
        json!({})
    };
    out
}

fn allow_line(request_id: &str, input: &Value) -> String {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id,
                     "response": {"behavior": "allow", "updatedInput": input}}
    })
    .to_string()
}

/// A standing approval, as the window shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub group: String,
    /// Seconds left; None while the session runs.
    pub seconds_left: Option<u64>,
}

/// The run rules a plan run's sessions are answered by (24y): session id -> policy.
type Policies = Arc<Mutex<HashMap<String, Arc<crate::run_rules::Policy>>>>;
/// What the run rules refused in a session since the runner last asked.
type Refused = Arc<Mutex<HashMap<String, Vec<crate::run_rules::Refusal>>>>;

/// What a chat's screen act does that the user is asked about, as the voice's screen jobs ask (an act's `why`); a
/// window close counts as "close" without one. Never covered by a standing approval. "sign_in" is not here: the
/// screen tool lets it go only as the press that completes a saved sign-in it typed on that very site. "access":
/// grants access, sends an invite, makes a key or password, changes account or security settings.
pub const SCREEN_ASKED: &[&str] = &[
    "send", "post", "add", "delete", "submit", "close", "sign_up", "access", "pay", "other",
];

/// The asked acts the user's "Allow for this job" covers for the rest of the job: routine ones. Deleting, reaching
/// other people (send, post), access and security, signing up and paying still ask every time.
const JOB_ROUTINE: &[&str] = &["add", "submit", "close", "other"];

/// Words in a question or a pressed part's name that keep an act asked even after "Allow for this job": it may
/// delete, reach other people, or give access.
const KEEP_ASKING: &[&str] = &[
    "delete",
    "remove",
    "wipe",
    "erase",
    "trash",
    "send",
    "post",
    "publish",
    "share",
    "invite",
    "invites",
    "invitation",
    "permission",
    "permissions",
    "grant",
    "access",
    "role",
    "roles",
    "key",
    "keys",
    "password",
    "passwords",
    "token",
    "secret",
    "security",
    "pay",
    "buy",
    "purchase",
];

/// Whether a text (an act's question, a pressed part's name) names something that is asked every time.
pub fn keeps_asking(text: &str) -> bool {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| KEEP_ASKING.contains(&w))
}

/// Whether the user's "Allow for this job" lets a `screen_act` call go without a question: every asked act in it is
/// a routine one and its question names nothing that is asked every time.
pub fn job_covers(input: &Value) -> bool {
    let acts: Vec<&Value> = match &input["acts"] {
        Value::Array(a) => a.iter().collect(),
        v if v.is_object() => vec![v],
        _ => vec![],
    };
    let asked: Vec<&Value> = acts.into_iter().filter(|a| screen_act_asked(a)).collect();
    !asked.is_empty()
        && !keeps_asking(input["say"].as_str().unwrap_or(""))
        && asked.iter().all(|a| {
            let why = a["why"].as_str().unwrap_or("").trim().to_lowercase();
            let why = if why.is_empty() {
                "close"
            } else {
                why.as_str()
            };
            JOB_ROUTINE.contains(&why) && !keeps_asking(a["say"].as_str().unwrap_or(""))
        })
}

/// The chat's relaxed risk filter (owner 2026-12-19: chat screen acts asked everything every time). Level 0, a
/// routine asked act (add, submit, close, other) whose question names nothing grave, goes ahead without a question;
/// a saved card is never routine.
pub fn routine_call(input: &Value) -> bool {
    job_covers(input) && !call_acts(input).iter().any(|a| a["act"] == "fill")
}

/// The asked acts asked once per job (level 1): after the user's Allow for one of these kinds, the same kind goes
/// ahead for the rest of the job.
const ONCE_PER_JOB: &[&str] = &["send", "post", "delete"];

/// Words in a question that keep an act asked every time (level 2): access, secrets, money.
const GRAVE_WORDS: &[&str] = &[
    "invite",
    "invites",
    "invitation",
    "permission",
    "permissions",
    "grant",
    "access",
    "role",
    "roles",
    "key",
    "keys",
    "password",
    "passwords",
    "token",
    "secret",
    "security",
    "pay",
    "buy",
    "purchase",
    "account",
];

fn grave_text(text: &str) -> bool {
    crate::screen_loop::grave_name(text)
        || text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| GRAVE_WORDS.contains(&w))
}

fn call_acts(input: &Value) -> Vec<&Value> {
    match &input["acts"] {
        Value::Array(a) => a.iter().collect(),
        v if v.is_object() => vec![v],
        _ => vec![],
    }
}

/// The level-1 kinds a `screen_act` call asks about (send, post, delete), when every asked act in it is one of
/// those and no question names anything grave; None for anything else.
pub fn once_kinds(input: &Value) -> Option<std::collections::BTreeSet<String>> {
    let acts = call_acts(input);
    let asked: Vec<&&Value> = acts.iter().filter(|a| screen_act_asked(a)).collect();
    if asked.is_empty() || grave_text(input["say"].as_str().unwrap_or("")) {
        return None;
    }
    let mut kinds = std::collections::BTreeSet::new();
    for a in asked {
        let why = a["why"].as_str().unwrap_or("").trim().to_lowercase();
        if a["act"] == "fill"
            || !ONCE_PER_JOB.contains(&why.as_str())
            || grave_text(a["say"].as_str().unwrap_or(""))
        {
            return None;
        }
        kinds.insert(why);
    }
    Some(kinds)
}

/// The screen tool a chat acts with.
pub const SCREEN_ACT_TOOL: &str = "mcp__jagnar__screen_act";

/// The tool that keeps a sign-in the user gave in a chat: always asked.
pub const SIGN_IN_SAVE_TOOL: &str = "mcp__jagnar__sign_in_save";

/// The tool that closes an app by name: asked every time, done only with the one-time approval for that app.
pub const APP_CLOSE_TOOL: &str = "mcp__jagnar__app_close";

/// The tools that are asked every time (no standing grant covers them; a command on a linked machine is covered only
/// by the user's "Allow for this session" for that one machine, see [`machine_grant`]).
pub const ALWAYS_ASKED: [&str; 6] = [
    SCREEN_ACT_TOOL,
    SIGN_IN_SAVE_TOOL,
    APP_CLOSE_TOOL,
    SCREEN_ADMIN_TOOL,
    MACHINE_RUN_TOOL,
    SETTINGS_SET_TOOL,
];

/// PLAN-SELF 3: the tool that changes one of Jagnar's settings. Asked every time, done only with the user's one-time
/// approval for that setting and that value; no grant covers it.
pub const SETTINGS_SET_TOOL: &str = "mcp__jagnar__settings_set";

/// PLAN-SELF 2: the tool that runs a shell command on one of the user's linked machines. Asked every time, done only
/// with the user's one-time approval for that machine and that command; the user's "Allow for this session" keeps a
/// grant for that machine in the chat (shown with the chat's other grants, ended by "Ask again").
pub const MACHINE_RUN_TOOL: &str = "mcp__jagnar__machine_run";

/// A linked machine as an approval or a grant names it.
fn machine_key(input: &Value) -> String {
    input["machine"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

/// The grant a `machine_run` call falls under: commands on its machine (None for another tool or no machine).
pub fn machine_grant(tool: &str, input: &Value) -> Option<String> {
    let machine = machine_key(input);
    (tool == MACHINE_RUN_TOOL && !machine.is_empty()).then(|| format!("commands on {machine}"))
}

/// The tool that lets a chat's screen tools reach windows run as administrator (Windows): asked every time.
pub const SCREEN_ADMIN_TOOL: &str = "mcp__jagnar__screen_admin";

/// What an approval of a tool's input covers: a screen act's acts, an app close's app.
pub fn approval_scope(tool: &str, input: &Value) -> Value {
    if tool == SCREEN_ADMIN_TOOL {
        json!({"admin": true})
    } else if tool == APP_CLOSE_TOOL {
        json!({"close_app": input["name"].as_str().unwrap_or("").trim().to_lowercase()})
    } else if tool == MACHINE_RUN_TOOL {
        json!({"machine_run": machine_key(input), "command": input["command"].as_str().unwrap_or("").trim()})
    } else if tool == SETTINGS_SET_TOOL {
        json!({"settings_set": input["key"].as_str().unwrap_or("").trim(), "value": input["value"]})
    } else {
        input["acts"].clone()
    }
}

/// How long the user's Allow for screen acts stays good for the call it was given to.
const SCREEN_APPROVAL_SECS: u64 = 600;

/// Whether a screen act is one the user is asked about.
pub fn screen_act_asked(act: &Value) -> bool {
    let why = act["why"].as_str().unwrap_or("").trim().to_lowercase();
    SCREEN_ASKED.contains(&why.as_str()) || (act["act"] == "window" && act["do"] == "close")
}

/// Whether a `screen_act` call holds an act the user is asked about.
fn screen_call_asked(input: &Value) -> bool {
    match &input["acts"] {
        Value::Array(a) => a.iter().any(screen_act_asked),
        v if v.is_object() => screen_act_asked(v),
        _ => false,
    }
}

/// How a chat's `screen_act` request is met: Some(true) it goes on (the user said yes in words for the job; plain
/// looks, clicks and typing), Some(false) the user is asked (a send, delete, close ...; nothing standing covers it),
/// None not a screen act or a plan run's (its run rules answer).
fn screen_request(request: &Value, run: bool) -> Option<bool> {
    if request["tool_name"] != SCREEN_ACT_TOOL || run {
        return None;
    }
    Some(!screen_call_asked(&request["input"]))
}

/// The tool a chat reads a taught skill's steps with; the skill it names is followed for the rest of that turn.
pub const SKILL_STEPS_TOOL: &str = "mcp__jagnar__skill_steps";

/// Whether every asked act of a `screen_act` call is one `skill` earned (a window close without a why counts as
/// "close"); a call with no asked act is not "earned".
fn earned_by(skill: &crate::skills::Skill, input: &Value) -> bool {
    let acts: Vec<&Value> = match &input["acts"] {
        Value::Array(a) => a.iter().collect(),
        v if v.is_object() => vec![v],
        _ => vec![],
    };
    let asked: Vec<&Value> = acts.into_iter().filter(|a| screen_act_asked(a)).collect();
    !asked.is_empty()
        && asked.iter().all(|a| {
            let why = a["why"].as_str().unwrap_or("").trim().to_lowercase();
            let why = if why.is_empty() {
                "close".to_string()
            } else {
                why
            };
            crate::skills::allows(skill, &why)
        })
}

/// The skill named in a message's `skill_steps` call, if it has one.
fn skill_named(msg: &Value) -> Option<String> {
    msg["message"]["content"]
        .as_array()?
        .iter()
        .rev()
        .find_map(|b| {
            (b["type"] == "tool_use" && b["name"] == SKILL_STEPS_TOOL)
                .then(|| b["input"]["name"].as_str().unwrap_or("").trim().to_string())
        })
}

/// Makes a one-time approval for exactly what a `screen_act` (or `app_close`) input does and answers the input
/// carrying its id (and, when a skill earned them, the skill's name, so the tool says it went ahead without asking).
fn approve_screen_acts(
    approvals: &ScreenApprovals,
    tool: &str,
    input: &Value,
    earned: Option<&str>,
) -> Value {
    let id = crate::llm::short_id();
    let mut input = input.clone();
    if let Some(o) = input.as_object_mut() {
        o.remove("job");
    }
    approvals
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.clone(), (approval_scope(tool, &input), Instant::now()));
    input["approved"] = json!(id);
    if let Some(name) = earned {
        input["earned"] = json!(name);
    }
    input
}

/// `approve_screen_acts` for a call the user's "Allow for this job" covers: marked, so the screen tool also checks
/// the names of the parts it presses and asks for those that delete, send or give access.
fn approve_for_job(approvals: &ScreenApprovals, input: &Value) -> Value {
    let mut input = approve_screen_acts(approvals, SCREEN_ACT_TOOL, input, None);
    input["job"] = json!(true);
    input
}

/// The chats whose user said "Allow for this job" to a screen act: routine asked acts go ahead until the turn ends
/// or the chat is stopped (never into the next job or another chat).
/// With each chat, the level-1 kinds (send, post, delete) the user allowed in this job.
type JobGrants = Arc<Mutex<HashMap<String, std::collections::BTreeSet<String>>>>;

/// The user's Allow for screen acts, by its one-time id: the acts allowed and when.
type ScreenApprovals = Arc<Mutex<HashMap<String, (Value, Instant)>>>;

/// A chat's agent process closes after this long idle; the next message opens it again.
pub const IDLE_CLOSE_SECS: i64 = 600;

/// Who else follows a session's events, by session id (PLAN-MOBILE step 10: a phone reading a chat while the window
/// runs it). They hear everything its sender hears, and also the messages and answers given elsewhere.
/// Each has the name it was given (the window's, to stop following a chat it leaves; "" for none).
type Watchers = Arc<Mutex<HashMap<String, Vec<(String, Sink<AgentEvent>)>>>>;

/// Hands an event to a session's watchers; one whose connection ended is dropped.
fn tell(watchers: &Watchers, session_id: &str, event: &AgentEvent) {
    tell_but(watchers, session_id, event, None);
}

/// `tell`, leaving out the watch named `but` (the window that sent a message shows it already).
fn tell_but(watchers: &Watchers, session_id: &str, event: &AgentEvent, but: Option<&str>) {
    let mut w = watchers.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = w.get_mut(session_id) {
        list.retain(|(n, s)| {
            (but.is_some_and(|b| !b.is_empty() && b == n)) || s.send(event.clone()).is_ok()
        });
        if list.is_empty() {
            w.remove(session_id);
        }
    }
}

/// Hands an event to whoever runs the turn and to the session's watchers.
fn emit(
    channel: &Mutex<Sink<AgentEvent>>,
    watchers: &Watchers,
    session_id: &str,
    event: AgentEvent,
) {
    tell(watchers, session_id, &event);
    let _ = channel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(event);
}

/// Notes how many background tasks a session's agent has running now: its `background_tasks_changed` event carries
/// every live one (the whole set, not a change), and an empty list when the last has ended.
fn note_background(background: &Arc<Mutex<HashMap<String, usize>>>, session_id: &str, msg: &Value) {
    let live = msg["tasks"].as_array().map_or(0, Vec::len);
    let mut all = background.lock().unwrap_or_else(|e| e.into_inner());
    if live > 0 {
        all.insert(session_id.to_string(), live);
    } else {
        all.remove(session_id);
    }
}

#[derive(Default, Clone)]
pub struct Agents {
    map: Arc<Mutex<HashMap<String, Running>>>,
    grants: Grants,
    policies: Policies,
    refused: Refused,
    watchers: Watchers,
    screen_approvals: ScreenApprovals,
    job_grants: JobGrants,
    /// Called (on its own thread) with a session's id each time one of its turns ends (step 59: the chat handover).
    turn_end: TurnEnd,
    /// How each session was last started (step 59: the handover writes into it, and starts its next, the same way).
    opts: Arc<Mutex<HashMap<String, StartOpts>>>,
    /// Sessions a plan run's turn follows right now: idle to the chat, but the turn may still wait for them (the
    /// agent's background command), so the idle closing leaves them alone (F28, Windows b8 2026-12-10).
    held: Arc<Mutex<HashSet<String>>>,
    /// How many background tasks (shell commands, watchers, background agents) each chat's agent has running, from its
    /// `background_tasks_changed` events: a chat whose turn ended but whose watcher still runs is not idle, so the
    /// idle closing leaves it alone (closing it ended the watcher and its notification never came).
    background: Arc<Mutex<HashMap<String, usize>>>,
    /// A plan run's read-only sessions: their permission requests are answered at once (`by_reader`).
    readers: Readers,
    /// Why a session's process is being ended ("stopped", "idle_close"), set before it is killed; its exit note reads
    /// it (none: it ended by itself).
    ending: Arc<Mutex<HashMap<String, &'static str>>>,
    /// Question cards still open, by request id (PLAN-CHAT-EXIT step 2).
    questions: Arc<Mutex<HashMap<String, crate::agent_exit::OpenQuestion>>>,
}

/// Called with a session's id and, in the middle of a turn, the model call's line (None: the turn ended).
type TurnEnd = Arc<Mutex<Option<Arc<dyn Fn(&str, Option<&str>) + Send + Sync>>>>;

/// How a session was started: what its next prompt from the master itself is sent with.
#[derive(Clone, Debug, Default)]
pub struct StartOpts {
    pub base_url: Option<String>,
    pub effort: Option<String>,
    pub index_tools: bool,
    pub browser_tools: bool,
    pub setup: Option<String>,
}

/// The answer to an open question card when the user wrote in the chat instead of answering it: the card is declined
/// and the agent reads the user's words as their reply, before anything else.
/// Takes an open question card out of a session's waiting requests (its request id); other requests stay.
fn take_open_question(pending: &Mutex<HashMap<String, Value>>) -> Option<String> {
    let mut p = pending.lock().unwrap_or_else(|e| e.into_inner());
    let rid = p
        .iter()
        .find(|(_, r)| r["tool_name"] == QUESTION_TOOL)
        .map(|(k, _)| k.clone());
    rid.filter(|k| p.remove(k).is_some())
}

fn typed_instead_line(request_id: &str, words: &str) -> String {
    deny_line(
        request_id,
        &format!(
            "The user did not answer this question card; they wrote this in the chat instead. Read it as their reply \
             and act on it before anything else (stop what you are doing if they ask you to):\n\n{words}"
        ),
    )
}

fn deny_line(request_id: &str, message: &str) -> String {
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id,
                     "response": {"behavior": "deny", "message": message}}
    })
    .to_string()
}

/// What a session's run rules say about one tool call (24y), None when the session has no rules (it is not in a plan
/// run's turn). A refusal is remembered for the runner, which sets the step aside with it named. In Auto a command
/// neither allowed nor forbidden is the agent's to judge: the hook (called before every tool) lets it be, while a
/// permission request for it (Claude Code itself was unsure, and nobody is there) is refused.
fn rule_verdict(
    policies: &Policies,
    refused: &Refused,
    session_id: &str,
    tool: &str,
    input: &Value,
    hook: bool,
) -> Option<crate::run_rules::Verdict> {
    use crate::run_rules::{Refusal, Unlisted, Verdict};
    let policy = policies
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned()?;
    let verdict = match (policy.decide(tool, input), policy.unlisted()) {
        (Verdict::Unlisted, Unlisted::Allow) => Verdict::Allow,
        (Verdict::Unlisted, Unlisted::AgentDecides) if hook => Verdict::Allow,
        (v, _) => v,
    };
    if verdict != Verdict::Allow {
        refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(session_id.to_string())
            .or_default()
            .push(Refusal {
                what: crate::run_rules::what(tool, input),
                never: match &verdict {
                    Verdict::Never(why) => why.clone(),
                    _ => String::new(),
                },
            });
    }
    Some(verdict)
}

/// The session's run stops only processes that belong to its project (see Policy::stops_only_own).
fn stops_only_own(policies: &Policies, session_id: &str, tool: &str, input: &Value) -> bool {
    policies
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .is_some_and(|p| p.stops_only_own(tool, input))
}

/// Runner v2: a step session under the v2 gate is answered by it alone (plan/v2/grants.rs): allowed goes ahead,
/// a refusal names the grant that is missing (or the never rule) and is remembered for the runner. None: not a v2
/// step session, the run rules answer as before.
fn v2_answer(
    refused: &Refused,
    session_id: &str,
    tool: &str,
    input: &Value,
    may_ask: bool,
) -> Option<(bool, String)> {
    let d = crate::plan::v2::grants::session_decide_with(session_id, tool, input, may_ask)?;
    let allow = d.allowed();
    if !allow {
        refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(session_id.to_string())
            .or_default()
            .push(crate::run_rules::Refusal {
                what: crate::run_rules::what(tool, input),
                never: d.message(),
            });
    }
    Some((allow, d.message()))
}

/// A run's answer to a permission request by its rules: the line to send the agent and the note to keep in the
/// session (shown in the step's chat as answered by the run rules). A refusal is remembered for the runner.
fn by_policy(
    policies: &Policies,
    refused: &Refused,
    session_id: &str,
    request_id: &str,
    request: &Value,
) -> Option<(String, String)> {
    by_policy_with(policies, refused, session_id, request_id, request, true)
}

/// As `by_policy`; `may_ask` false while the sessions' map is locked: the v2 gate then asks no model (a model
/// session needs that lock), it uses readings already made.
fn by_policy_with(
    policies: &Policies,
    refused: &Refused,
    session_id: &str,
    request_id: &str,
    request: &Value,
    may_ask: bool,
) -> Option<(String, String)> {
    let tool = request["tool_name"].as_str().unwrap_or("");
    let input = &request["input"];
    if let Some((allow, message)) = v2_answer(refused, session_id, tool, input, may_ask) {
        let line = if allow {
            allow_line(request_id, input)
        } else {
            deny_line(request_id, &message)
        };
        let note = json!({"type": "jagnar_permission", "request_id": request_id, "allow": allow, "auto": true,
                          "by": "runner gate"})
        .to_string();
        return Some((line, note));
    }
    let verdict = rule_verdict(policies, refused, session_id, tool, input, false)?;
    let allow = verdict == crate::run_rules::Verdict::Allow;
    let line = if allow {
        allow_line(request_id, input)
    } else {
        deny_line(request_id, &crate::run_rules::refusal_message(&verdict))
    };
    let note =
        json!({"type": "jagnar_permission", "request_id": request_id, "allow": allow, "auto": true,
                      "by": "run rules"})
        .to_string();
    Some((line, note))
}

/// The hook Claude Code calls before every tool (24y): registered when the session starts, so a run's rules hold
/// whatever the permission mode (in Auto, Claude Code approves most commands itself and never asks), and over the
/// user's own allow rules. Without rules, or when they allow the call, it says nothing and the usual permissions go
/// on (a request that comes is answered by the rules too). In Auto it holds only the never-lists.
const RULES_HOOK: &str = "jagnar-run-rules";

/// Claude Code's own limit on a command's output in characters (it cuts the middle of a longer one), as a plan run's
/// sessions get it: the same size as index-first reading's limit (`index_first::WHOLE_READ_LIMIT`, about 3k tokens).
pub const BASH_OUTPUT_CAP: usize = crate::plan::v2::index_first::WHOLE_READ_LIMIT;
/// The environment variable Claude Code reads that limit from.
pub const BASH_OUTPUT_CAP_VAR: &str = "BASH_MAX_OUTPUT_LENGTH";

/// The output cap in the `--settings` given on the command line (they rank above the user's own settings file, where
/// an env entry would otherwise win over the process environment).
fn with_output_cap(settings: &mut Value) {
    if !settings["env"].is_object() {
        settings["env"] = json!({});
    }
    settings["env"][BASH_OUTPUT_CAP_VAR] = json!(BASH_OUTPUT_CAP.to_string());
}

fn initialize_line() -> String {
    json!({"type": "control_request", "request_id": "jagnar-init", "request": {"subtype": "initialize",
        "hooks": {"PreToolUse": [{"matcher": null, "hookCallbackIds": [RULES_HOOK]}]}}})
    .to_string()
}

/// The answer to one hook call: the line to send, and for a refusal the note to keep (a refused card in the step's
/// chat, since no permission request came for it).
fn by_hook(
    policies: &Policies,
    refused: &Refused,
    session_id: &str,
    request_id: &str,
    request: &Value,
) -> (String, Option<String>) {
    let input = &request["input"];
    let tool = input["tool_name"].as_str().unwrap_or("");
    let tool_input = &input["tool_input"];
    // mk1: Jagnar's secrets file is on the never-list in every session and mode, with or without run rules.
    if request["callback_id"] == RULES_HOOK
        && input["hook_event_name"] == "PreToolUse"
        && crate::secrets::file_store::named_in(tool_input)
    {
        let output = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
            "permissionDecisionReason": crate::agent_tools::SECRETS_FILE_REFUSED}});
        let line = json!({"type": "control_response",
            "response": {"subtype": "success", "request_id": request_id, "response": output}})
        .to_string();
        let note = json!({"type": "jagnar_permission", "request_id": request_id, "allow": false, "auto": true,
            "by": "never-list", "tool": tool, "input": tool_input})
        .to_string();
        return (line, Some(note));
    }
    // PLAN-SLIM step 8: in a step session, a whole read of a big project source file is answered with its outline
    // (the refusal reason is what the agent reads); not a refusal of the run: nothing is kept for the runner.
    if request["callback_id"] == RULES_HOOK
        && input["hook_event_name"] == "PreToolUse"
        && let Some(outline) =
            crate::plan::v2::grants::session_index_first(session_id, tool, tool_input)
    {
        let output = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
            "permissionDecisionReason": outline}});
        let line = json!({"type": "control_response",
            "response": {"subtype": "success", "request_id": request_id, "response": output}})
        .to_string();
        return (line, None);
    }
    if request["callback_id"] == RULES_HOOK
        && input["hook_event_name"] == "PreToolUse"
        && let Some((allow, message)) = v2_answer(refused, session_id, tool, tool_input, true)
    {
        let decision = if allow { "allow" } else { "deny" };
        let output = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                "permissionDecision": decision, "permissionDecisionReason": message}});
        let line = json!({"type": "control_response",
                "response": {"subtype": "success", "request_id": request_id, "response": output}})
        .to_string();
        let note = (!allow).then(|| {
                json!({"type": "jagnar_permission", "request_id": request_id, "allow": false, "auto": true,
                    "by": "runner gate", "tool": tool, "input": tool_input})
                .to_string()
            });
        return (line, note);
    }
    let verdict =
        if request["callback_id"] == RULES_HOOK && input["hook_event_name"] == "PreToolUse" {
            rule_verdict(policies, refused, session_id, tool, tool_input, true)
        } else {
            None
        };
    let (output, note) = match verdict {
        Some(v) if v != crate::run_rules::Verdict::Allow => (
            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                "permissionDecisionReason": crate::run_rules::refusal_message(&v)}}),
            Some(
                json!({"type": "jagnar_permission", "request_id": request_id, "allow": false, "auto": true,
                    "by": "run rules", "tool": tool, "input": tool_input})
                .to_string(),
            ),
        ),
        // ST3b: a stop of the project's own process, checked by Jagnar, is not left to the agent's own judgement
        // (Claude Code refused `kill <pid>` of the step's demo server, and it stayed running).
        Some(_) if stops_only_own(policies, session_id, tool, tool_input) => (
            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow",
                "permissionDecisionReason": "Jagnar checked it: it stops a process this project started."}}),
            None,
        ),
        _ => (json!({}), None),
    };
    let line = json!({"type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": output}})
    .to_string();
    (line, note)
}

/// The `claude` program: on PATH, else where Claude Code's installers put it (z8: a master started over ssh, or as a
/// service, has a short PATH without the user's ~/.local/bin, though the user's own shell finds it).
pub fn find_claude() -> Option<std::path::PathBuf> {
    crate::terminal::find_on_path("claude").or_else(|| {
        let home = crate::agent_config::home_dir()?;
        claude_places(&home, cfg!(windows))
            .into_iter()
            .find(|p| p.is_file())
    })
}

/// Where Claude Code's installers put `claude` in a home folder: the native installer, then the older local install.
fn claude_places(home: &std::path::Path, windows: bool) -> Vec<std::path::PathBuf> {
    if windows {
        vec![home.join(".local").join("bin").join("claude.exe")]
    } else {
        vec![
            home.join(".local").join("bin").join("claude"),
            home.join(".claude").join("local").join("claude"),
        ]
    }
}

/// Why a run on `provider` cannot work on this machine: its program is not installed. Jagnar's own agent is
/// Jagnar itself, so it is never missing. Checked before a run starts, so a run never tries the models of an agent
/// that is not there.
pub fn missing(provider: &str) -> Option<String> {
    let paid = provider.is_empty() || provider == "claude-code";
    (paid && find_claude().is_none()).then(|| {
        "Claude Code (the `claude` command) is not on this machine, so the run did not start. Install Claude Code, \
         or choose another agent for the run (for example Jagnar agent with free models)."
            .to_string()
    })
}

pub fn info() -> AgentInfo {
    match find_claude() {
        None => AgentInfo {
            available: false,
            path: String::new(),
            version: String::new(),
        },
        Some(path) => {
            let mut cmd = Command::new(&path);
            cmd.arg("--version");
            no_window(&mut cmd);
            let version = cmd
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            AgentInfo {
                available: true,
                path: path.to_string_lossy().into(),
                version,
            }
        }
    }
}

pub(crate) fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn from_row(row: &Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        title: row.get("title")?,
        agent: row.get("agent")?,
        model: row.get("model")?,
        mode: row.get("mode")?,
        status: row.get("status")?,
        agent_session_id: row.get("agent_session_id")?,
        input_tokens: row.get("input_tokens")?,
        output_tokens: row.get("output_tokens")?,
        cache_read_tokens: row.get("cache_read_tokens")?,
        cost_usd: row.get("cost_usd")?,
        duration_ms: row.get("duration_ms")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        continues_from: row.get("continues_from")?,
        handover_off: row.get::<_, i64>("handover_off")? != 0,
        saved: row.get::<_, i64>("saved")? != 0,
    })
}

/// The newest session of `id`'s chat (step 58): the session a handover went on in, and the one after that, and so on;
/// `id` itself when no session goes on from it. A handed-over session is closed: every message for it goes here.
pub fn newest(db: &Db, id: &str) -> String {
    let conn = db.conn();
    let mut now = id.to_string();
    // A chain is short (one link per handover); the bound only guards against a loop in damaged data.
    for _ in 0..1000 {
        let next: Option<String> = conn
            .query_row(
                "SELECT id FROM sessions WHERE continues_from = ?1 AND id != ?1
                  ORDER BY created_at DESC, rowid DESC LIMIT 1",
                [&now],
                |r| r.get(0),
            )
            .ok();
        match next {
            Some(n) if n != id => now = n,
            _ => break,
        }
    }
    now
}

// Which app sent the prompt being started on this thread (step 58): window, phone, cli; kept in the chat's line.
thread_local! {
    static VIA: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Runs `f` with `via` named as the app that sent the prompt it starts.
pub fn with_via<R>(via: &str, f: impl FnOnce() -> R) -> R {
    let before = VIA.with(|v| std::mem::replace(&mut *v.borrow_mut(), via.trim().to_string()));
    let out = f();
    VIA.with(|v| *v.borrow_mut() = before);
    out
}

/// The app named as sending the prompt started on this thread now (empty when none said).
pub fn current_via() -> String {
    VIA.with(|v| v.borrow().clone())
}

// The chat handover's own writes (its request, the new session's first message, the held messages): never held.
thread_local! {
    static HANDING_OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` as the chat handover's own write, sent `via` the app named (a held message keeps the app that sent it).
pub fn as_handover<R>(via: &str, f: impl FnOnce() -> R) -> R {
    let before = HANDING_OVER.with(|h| h.replace(true));
    let out = with_via(via, f);
    HANDING_OVER.with(|h| h.set(before));
    out
}

/// Records that `id` goes on from `from` after a chat handover (24s). A star moves to the new session: the newest
/// session stands for the chat, and the older parts are deleted with it, so they keep no star of their own.
pub fn link(db: &Db, id: &str, from: &str) -> Result<(), String> {
    if id == from {
        return Err("A session cannot go on from itself.".into());
    }
    let conn = db.conn();
    conn.execute(
        "UPDATE sessions SET continues_from = ?2,
                saved = MAX(saved, COALESCE((SELECT saved FROM sessions WHERE id = ?2), 0))
          WHERE id = ?1",
        params![id, from],
    )
    .map_err(|e| e.to_string())?;
    conn.execute("UPDATE sessions SET saved = 0 WHERE id = ?1", [from])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Stars or unstars a chat (24s part 2).
pub fn set_saved(db: &Db, id: &str, saved: bool) -> Result<(), String> {
    let n = db
        .conn()
        .execute(
            "UPDATE sessions SET saved = ?2 WHERE id = ?1",
            params![id, saved as i64],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("This session no longer exists.".into());
    }
    Ok(())
}

/// Turns chat handover off (or on again) for one chat (24s).
pub fn set_handover_off(db: &Db, id: &str, off: bool) -> Result<(), String> {
    db.conn()
        .execute(
            "UPDATE sessions SET handover_off = ?2 WHERE id = ?1",
            params![id, off as i64],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get(db: &Db, id: &str) -> Result<Session, String> {
    db.conn()
        .query_row("SELECT * FROM sessions WHERE id = ?1", [id], from_row)
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "That session no longer exists.".to_string())
}

/// Whether a session can go on where it stopped (`--resume`): Jagnar still has it, its agent gave it an id, and the
/// agent still has its conversation (Jagnar's own agent's history file, or Claude Code's transcript in any project
/// folder of its config folder).
pub fn resumable(db: &Db, id: &str) -> bool {
    let Ok(s) = get(db, id) else {
        return false;
    };
    let Some(agent_id) = s.agent_session_id.filter(|a| !a.trim().is_empty()) else {
        return false;
    };
    if s.agent == OWN_AGENT {
        return crate::local_agent::history_file(&crate::paths::data_dir(), &agent_id).is_file();
    }
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| crate::agent_config::home_dir().map(|h| h.join(".claude")));
    claude_transcript_in(config.as_deref(), &agent_id)
}

/// Whether Claude Code's config folder has a transcript for this agent session id (`projects/<folder>/<id>.jsonl`).
fn claude_transcript_in(config: Option<&std::path::Path>, agent_id: &str) -> bool {
    let Some(projects) = config.map(|c| c.join("projects")) else {
        return false;
    };
    let file = format!("{agent_id}.jsonl");
    std::fs::read_dir(projects)
        .into_iter()
        .flatten()
        .flatten()
        .any(|d| d.path().join(&file).is_file())
}

pub fn list_sessions(db: &Db, project_id: &str) -> Result<Vec<Session>, String> {
    let conn = db.conn();
    let mut stmt = conn
        .prepare("SELECT * FROM sessions WHERE project_id = ?1 ORDER BY updated_at DESC LIMIT 200")
        .map_err(|e| e.to_string())?;

    stmt.query_map([project_id], from_row)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Whether any agent on this machine is working now (a Claude Code update waits for that).
pub fn any_working(db: &Db) -> bool {
    working_count(db) > 0
}

/// How many agent sessions on this machine are working now, chats and plan steps alike (a turn under way, or one
/// waiting for an answer). The machine switcher's working icon (24z3 step 4) shows it per machine.
pub fn working_count(db: &Db) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE status IN ('running', 'waiting')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
}

/// An agent session that changed a file (the project panel's Timeline, 15h).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTouch {
    pub session_id: String,
    pub title: String,
    pub agent: String,
    pub model: String,
    pub updated_at: i64,
    /// How many of the session's tool calls changed the file.
    pub edits: u32,
}

/// Tools that only look at a file (they are not changes).
fn reads_only(tool: &str) -> bool {
    let t = tool.to_ascii_lowercase();
    [
        "read", "grep", "glob", "search", "outline", "find", "list", "ls",
    ]
    .iter()
    .any(|r| {
        t == *r
            || t.starts_with(&format!("{r}_"))
            || t.ends_with(&format!("_{r}"))
            || t.contains("__read")
    })
}

/// Whether a path an agent used (absolute or relative, either slash) names the project file `rel`.
fn same_file(used: &str, rel: &str) -> bool {
    let used = used.replace('\\', "/");
    let rel = rel.trim_start_matches("./").replace('\\', "/");
    !rel.is_empty() && (used == rel || used.ends_with(&format!("/{rel}")))
}

/// The tool calls in one stored line that changed `rel`.
fn edits_in(line: &str, rel: &str) -> u32 {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return 0;
    };
    let Some(blocks) = v["message"]["content"].as_array() else {
        return 0;
    };
    blocks
        .iter()
        .filter(|b| b["type"] == "tool_use" && !reads_only(b["name"].as_str().unwrap_or("")))
        .filter(|b| {
            ["file_path", "path", "notebook_path"]
                .iter()
                .any(|k| b["input"][*k].as_str().is_some_and(|p| same_file(p, rel)))
        })
        .count() as u32
}

/// The agent sessions of a project that changed a file, newest first.
pub fn file_history(db: &Db, project_id: &str, rel: &str) -> Result<Vec<FileTouch>, String> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if name.is_empty() {
        return Ok(vec![]);
    }
    let conn = db.conn();
    let mut stmt = conn
        .prepare(
            "SELECT s.id, s.title, s.agent, s.model, s.updated_at, e.line
             FROM sessions s JOIN session_events e ON e.session_id = s.id
             WHERE s.project_id = ?1 AND e.line LIKE '%tool_use%' AND e.line LIKE ?2
             ORDER BY s.updated_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![project_id, format!("%{name}%")], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out: Vec<FileTouch> = Vec::new();
    for row in rows {
        let (id, title, agent, model, updated_at, line) = row.map_err(|e| e.to_string())?;
        let n = edits_in(&line, rel);
        if n == 0 {
            continue;
        }
        match out.iter_mut().find(|t| t.session_id == id) {
            Some(t) => t.edits += n,
            None => out.push(FileTouch {
                session_id: id,
                title,
                agent,
                model,
                updated_at,
                edits: n,
            }),
        }
        if out.len() >= 50 {
            break;
        }
    }
    Ok(out)
}

pub fn session_events(db: &Db, session_id: &str) -> Result<Vec<String>, String> {
    Ok(session_rows(db, session_id, 0, i64::MAX)?
        .into_iter()
        .map(|(line, _)| line)
        .collect())
}

/// A session's stored lines from line `offset` on, oldest first.
pub fn session_events_from(db: &Db, session_id: &str, offset: i64) -> Result<Vec<String>, String> {
    Ok(session_rows(db, session_id, offset, i64::MAX)?
        .into_iter()
        .map(|(line, _)| line)
        .collect())
}

/// Lines `offset..offset + limit` of a session, oldest first, each with the time it arrived. Lines stored before
/// pictures were kept as files (a chat of 24 MB, 23 of them screenshots) are changed once, here, the first time
/// they are read.
fn session_rows(
    db: &Db,
    session_id: &str,
    offset: i64,
    limit: i64,
) -> Result<Vec<(String, i64)>, String> {
    let rows: Vec<(i64, String, i64)> = {
        let conn = db.conn();
        let mut stmt = conn
            .prepare(
                "SELECT seq, line, at FROM session_events WHERE session_id = ?1 ORDER BY seq LIMIT ?2 OFFSET ?3",
            )
            .map_err(|e| e.to_string())?;
        stmt.query_map(params![session_id, limit, offset], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?
    };
    let dir = db.dir().map(|d| d.join("attachments"));
    Ok(rows
        .into_iter()
        .map(
            |(seq, line, at)| match dir.as_deref().and_then(|d| lift_pictures(d, &line)) {
                Some(small) => {
                    let _ = db.conn().execute(
                        "UPDATE session_events SET line = ?1 WHERE session_id = ?2 AND seq = ?3",
                        params![small, session_id, seq],
                    );
                    (small, at)
                }
                None => (line, at),
            },
        )
        .collect())
}

/// Lines a chat opens with, and each part loaded when scrolled up to (PLAN-LIVE-VIEW step 2).
pub const PAGE_LINES: usize = 300;

/// A part of a session's history (PLAN-LIVE-VIEW step 2): the `limit` lines before line `before` (0-based; the
/// newest lines when not given), or with `from` every line from there to the end, with their times.
/// `{lines, times, from, total}`: `from` is the first line's place, so lines before it are still to load while it is
/// above 0; `total` is how many lines the session has now. A part starts where an agent message starts (not between
/// a tool step and its answer), so it reads the same as in the whole chat.
pub fn session_page(
    db: &Db,
    session_id: &str,
    before: Option<usize>,
    limit: Option<usize>,
    from: Option<usize>,
) -> Result<Value, String> {
    let total: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM session_events WHERE session_id = ?1",
            [session_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let (start, end) = match from {
        Some(f) => ((f as i64).min(total), total),
        None => {
            let end = before.map_or(total, |b| (b as i64).min(total));
            let limit = limit.unwrap_or(PAGE_LINES).max(1) as i64;
            let start = (end - limit).max(0);
            (part_start(db, session_id, start, end)?, end)
        }
    };
    let (lines, times): (Vec<String>, Vec<i64>) = session_rows(db, session_id, start, end - start)?
        .into_iter()
        .unzip();
    Ok(json!({"lines": lines, "times": times, "from": start, "total": total}))
}

/// How far a part's start may move to start at an agent message.
const PART_START_REACH: i64 = 40;

/// The place near `at` (within [PART_START_REACH], earlier first, never at or past `end`) where an agent message
/// starts after a line that is not one: tool steps asked together come in one run of agent messages, their answers
/// after it, so no step there is cut from its answer. `at` itself when none is near (or at the chat's start).
fn part_start(db: &Db, session_id: &str, at: i64, end: i64) -> Result<i64, String> {
    if at == 0 {
        return Ok(0);
    }
    let low = (at - PART_START_REACH).max(1);
    let high = (at + PART_START_REACH).min(end - 1);
    if high < low {
        return Ok(at);
    }
    let kinds: Vec<String> = {
        let conn = db.conn();
        let mut stmt = conn
            .prepare(
                "SELECT line FROM session_events WHERE session_id = ?1 ORDER BY seq LIMIT ?2 OFFSET ?3",
            )
            .map_err(|e| e.to_string())?;
        stmt.query_map(params![session_id, high - low + 2, low - 1], |r| {
            r.get::<_, String>(0)
        })
        .map_err(|e| e.to_string())?
        .map(|l| {
            l.ok()
                .and_then(|l| serde_json::from_str::<Value>(&l).ok())
                .and_then(|v| v["type"].as_str().map(str::to_string))
                .unwrap_or_default()
        })
        .collect()
    };
    // kinds[k] is line low - 1 + k.
    let starts = |i: i64| {
        let k = (i - low + 1) as usize;
        kinds.get(k).is_some_and(|t| t == "assistant")
            && kinds.get(k - 1).is_some_and(|t| t != "assistant")
    };
    Ok((low..=at)
        .rev()
        .find(|&i| starts(i))
        .or_else(|| (at + 1..=high).find(|&i| starts(i)))
        .unwrap_or(at))
}

/// When each line of a session arrived (seconds since 1970; 0 for lines stored before times were kept), in the same
/// order as [session_events].
pub fn session_event_times(db: &Db, session_id: &str) -> Result<Vec<i64>, String> {
    let conn = db.conn();
    let mut stmt = conn
        .prepare("SELECT at FROM session_events WHERE session_id = ?1 ORDER BY seq")
        .map_err(|e| e.to_string())?;
    stmt.query_map([session_id], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// A picture a tool gave in a session (a screen look, a test browser's screenshot): its tool, when it came (seconds
/// since 1970, 0 when not kept) and the picture as a data address.
struct ToolPicture {
    tool: String,
    at: i64,
    data: String,
}

/// The pictures in a session's tool answers, oldest first (PLAN-MOBILE step 9: the phone lists them, then fetches
/// the one opened). Pictures the owner attached are not tool answers and are left out.
fn tool_pictures(db: &Db, session_id: &str) -> Result<Vec<ToolPicture>, String> {
    let lines = session_events(db, session_id)?;
    let times = session_event_times(db, session_id)?;
    let dir = db.dir().map(|d| d.join("attachments"));
    let mut names: HashMap<String, String> = HashMap::new();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(blocks) = e["message"]["content"].as_array() else {
            continue;
        };
        for b in blocks {
            match b["type"].as_str() {
                Some("tool_use") => {
                    if let (Some(id), Some(name)) = (b["id"].as_str(), b["name"].as_str()) {
                        // "mcp__jagnar-browser__browser_screenshot" → "browser_screenshot".
                        let short = name.rsplit("__").next().unwrap_or(name);
                        names.insert(id.to_string(), short.to_string());
                    }
                }
                Some("tool_result") => {
                    let Some(parts) = b["content"].as_array() else {
                        continue;
                    };
                    let tool = b["tool_use_id"]
                        .as_str()
                        .and_then(|id| names.get(id))
                        .cloned()
                        .unwrap_or_default();
                    for p in parts.iter().filter(|p| p["type"] == "image") {
                        // A picture kept as a file (PLAN-LIVE-VIEW step 1).
                        if let Some(file) = p["file"].as_str() {
                            if let Some(dir) = &dir
                                && let Ok(data) = crate::attachments::stored_image(dir, file)
                            {
                                out.push(ToolPicture {
                                    tool: tool.clone(),
                                    at: times.get(i).copied().unwrap_or(0),
                                    data,
                                });
                            }
                            continue;
                        }
                        let data = p["source"]["data"]
                            .as_str()
                            .or(p["data"].as_str())
                            .unwrap_or("");
                        let kind = p["source"]["media_type"]
                            .as_str()
                            .or(p["mimeType"].as_str())
                            .unwrap_or("image/png");
                        if data.is_empty()
                            || !matches!(
                                kind,
                                "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                            )
                        {
                            continue;
                        }
                        out.push(ToolPicture {
                            tool: tool.clone(),
                            at: times.get(i).copied().unwrap_or(0),
                            data: format!("data:{kind};base64,{data}"),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

/// The pictures of a session's tool answers without the pictures themselves: `[{n, tool, at}]`, oldest first.
pub fn session_pictures(db: &Db, session_id: &str) -> Result<Vec<Value>, String> {
    Ok(tool_pictures(db, session_id)?
        .into_iter()
        .enumerate()
        .map(|(n, p)| json!({"n": n, "tool": p.tool, "at": p.at}))
        .collect())
}

/// Picture `n` of [session_pictures], as a data address.
pub fn session_picture(db: &Db, session_id: &str, n: usize) -> Result<String, String> {
    tool_pictures(db, session_id)?
        .into_iter()
        .nth(n)
        .map(|p| p.data)
        .ok_or_else(|| "That picture is not in the session any more.".to_string())
}

pub fn rename(db: &Db, id: &str, title: &str) -> Result<(), String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("A session needs a title.".into());
    }
    let title: String = title.chars().take(120).collect();
    db.conn()
        .execute(
            "UPDATE sessions SET title = ?2 WHERE id = ?1",
            params![id, title],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Deletes a session. A starred chat is refused: unstar it first (24s part 2).
pub fn delete(db: &Db, id: &str) -> Result<(), String> {
    let conn = db.conn();
    let saved: i64 = conn
        .query_row("SELECT saved FROM sessions WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?
        .unwrap_or(0);
    if saved != 0 {
        return Err("This chat is starred. Unstar it first to delete it.".into());
    }
    conn.execute("DELETE FROM sessions WHERE id = ?1", [id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Session ids named anywhere in a plan run's record (its steps' tries keep `sessionId`).
fn plan_session_ids(v: &Value, out: &mut std::collections::HashSet<String>) {
    match v {
        Value::Object(map) => {
            for (k, x) in map {
                if k == "sessionId"
                    && let Value::String(s) = x
                {
                    out.insert(s.clone());
                } else {
                    plan_session_ids(x, out);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|x| plan_session_ids(x, out)),
        _ => {}
    }
}

/// Removed at once, the database file is compacted afterwards (VACUUM); fewer lines are not worth the rewrite.
const VACUUM_AFTER_EVENTS: i64 = 5_000;

/// Stored images no message uses any more (24n): sent images are kept in the data folder's `attachments` (see
/// `user_line`); once their chats are cleaned up or deleted, nothing shows them. Removes the image files that no
/// stored line names, and half-written `.part` files, when older than `min_age` (an image is stored just before
/// its line is written). Only plain stored-image names are touched. Gives back how many files were removed.
pub fn remove_unused_images(
    db: &Db,
    dir: &std::path::Path,
    min_age: Duration,
) -> Result<usize, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(0);
    };
    let mut used = std::collections::HashSet::new();
    {
        // The scan reads every stored line (hundreds of MB once chats hold screenshots): on a read-only connection of
        // its own, so the app's shared one stays free and loading chats and plans never waits behind it (Windows
        // 0.1.94: a project's chats took visible time after each window start). An in-memory database uses the shared one.
        let file = db
            .conn()
            .path()
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        let own = file.and_then(|f| {
            rusqlite::Connection::open_with_flags(f, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .ok()
        });
        let shared;
        let conn: &rusqlite::Connection = match &own {
            Some(c) => c,
            None => {
                shared = db.conn();
                &shared
            }
        };
        let mut stmt = conn
            .prepare("SELECT line FROM session_events WHERE line LIKE '%\"file\"%'")
            .map_err(|e| e.to_string())?;
        let lines = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for line in lines.flatten() {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                picture_files(&v, &mut used);
            }
        }
    }
    let stored = |name: &str| {
        let name = name.strip_suffix(".part").unwrap_or(name);
        name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && stem.chars().all(|c| c.is_ascii_hexdigit())
                && matches!(ext, "png" | "jpg" | "gif" | "webp")
        })
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !stored(&name) || used.contains(&name) {
            continue;
        }
        let old_enough = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= min_age);
        if old_enough
            && entry.file_type().is_ok_and(|t| t.is_file())
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

/// How old an unused stored image must be before it is removed.
pub const UNUSED_IMAGE_AGE: Duration = Duration::from_secs(3600);

/// Chat clean-up (24t): deletes chats not used for `days` days. A chat is its handover chain (`continues_from`),
/// judged by its newest session's last use and removed whole. Kept: starred chats, plan-step sessions, sessions
/// running, waiting or idle, and the chats in `keep` (open now). One transaction; events go with their sessions.
/// Gives back how many chats were removed.
pub fn clean_up_chats(db: &Db, days: i64, keep: &[String], at: i64) -> Result<usize, String> {
    if days <= 0 {
        return Ok(0);
    }
    let cutoff = at - days * 86_400;
    let mut conn = db.conn();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let rows: Vec<(String, Option<String>, String, i64, bool)> = {
        let mut stmt = tx
            .prepare("SELECT id, continues_from, status, updated_at, saved FROM sessions")
            .map_err(|e| e.to_string())?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, i64>(4)? != 0,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?
    };
    let mut plan = std::collections::HashSet::new();
    {
        let mut stmt = tx
            .prepare("SELECT data FROM plan_runs")
            .map_err(|e| e.to_string())?;
        let datas = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for d in datas.flatten() {
            if let Ok(v) = serde_json::from_str::<Value>(&d) {
                plan_session_ids(&v, &mut plan);
            }
        }
    }
    // Each session's chat is named by the oldest session of its chain (following continues_from back).
    let parent: HashMap<&str, &str> = rows
        .iter()
        .filter_map(|(id, from, ..)| from.as_deref().map(|f| (id.as_str(), f)))
        .collect();
    let exists: std::collections::HashSet<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    let root = |id: &str| -> String {
        let mut cur = id;
        // Bounded walk: a broken record that loops cannot hang the clean-up.
        for _ in 0..rows.len() {
            match parent.get(cur) {
                Some(p) if exists.contains(p) && *p != id => cur = p,
                _ => break,
            }
        }
        cur.to_string()
    };
    // Per chat: its sessions, its last use, and whether anything in it must stay.
    let mut chats: HashMap<String, (Vec<&str>, i64, bool)> = HashMap::new();
    for (id, _, status, updated, saved) in &rows {
        let stays = *saved
            || plan.contains(id)
            || matches!(status.as_str(), "running" | "waiting" | "idle")
            || keep.iter().any(|k| k == id);
        let chat = chats.entry(root(id)).or_insert((Vec::new(), 0, false));
        chat.0.push(id.as_str());
        chat.1 = chat.1.max(*updated);
        chat.2 |= stays;
    }
    let mut removed = 0;
    let mut events = 0i64;
    for (ids, last, stays) in chats.values() {
        if *stays || *last >= cutoff {
            continue;
        }
        for id in ids {
            events += tx
                .execute("DELETE FROM session_events WHERE session_id = ?1", [id])
                .map_err(|e| e.to_string())? as i64;
            tx.execute("DELETE FROM sessions WHERE id = ?1", [id])
                .map_err(|e| e.to_string())?;
        }
        removed += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    if events >= VACUUM_AFTER_EVENTS {
        let _ = conn.execute_batch("VACUUM");
    }
    Ok(removed)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Usage {
    pub cost_usd: f64,
    pub sessions: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

/// What all agent sessions cost since a moment (seconds since 1970), for the monthly budget.
pub fn usage_since(db: &Db, since: i64) -> Result<Usage, String> {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(cost_usd), 0), COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0)
             FROM sessions WHERE created_at >= ?1",
            [since],
            |r| {
                Ok(Usage {
                    cost_usd: r.get(0)?,
                    sessions: r.get(1)?,
                    input_tokens: r.get(2)?,
                    output_tokens: r.get(3)?,
                })
            },
        )
        .map_err(|e| e.to_string())
}

/// Sessions that were busy when the app closed cannot continue in the same process; they can be resumed.
pub fn mark_interrupted(db: &Db) {
    let _ = db.conn().execute(
        "UPDATE sessions SET status = 'ended' WHERE status IN ('running', 'waiting', 'idle')",
        [],
    );
}

pub(crate) fn set_status(db: &Db, id: &str, status: &str) {
    let _ = db.conn().execute(
        "UPDATE sessions SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, status, now()],
    );
}

/// A short title from the first message.
pub fn title_from(prompt: &str) -> String {
    let line = prompt
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("New session")
        .trim();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// What a `result` message adds to the session totals.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Totals {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub turn_cost_usd: f64,
    pub duration_ms: i64,
}

pub fn totals_from_result(msg: &Value, cost_so_far_in_process: f64) -> Totals {
    let usage = &msg["usage"];
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    let total_cost = msg["total_cost_usd"].as_f64().unwrap_or(0.0);
    Totals {
        input_tokens: n(&usage["input_tokens"]) + n(&usage["cache_creation_input_tokens"]),
        output_tokens: n(&usage["output_tokens"]),
        cache_read_tokens: n(&usage["cache_read_input_tokens"]),
        // The agent reports the cost of the whole process so far; keep only this turn's part.
        turn_cost_usd: (total_cost - cost_so_far_in_process).max(0.0),
        duration_ms: n(&msg["duration_ms"]),
    }
}

/// Adds a line to a session's history (agent output, or Jagnar's own notes of the user's messages and answers).
/// Pictures in the line (a screen look, a screenshot) are kept as files in the data folder and the line names them
/// (PLAN-LIVE-VIEW step 1); gives back the line as stored, to be sent on as it is.
pub fn append_event(db: &Db, session_id: &str, line: &str) -> String {
    let line = db
        .dir()
        .and_then(|dir| lift_pictures(&dir.join("attachments"), line))
        .unwrap_or_else(|| line.to_string());
    let _ = db.conn().execute(
        "INSERT INTO session_events (session_id, seq, line, at)
         SELECT ?1, COALESCE(MAX(seq), 0) + 1, ?2, ?3 FROM session_events WHERE session_id = ?1",
        params![session_id, line, crate::store::now()],
    );
    line
}

/// Lines shorter than this carry nothing worth taking out.
const PICTURE_LINE_MIN: usize = 4_000;

/// A line made small for keeping (PLAN-LIVE-VIEW step 1): its pictures are stored as files in `dir`, so every
/// `{"type": "image", ...}` with base64 data (the agent's `source` form, the MCP `data` + `mimeType` form, or Claude
/// Code's own `file.base64` copy of an image it read) becomes `{"type": "image", "file": "<hash>.png"}`; and the whole
/// file an edit was made in (`tool_use_result.originalFile`) and an MCP tool's answer given twice (`tool_use_result`
/// as a list) are left out; nothing shows them. None when nothing
/// changed (a picture that could not be stored stays as it is).
pub fn lift_pictures(dir: &std::path::Path, line: &str) -> Option<String> {
    if line.len() < PICTURE_LINE_MIN
        || !(line.contains("\"image\"")
            || line.contains("\"originalFile\"")
            || line.contains("\"tool_use_result\":["))
    {
        return None;
    }
    let mut v: Value = serde_json::from_str(line).ok()?;
    // An MCP tool's answer a second time, as the message already has it.
    let twice = v["tool_use_result"].is_array() && v["message"]["content"].is_array();
    let copy = match v.as_object_mut() {
        Some(m) if twice => m.remove("tool_use_result").is_some(),
        Some(m) => m
            .get_mut("tool_use_result")
            .and_then(Value::as_object_mut)
            .and_then(|r| r.remove("originalFile"))
            .is_some(),
        None => false,
    };
    (lift_in(dir, &mut v) | copy).then(|| v.to_string())
}

fn lift_in(dir: &std::path::Path, v: &mut Value) -> bool {
    match v {
        Value::Array(list) => list.iter_mut().fold(false, |n, x| lift_in(dir, x) | n),
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("image") {
                let data = map
                    .get("source")
                    .and_then(|s| s.get("data"))
                    .or_else(|| map.get("data"))
                    .or_else(|| map.get("file").and_then(|f| f.get("base64")))
                    .and_then(Value::as_str);
                let media = map
                    .get("source")
                    .and_then(|s| s.get("media_type"))
                    .or_else(|| map.get("mimeType"))
                    .or_else(|| map.get("file").and_then(|f| f.get("type")))
                    .and_then(Value::as_str)
                    .unwrap_or("image/png");
                let Some(data) = data else {
                    return false;
                };
                let picture = Attachment {
                    name: String::new(),
                    kind: "image".into(),
                    media_type: media.to_string(),
                    data: data.to_string(),
                };
                return match crate::attachments::store_image(dir, &picture) {
                    Some(file) => {
                        *v = json!({"type": "image", "file": file});
                        true
                    }
                    None => false,
                };
            }
            map.values_mut().fold(false, |n, x| lift_in(dir, x) | n)
        }
        _ => false,
    }
}

/// The stored picture files a line names: tool pictures (`{"type": "image", "file"}`) and sent images (`images`).
fn picture_files(v: &Value, out: &mut std::collections::HashSet<String>) {
    match v {
        Value::Array(list) => list.iter().for_each(|x| picture_files(x, out)),
        Value::Object(map) => {
            if let Some(Value::String(file)) = map.get("file")
                && (map.get("type").and_then(Value::as_str) == Some("image")
                    || map.contains_key("name"))
            {
                out.insert(file.clone());
            }
            map.values().for_each(|x| picture_files(x, out));
        }
        _ => {}
    }
}

/// The message the agent gets: notes Jagnar adds (a slice of the user's memory) before the user's own words. Only the
/// user's words are stored and shown as their message.
pub fn with_context(context: Option<&str>, prompt: &str) -> String {
    match context.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => format!("{c}\n\n---\n\n{prompt}"),
        None => prompt.to_string(),
    }
}

/// A file the user attached to a message: an image the agent sees, or a text file or web page it reads.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub name: String,
    /// "image", "text" or "page".
    pub kind: String,
    /// For images: image/png, image/jpeg, image/gif or image/webp.
    #[serde(default)]
    pub media_type: String,
    /// Images: base64. Text files and pages: the text.
    pub data: String,
}

/// The text of attached files and pages, as notes before the user's words (images go as images instead).
pub fn attached_text(files: &[Attachment]) -> Option<String> {
    let parts: Vec<String> = files
        .iter()
        .filter(|f| f.kind != "image")
        .map(|f| {
            let what = if f.kind == "page" {
                "Web page"
            } else {
                "Attached file"
            };
            format!("{what}: {}\n```\n{}\n```", f.name, f.data.trim_end())
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// The notes Jagnar adds (memory) and the text of attachments, together.
fn context_with(context: Option<&str>, files: &[Attachment]) -> Option<String> {
    let parts: Vec<String> = context
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(String::from)
        .into_iter()
        .chain(attached_text(files))
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// The header of a plan's private details in a request (plan/guidance.ts `privateBlock`): one "- " line each.
pub const PRIVATE_HEAD: &str = "Private details the owner gave earlier in this plan";
/// What a masked private detail reads as in the database and the chat.
const PRIVATE_MASK: &str = "(private: kept in the credential store)";

/// A request as stored: the plan's private details are masked. The model got them; the database keeps none.
pub fn mask_private(text: &str) -> String {
    let masked = format!("- {PRIVATE_MASK}");
    let mut out: Vec<&str> = Vec::new();
    let mut in_block = false;
    for line in text.split('\n') {
        if line.starts_with(PRIVATE_HEAD) {
            in_block = true;
            out.push(line);
        } else if in_block && line.starts_with("- ") {
            out.push(&masked);
        } else {
            in_block = false;
            out.push(line);
        }
    }
    out.join("\n")
}

/// The user's line as stored and shown: their words (private details masked), the names of what they attached, and
/// the images (kept in the data folder's `attachments`, so the conversation shows them again).
fn user_line(prompt: &str, files: &[Attachment]) -> String {
    let mut v = json!({"type": "jagnar_user", "text": mask_private(prompt)});
    // Which app sent it (step 58), when the app said so.
    let via = VIA.with(|v| v.borrow().clone());
    if !via.is_empty() {
        v["via"] = json!(via);
    }
    if !files.is_empty() {
        v["attachments"] = json!(files.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
        let dir = crate::paths::data_dir().join("attachments");
        let images: Vec<Value> = files
            .iter()
            .filter_map(|f| {
                crate::attachments::store_image(&dir, f)
                    .map(|file| json!({"name": f.name, "file": file}))
            })
            .collect();
        if !images.is_empty() {
            v["images"] = Value::Array(images);
        }
    }
    v.to_string()
}

fn user_message(text: &str, files: &[Attachment]) -> String {
    let images: Vec<Value> = files
        .iter()
        .filter(|f| f.kind == "image")
        .map(|f| json!({"type": "image", "source": {"type": "base64", "media_type": f.media_type, "data": f.data}}))
        .collect();
    let content = if images.is_empty() {
        json!(text)
    } else {
        let mut blocks = vec![json!({"type": "text", "text": text})];
        blocks.extend(images);
        Value::Array(blocks)
    };
    json!({
        "type": "user",
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
        "session_id": ""
    })
    .to_string()
}

fn send_line(stdin: &mut ChildStdin, line: &str) -> Result<(), String> {
    stdin
        .write_all(format!("{line}\n").as_bytes())
        .and_then(|_| stdin.flush())
        .map_err(|_| "The agent is no longer running.".to_string())
}

/// A permission request waits for the user; a question card is also kept among the open questions (when it waits
/// long, or its agent ends, the Inbox tells the owner once).
fn hold_question(
    pending: &Mutex<HashMap<String, Value>>,
    questions: &Mutex<HashMap<String, crate::agent_exit::OpenQuestion>>,
    session_id: &str,
    rid: &str,
    request: &Value,
) {
    pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(rid.to_string(), request.clone());
    if request["tool_name"] == QUESTION_TOOL {
        questions.lock().unwrap_or_else(|e| e.into_inner()).insert(
            rid.to_string(),
            crate::agent_exit::OpenQuestion {
                session: session_id.to_string(),
                text: crate::agent_exit::question_text(&request["input"]),
                questions: request["input"]["questions"].clone(),
                asked: now(),
                ended: false,
                told: false,
            },
        );
    }
}

/// A session's agent process ended: its status is set, a question card still open is kept as ended (answering it
/// starts the agent again), and a `jagnar_exit` note is stored with the time, exit code, how it ended and its last
/// error lines. Answers the exit code and the stored note.
#[allow(clippy::too_many_arguments)]
fn finish_process(
    map: &Mutex<HashMap<String, Running>>,
    ending: &Mutex<HashMap<String, &'static str>>,
    questions: &Mutex<HashMap<String, crate::agent_exit::OpenQuestion>>,
    pending: &Mutex<HashMap<String, Value>>,
    tail: &Mutex<VecDeque<String>>,
    db: &Db,
    session_id: &str,
    got_result: bool,
) -> (Option<i32>, String) {
    let running = map
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
    // Stopped or closed: `stop_for` took the process, and named why, under the same lock.
    let code = running
        .and_then(|mut r| r.child.wait().ok())
        .and_then(|s| s.code());
    let reason = ending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id)
        .unwrap_or("self");
    let current = get(db, session_id).map(|s| s.status).unwrap_or_default();
    if current != "stopped" {
        let failed = !got_result || matches!(code, Some(c) if c != 0);
        set_status(
            db,
            session_id,
            if failed && current != "idle" {
                "failed"
            } else {
                "ended"
            },
        );
    }
    let open: Vec<(String, Value)> = pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain()
        .filter(|(_, r)| r["tool_name"] == QUESTION_TOOL)
        .collect();
    let mut q = questions.lock().unwrap_or_else(|e| e.into_inner());
    for (rid, request) in open {
        q.entry(rid)
            .or_insert_with(|| crate::agent_exit::OpenQuestion {
                session: session_id.to_string(),
                text: crate::agent_exit::question_text(&request["input"]),
                questions: request["input"]["questions"].clone(),
                asked: now(),
                ended: false,
                told: false,
            })
            .ended = true;
    }
    drop(q);
    let stderr: Vec<String> = tail
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect();
    let line = append_event(
        db,
        session_id,
        &crate::agent_exit::exit_line(now(), code, reason, &stderr),
    );
    (code, line)
}

impl Agents {
    /// Starts a session, or sends the next message to one that is already running. `channel` None: the events keep
    /// going to whoever listens now (a phone that follows the chat with `watch` and only sends).
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        db: &Db,
        project: &Project,
        session_id: Option<&str>,
        prompt: &str,
        model: &str,
        mode: &str,
        base_url: Option<&str>,
        effort: Option<&str>,
        lean: bool,
        index_tools: bool,
        browser_tools: bool,
        context: Option<&str>,
        files: &[Attachment],
        kind: &str,
        setup: Option<&str>,
        policy: Option<Arc<crate::run_rules::Policy>>,
        channel: Option<Sink<AgentEvent>>,
        sender: Option<&str>,
    ) -> Result<Session, String> {
        self.start_with_servers(
            db,
            project,
            session_id,
            prompt,
            model,
            mode,
            base_url,
            effort,
            lean,
            index_tools,
            browser_tools,
            context,
            files,
            kind,
            setup,
            policy,
            channel,
            &[],
            sender,
        )
    }

    /// `start` with more MCP servers for the session (runner v2: the step's runner tools). An argument
    /// `SESSION_ARG` in a server's args becomes the session's id. Claude Code sessions only.
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_servers(
        &self,
        db: &Db,
        project: &Project,
        session_id: Option<&str>,
        prompt: &str,
        model: &str,
        mode: &str,
        base_url: Option<&str>,
        effort: Option<&str>,
        lean: bool,
        index_tools: bool,
        browser_tools: bool,
        context: Option<&str>,
        files: &[Attachment],
        kind: &str,
        setup: Option<&str>,
        policy: Option<Arc<crate::run_rules::Policy>>,
        channel: Option<Sink<AgentEvent>>,
        servers: &[(String, Value)],
        sender: Option<&str>,
    ) -> Result<Session, String> {
        // The owner writing to a chat that waits for a usage limit to reset ends the wait: their message goes instead.
        if let Some(id) = session_id
            && !HANDING_OVER.with(|h| h.get())
            && !prompt.trim().is_empty()
        {
            crate::chat_limit_wait::cancel(self, db, id, "owner");
        }
        // Step 59: while the chat hands over, a message for it (from any app) is held for the new session.
        if let Some(id) = session_id.map(|id| newest(db, id))
            && !HANDING_OVER.with(|h| h.get())
            && !prompt.trim().is_empty()
            && crate::chat_handover::hold(db, &id, prompt.trim())
        {
            if let Some(h) = crate::chat_handover::of_chat(db, &id) {
                tell(
                    &self.watchers,
                    &id,
                    &AgentEvent::Handover {
                        handover: crate::chat_handover::shown(&h),
                    },
                );
            }
            return get(db, &id);
        }
        let session = self.start_inner(
            db,
            project,
            session_id,
            prompt,
            model,
            mode,
            base_url,
            effort,
            lean,
            index_tools,
            browser_tools,
            context,
            files,
            kind,
            setup,
            policy,
            channel,
            servers,
            sender,
        )?;
        self.opts.lock().unwrap_or_else(|e| e.into_inner()).insert(
            session.id.clone(),
            StartOpts {
                base_url: base_url.map(str::to_string),
                effort: effort.map(str::to_string),
                index_tools,
                browser_tools,
                setup: setup.map(str::to_string),
            },
        );
        Ok(session)
    }

    /// How session `id` was last started here; after a restart, the agent's settings (no set-up: none is kept).
    pub fn opts_of(&self, db: &Db, id: &str, kind: &str) -> StartOpts {
        if let Some(o) = self.opts.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            return o.clone();
        }
        let all = crate::settings::get_all(db).unwrap_or_default();
        let a = all
            .get("agents")
            .and_then(|a| a.get(kind))
            .cloned()
            .unwrap_or(Value::Null);
        StartOpts {
            base_url: a["baseUrl"]
                .as_str()
                .filter(|u| !u.trim().is_empty())
                .map(str::to_string),
            effort: None,
            index_tools: a["indexTools"].as_bool().unwrap_or(true),
            browser_tools: a["browserTools"].as_bool().unwrap_or(true),
            setup: None,
        }
    }

    /// `f` is called with a session's id each time one of its turns ends (None), and with each model call's line that
    /// tells its context size while a turn goes on (Some).
    pub fn on_turn_end(&self, f: impl Fn(&str, Option<&str>) + Send + Sync + 'static) {
        *self.turn_end.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    /// Whether a plan run has worked in session `id` since this master started (its turns had run rules).
    pub fn ruled(&self, id: &str) -> bool {
        self.policies
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(id)
    }

    /// Tells everyone watching session `id`'s chat.
    pub fn tell_watchers(&self, id: &str, event: &AgentEvent) {
        tell(&self.watchers, id, event);
    }

    #[allow(clippy::too_many_arguments)]
    fn start_inner(
        &self,
        db: &Db,
        project: &Project,
        session_id: Option<&str>,
        prompt: &str,
        model: &str,
        mode: &str,
        base_url: Option<&str>,
        effort: Option<&str>,
        lean: bool,
        index_tools: bool,
        browser_tools: bool,
        context: Option<&str>,
        files: &[Attachment],
        kind: &str,
        setup: Option<&str>,
        policy: Option<Arc<crate::run_rules::Policy>>,
        channel: Option<Sink<AgentEvent>>,
        servers: &[(String, Value)],
        sender: Option<&str>,
    ) -> Result<Session, String> {
        let context = context_with(context, files);
        let context = context.as_deref();
        let own = kind == OWN_AGENT;
        if !own && kind != "claude-code" {
            return Err(format!("Unknown agent {kind}."));
        }
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err("Write a message first.".into());
        }
        let base_url = check_base_url(base_url.unwrap_or(""))?;
        // A proxy set for the agent (Headroom) must answer first; it may still be starting with Jagnar.
        if let Some(hp) = base_url.as_deref().and_then(crate::startup::host_port)
            && !crate::startup::wait_answers(&hp, 20)
        {
            return Err(format!(
                "The proxy at {hp} (for example Headroom) is not answering. Start it (Settings, Start-up), or clear the agent's address in Settings, Agents to go direct."
            ));
        }
        let effort = effort.map(str::trim).filter(|e| !e.is_empty());
        if let Some(e) = effort
            && !EFFORTS.contains(&e)
        {
            return Err(format!("Unknown effort level {e}."));
        }
        if !MODES.contains(&mode) {
            return Err(format!("Unknown permission mode {mode}."));
        }
        // A plan run's turn (24y): its rules answer from the start, before the agent's first tool call. Jagnar's own
        // agent then asks for every change (in Auto it would approve most of them itself, never asking the rules);
        // Claude Code's are held by the run-rules hook, whatever its mode. The session keeps the run's mode for the
        // window (s9: the chip said "Manual" in an Auto run).
        let shown_mode = mode;
        let mode = if own && policy.is_some() {
            "default"
        } else {
            mode
        };
        let rules_for = |id: &str| {
            if let Some(p) = &policy {
                self.policies
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.to_string(), p.clone());
            }
        };
        let model = model.trim();
        if model.is_empty() || model.len() > 160 || model.contains(char::is_whitespace) {
            return Err("Choose a model.".into());
        }
        // Step 58: a session a handover went on from is closed; a message for it (an app that missed the move)
        // goes to the newest session of its chat, never into the old one. The answer names that session.
        let newest_id = session_id.map(|id| newest(db, id));
        let session_id = newest_id.as_deref();

        // Follow-up message to a running session.
        if let Some(id) = session_id {
            rules_for(id);
            let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(running) = map.get_mut(id) {
                // A message while the agent is working joins the task (both agents take it in mid-turn).
                let during =
                    get(db, id).is_ok_and(|s| s.status == "running" || s.status == "waiting");
                // The events keep going to whoever runs the turn (a plan run waits for its step to finish there);
                // a message added mid-task only joins it. Between turns the new sender takes over.
                // A plan run's turn (its rules come with it) always takes the events over: the turn before it has
                // ended, so nobody else listens (a busy session left by the step before failed the next in 0 s).
                if let Some(channel) = channel
                    && (!during || policy.is_some())
                {
                    *running.channel.lock().unwrap_or_else(|e| e.into_inner()) = channel;
                }
                // The user chose another model or permission mode for this session: the running agent hears it first
                // (otherwise it keeps the ones it was started with). Never from a message sent while it works: that
                // only adds to the task, and must not switch, say, a plan run's Auto to the chat box's Manual.
                if !during && let Ok(s) = get(db, id) {
                    if s.model != model {
                        send_line(
                            &mut running.stdin,
                            &json!({"type": "control_request", "request_id": format!("jagnar-model-{}", crate::llm::short_id()),
                                "request": {"subtype": "set_model", "model": model}})
                            .to_string(),
                        )?;
                    }
                    if s.mode != shown_mode {
                        send_line(
                            &mut running.stdin,
                            &json!({"type": "control_request", "request_id": format!("jagnar-mode-{}", crate::llm::short_id()),
                                "request": {"subtype": "set_permission_mode", "mode": mode}})
                            .to_string(),
                        )?;
                    }
                    let _ = db.conn().execute(
                        "UPDATE sessions SET model = ?2, mode = ?3 WHERE id = ?1",
                        params![id, model, shown_mode],
                    );
                }
                // An open question card holds the agent, and Claude Code keeps typed messages queued until the card is
                // answered (dirova 2026-12-17: three "stop"s waited behind an open card while helpers worked on).
                // Words typed while a card is open answer it: the card is declined with the words, read at once.
                let open_question = if during {
                    take_open_question(&running.pending)
                } else {
                    None
                };
                if let Some(rid) = &open_question {
                    send_line(&mut running.stdin, &typed_instead_line(rid, prompt))?;
                    let note =
                        json!({"type": "jagnar_permission", "request_id": rid, "allow": false})
                            .to_string();
                    append_event(db, id, &note);
                    emit(
                        &running.channel,
                        &self.watchers,
                        id,
                        AgentEvent::Line { line: note },
                    );
                }
                // The words went with the card's answer; files still go as a message of their own.
                if open_question.is_none() || !files.is_empty() {
                    send_line(
                        &mut running.stdin,
                        &user_message(&with_context(context, prompt), files),
                    )?;
                }
                let mut line: Value =
                    serde_json::from_str(&user_line(prompt, files)).unwrap_or(Value::Null);
                if during {
                    line["during"] = json!(true);
                }
                append_event(db, id, &line.to_string());
                // Watchers see the message whoever sent it; the sender's own watch does not (it shows its own).
                tell_but(
                    &self.watchers,
                    id,
                    &AgentEvent::Line {
                        line: line.to_string(),
                    },
                    sender,
                );
                drop(map);
                set_status(db, id, "running");
                return get(db, id);
            }
        }

        // Jagnar's own agent: its models and providers (keys included) go in an environment variable.
        let own_setup = if own {
            let raw = setup.ok_or("Add a model first (Agents → Jagnar agent).")?;
            let parsed: crate::brain::Setup = serde_json::from_str(raw)
                .map_err(|e| format!("The model setup is not valid: {e}"))?;
            parsed.check()?;
            Some(raw.to_string())
        } else {
            None
        };
        let program = if own {
            crate::data_location::current_exe().map_err(|e| e.to_string())?
        } else {
            find_claude()
                .ok_or("Claude Code (the `claude` command) was not found on this machine.")?
        };
        let existing = match session_id {
            Some(id) => Some(get(db, id)?),
            None => None,
        };
        let session = match existing {
            Some(s) => {
                db.conn()
                    .execute(
                        "UPDATE sessions SET model = ?2, mode = ?3, status = 'running', updated_at = ?4 WHERE id = ?1",
                        params![s.id, model, shown_mode, now()],
                    )
                    .map_err(|e| e.to_string())?;
                get(db, &s.id)?
            }
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                db.conn()
                    .execute(
                        "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?7, ?4, ?5, 'running', ?6, ?6)",
                        params![id, project.id, title_from(prompt), model, shown_mode, now(), kind],
                    )
                    .map_err(|e| e.to_string())?;
                get(db, &id)?
            }
        };
        rules_for(&session.id);

        let mut cmd = Command::new(&program);
        cmd.current_dir(&project.path);
        // The project's secrets (a test database login...) as environment variables: every step and model has them,
        // and none of them sees the values in its text.
        cmd.envs(crate::secrets::env(&project.id));
        // Local test certificates (mkcert) are trusted by what the agent runs, as by the browser.
        cmd.envs(crate::local_trust::env());
        if let Some(raw) = &own_setup {
            cmd.args([
                "--agent",
                "--model",
                model,
                "--permission-mode",
                mode,
                "--data",
            ])
            .arg(crate::paths::data_dir())
            .env(crate::local_agent::SETUP_ENV, raw)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
            // O3: Jagnar's own agent compresses when the built-in compression is on (Free models or All models).
            let settings = crate::settings::get_all(db).unwrap_or_default();
            if !crate::compress::own_on(&settings) {
                cmd.args(["--compress", "off"]);
            }
            if let Some(agent_id) = &session.agent_session_id {
                cmd.args(["--resume", agent_id]);
            }
        } else {
            cmd.args([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--model",
                model,
                "--permission-mode",
                mode,
                "--permission-prompt-tool",
                "stdio",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Why the agent ends lands on its error stream, kept in the chat's exit note.
            .env(crate::agent_exit::EXIT_CAUSE_ENV, "1");
            if let Some(agent_id) = &session.agent_session_id {
                cmd.args(["--resume", agent_id]);
            }
            // A proxy chosen in Jagnar (for example Headroom) wins over the agent's own setting for this session.
            if let Some(e) = effort {
                cmd.args(["--effort", e]);
            }
            // Lean sessions (plan runs): no MCP servers and only the tools a step needs. This halves the start-up context
            // and keeps it identical from session to session, so later sessions read it from the cache.
            if lean {
                cmd.args(["--strict-mcp-config", "--tools", LEAN_TOOLS]);
            }
            // Jagnar introduces itself (24g): what it is and its plan format, so "make a plan" needs no search.
            if let Some(brief) = crate::brief::for_session(lean) {
                // A chat is told how to keep its context small (helpers for wide searches, long output to a file), and
                // with "Project index for chats" on, also to read index slices, not whole files.
                // It is also told that pictures it opens show in the chat (on the phone too), and how to make pictures
                // with a free image maker through the screen tools.
                let mut note = format!(
                    "{brief}\n\n{}\n\n{}\n\n{}\n\n{}",
                    crate::brief::KEEP_SMALL,
                    crate::brief::SHOW_PICTURES,
                    crate::brief::MAKE_PICTURES,
                    crate::brief::RULES_NEED_YES
                );
                if index_tools && crate::project_index::enabled(db) {
                    note = format!("{note}\n\n{}", crate::project_index::START_NOTE);
                }
                // PLAN-SELF 1: what this Jagnar is now (its machines, features, settings), built once at the start.
                if let Some(about) = crate::self_brief::live() {
                    note = format!("{note}\n\n{about}");
                }
                cmd.arg("--append-system-prompt")
                    .arg(crate::brief::as_arg(&note, &program));
            } else if lean {
                // A plan step has nobody to ask, so it saves no rules (only facts).
                cmd.arg("--append-system-prompt").arg(crate::brief::as_arg(
                    crate::brief::STEPS_SAVE_NO_RULES,
                    &program,
                ));
            }
            // O3 part 2: with Settings, Agents, Built-in compression on "All models", the session goes through Jagnar's
            // compression proxy to where it would have gone (the address set for it, else the one in Claude Code's own
            // settings, else Anthropic). A Headroom address is passed over: "All models" means instead of Headroom.
            let settings = crate::settings::get_all(db).unwrap_or_default();
            let proxied = (crate::compress::mode_of(&settings) == crate::compress::Mode::All)
                .then(|| {
                    let upstream = base_url
                        .clone()
                        .or_else(crate::claude_update::settings_base_url)
                        .filter(|u| !crate::compress::looks_like_headroom(u))
                        .unwrap_or_else(|| crate::compress_proxy::ANTHROPIC.to_string());
                    crate::compress_proxy::base_url(&crate::paths::data_dir(), &upstream)
                })
                .flatten();
            // Its `jagnar_retrieve` tool lives in Jagnar's own MCP server, so that server comes along.
            let index_tools = index_tools || proxied.is_some();
            // Jagnar's own tools: the code index (read-only) and the test browser (its own empty profile, nothing of the
            // user's), so they need no approval.
            if index_tools || browser_tools || !servers.is_empty() {
                let mut config = mcp_config(project, &session.id, index_tools, browser_tools)?;
                if proxied.is_some() {
                    config = with_retrieve_env(&config)?;
                }
                if !servers.is_empty() {
                    with_servers(&config, servers, &session.id)?;
                }
                cmd.arg("--mcp-config").arg(config);
                let mut allowed: Vec<String> = Vec::new();
                if index_tools {
                    allowed.push("mcp__jagnar".into());
                }
                if browser_tools {
                    allowed.push("mcp__jagnar-browser".into());
                }
                allowed.extend(servers.iter().map(|(name, _)| format!("mcp__{name}")));
                cmd.arg("--allowedTools").arg(allowed.join(","));
            }
            let mut flag_settings = json!({});
            // Copy-first: Claude Code's own Auto check is told that the copy (its folder, database and site) is the
            // run's test bed, or it refuses test accounts and site checks there and the run asks the owner instead.
            if let Some(scratch) = policy.as_ref().and_then(|p| p.scratch()) {
                let sources =
                    crate::claude_update::auto_mode_sources(std::path::Path::new(&project.path));
                flag_settings["autoMode"] = crate::claude_update::auto_mode_with(&sources, scratch);
            }
            if let Some(url) = proxied.as_ref().or(base_url.as_ref()) {
                cmd.env("ANTHROPIC_BASE_URL", url);
                // o3a (Windows drive): an ANTHROPIC_BASE_URL in Claude Code's own ~/.claude/settings.json (a Headroom
                // setup) wins over the environment, so the session went to Headroom anyway. Settings given on the
                // command line rank above the user's file.
                let mut env = json!({"ANTHROPIC_BASE_URL": url});
                // 24w tuning: a Headroom setup turns Claude Code's tool search off (Headroom defers tools itself). Past
                // Headroom nothing would defer them, so the session gets tool search back on (see
                // TOOL_SEARCH_PAST_HEADROOM for why "true" and not "auto").
                if proxied.is_some() && crate::claude_update::tool_search_off_for_headroom() {
                    env["ENABLE_TOOL_SEARCH"] =
                        json!(crate::claude_update::TOOL_SEARCH_PAST_HEADROOM);
                }
                flag_settings["env"] = env;
            }
            // A plan run's sessions: a command's output over the cap is cut by Claude Code itself (a whole log or a
            // huge grep stays in the session and is sent again on every later call).
            if policy.is_some() {
                cmd.env(BASH_OUTPUT_CAP_VAR, BASH_OUTPUT_CAP.to_string());
                with_output_cap(&mut flag_settings);
            }
            // The screen tool is never pre-allowed with the rest of Jagnar's tools: every call comes to Jagnar, which
            // lets plain acts go on and asks the user about a send, delete, close ... (an ask rule wins over allow).
            if index_tools {
                flag_settings["permissions"] = json!({"ask": ALWAYS_ASKED});
            }
            if flag_settings.as_object().is_some_and(|o| !o.is_empty()) {
                cmd.arg("--settings").arg(flag_settings.to_string());
            }
        }
        no_window(&mut cmd);
        // Its own process group, so stopping the session also stops what the agent started (MCP servers...).
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|e| {
            if own {
                format!("Jagnar's agent could not start: {e}")
            } else {
                format!("Claude Code could not start: {e}")
            }
        })?;
        // b10: on Windows everything the agent starts stays known as the run's own, also after the shell that started
        // it ended (a demo server started in the background), so the step may stop it.
        crate::own_process::adopt(&child);
        let mut stdin = child.stdin.take().ok_or("No input to the agent.")?;
        let stdout = child.stdout.take().ok_or("No output from the agent.")?;
        let stderr = child
            .stderr
            .take()
            .ok_or("No error output from the agent.")?;

        send_line(&mut stdin, &initialize_line())?;
        send_line(
            &mut stdin,
            &user_message(&with_context(context, prompt), files),
        )?;
        let first = user_line(prompt, files);
        append_event(db, &session.id, &first);
        tell_but(
            &self.watchers,
            &session.id,
            &AgentEvent::Line { line: first },
            sender,
        );

        let pending = Arc::new(Mutex::new(HashMap::new()));
        let channel = Arc::new(Mutex::new(
            channel.unwrap_or_else(|| Sink::new(|_: AgentEvent| true)),
        ));
        let interrupted = Arc::new(AtomicBool::new(false));
        self.map.lock().unwrap_or_else(|e| e.into_inner()).insert(
            session.id.clone(),
            Running {
                stdin,
                child,
                project_id: project.id.clone(),
                pending: pending.clone(),
                channel: channel.clone(),
                interrupted: interrupted.clone(),
            },
        );

        // Error stream: passed on as it comes; its last lines are kept for the exit note.
        let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::default();
        let (stderr_end, stderr_done) = std::sync::mpsc::channel::<()>();
        {
            let channel = channel.clone();
            let (watchers, id) = (self.watchers.clone(), session.id.clone());
            let tail = stderr_tail.clone();
            std::thread::spawn(move || {
                let _end = stderr_end;
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if !line.trim().is_empty() {
                        crate::agent_exit::keep_stderr(&tail, &line);
                        emit(&channel, &watchers, &id, AgentEvent::Error { text: line });
                    }
                }
            });
        }

        // Output: stored, interpreted for the session record, and passed on.
        let session_id = session.id.clone();
        let map = self.map.clone();
        let grants = self.grants.clone();
        let policies = self.policies.clone();
        let readers = self.readers.clone();
        let refused = self.refused.clone();
        let watchers = self.watchers.clone();
        let thread_db = db.clone();
        let screen_approvals = self.screen_approvals.clone();
        let job_grants = self.job_grants.clone();
        let turn_end = self.turn_end.clone();
        let background = self.background.clone();
        let ending = self.ending.clone();
        let questions = self.questions.clone();
        std::thread::spawn(move || {
            let db = &thread_db;
            // The skill this turn follows (its earned screen acts go ahead without a question); it ends with the turn.
            let mut skill: Option<String> = None;
            let mut cost_in_process = 0.0;
            let mut got_result = false;
            let send = |event: AgentEvent| emit(&channel, &watchers, &session_id, event);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let kind = msg["type"].as_str().unwrap_or("");
                let subtype = msg["subtype"].as_str().unwrap_or("");
                // Progress counters and rate-limit notices are not worth keeping.
                let noise = (kind == "system" && subtype == "thinking_tokens")
                    || kind == "rate_limit_event"
                    || (kind == "control_response"
                        && (msg["response"]["request_id"] == "jagnar-init"
                            || msg["response"]["request_id"]
                                .as_str()
                                .is_some_and(|r| r.starts_with("jagnar-interrupt"))));
                if noise {
                    continue;
                }
                if kind == "system" && subtype == "background_tasks_changed" {
                    note_background(&background, &session_id, &msg);
                }
                // The run-rules hook (24y), called before every tool: answered at once and not stored (it carries the
                // tool's whole input); a refusal is noted, so the step's chat shows the refused command.
                if kind == "control_request" && msg["request"]["subtype"] == "hook_callback" {
                    let rid = msg["request_id"].as_str().unwrap_or("");
                    let (answer, note) =
                        by_hook(&policies, &refused, &session_id, rid, &msg["request"]);
                    let sent = map
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_mut(&session_id)
                        .map(|r| send_line(&mut r.stdin, &answer));
                    if let (Some(Ok(())), Some(note)) = (sent, note) {
                        append_event(db, &session_id, &note);
                        send(AgentEvent::Line { line: note });
                    }
                    continue;
                }
                // Text as it is written: shown live, not stored (the whole message follows).
                if kind == "stream_event" {
                    send(AgentEvent::Line { line });
                    continue;
                }
                // The end of a turn the user interrupted: noted first, so its running steps read as stopped.
                let interrupted_turn =
                    kind == "result" && interrupted.swap(false, Ordering::SeqCst);
                if kind == "assistant"
                    && let Some(name) = skill_named(&msg)
                {
                    skill = Some(name);
                } else if kind == "result" {
                    skill = None;
                    // The job ended: its "Allow for this job" ends with it.
                    job_grants
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&session_id);
                }
                if interrupted_turn {
                    append_event(db, &session_id, INTERRUPTED_LINE);
                    send(AgentEvent::Line {
                        line: INTERRUPTED_LINE.to_string(),
                    });
                }
                let line = append_event(db, &session_id, &line);
                let mut changed = false;
                // (request, input to allow, allowed by the user's "Allow for this job")
                let mut auto: Option<(String, Value, bool)> = None;
                let mut ruled: Option<(String, String)> = None;
                match kind {
                    "system" if subtype == "init" => {
                        // A turn starts. After an ended turn that is a message sent while it worked, taken in only
                        // now: the session works again from here, not from its first answer (long thinking showed
                        // "Finished" for a minute or more).
                        if get(db, &session_id).is_ok_and(|s| s.status == "idle") {
                            set_status(db, &session_id, "running");
                            changed = true;
                        }
                        if let Some(agent_id) = msg["session_id"].as_str() {
                            let _ = db.conn().execute(
                                "UPDATE sessions SET agent_session_id = ?2 WHERE id = ?1",
                                params![session_id, agent_id],
                            );
                            changed = true;
                        }
                    }
                    "control_request" if msg["request"]["subtype"] == "can_use_tool" => {
                        if let Some(rid) = msg["request_id"].as_str() {
                            let run = policies
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .contains_key(&session_id);
                            let screen = screen_request(&msg["request"], run);
                            // A screen act the followed skill earned: no question.
                            let earned = (screen == Some(false))
                                .then_some(skill.as_deref())
                                .flatten()
                                .and_then(|n| crate::skills::find(db, n).ok().flatten())
                                .filter(|s| earned_by(s, &msg["request"]["input"]));
                            if screen == Some(true)
                                || (screen.is_none()
                                    && granted(&grants, &session_id, &msg["request"]))
                            {
                                auto =
                                    Some((rid.to_string(), msg["request"]["input"].clone(), false));
                            } else if !run && machine_granted(&grants, &session_id, &msg["request"])
                            {
                                // A command on a machine the user allowed for this chat: approved for this call.
                                let input = approve_screen_acts(
                                    &screen_approvals,
                                    MACHINE_RUN_TOOL,
                                    &msg["request"]["input"],
                                    None,
                                );
                                auto = Some((rid.to_string(), input, false));
                            } else if let Some(s) = earned {
                                let input = approve_screen_acts(
                                    &screen_approvals,
                                    SCREEN_ACT_TOOL,
                                    &msg["request"]["input"],
                                    Some(&s.name),
                                );
                                auto = Some((rid.to_string(), input, false));
                            } else if screen == Some(false)
                                && routine_call(&msg["request"]["input"])
                            {
                                // A routine act (level 0): no question; the tool still checks what it presses.
                                let input =
                                    approve_for_job(&screen_approvals, &msg["request"]["input"]);
                                auto = Some((rid.to_string(), input, true));
                            } else if let Some(kinds) = (screen == Some(false))
                                .then(|| once_kinds(&msg["request"]["input"]))
                                .flatten()
                                .filter(|k| {
                                    job_grants
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .get(&session_id)
                                        .is_some_and(|g| k.is_subset(g))
                                })
                            {
                                // A send, post or delete of a kind the user already allowed in this job (level 1).
                                let mut input =
                                    approve_for_job(&screen_approvals, &msg["request"]["input"]);
                                input["kinds"] = json!(kinds);
                                auto = Some((rid.to_string(), input, true));
                            } else if let Some(answer) =
                                by_policy(&policies, &refused, &session_id, rid, &msg["request"])
                            {
                                // A plan run's session: its run rules answer at once, nobody is asked (24y).
                                ruled = Some(answer);
                            } else if let Some(answer) =
                                by_reader(&readers, &session_id, rid, &msg["request"])
                            {
                                ruled = Some(answer);
                            } else if let Some(answer) =
                                by_run_chat(db, &session_id, rid, &msg["request"])
                            {
                                ruled = Some(answer);
                            } else {
                                hold_question(
                                    &pending,
                                    &questions,
                                    &session_id,
                                    rid,
                                    &msg["request"],
                                );
                                set_status(db, &session_id, "waiting");
                                changed = true;
                            }
                        }
                    }
                    "result" => {
                        got_result = true;
                        let t = totals_from_result(&msg, cost_in_process);
                        cost_in_process += t.turn_cost_usd;
                        let status =
                            if !interrupted_turn && msg["is_error"].as_bool().unwrap_or(false) {
                                "failed"
                            } else {
                                "idle"
                            };
                        let _ = db.conn().execute(
                            "UPDATE sessions SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3,
                             cache_read_tokens = cache_read_tokens + ?4, cost_usd = cost_usd + ?5,
                             duration_ms = duration_ms + ?6, status = ?7, updated_at = ?8 WHERE id = ?1",
                            params![
                                session_id,
                                t.input_tokens,
                                t.output_tokens,
                                t.cache_read_tokens,
                                t.turn_cost_usd,
                                t.duration_ms,
                                status,
                                now()
                            ],
                        );
                        changed = true;
                    }
                    "user" | "assistant" => {
                        // Once a permission was answered the agent carries on.
                        let waiting = get(db, &session_id)
                            .map(|s| s.status == "waiting")
                            .unwrap_or(false);
                        if waiting && pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
                            set_status(db, &session_id, "running");
                            changed = true;
                        }
                        // A message sent while it worked starts the next turn by itself (after an interrupt too).
                        if kind == "assistant"
                            && get(db, &session_id).is_ok_and(|s| s.status == "idle")
                        {
                            set_status(db, &session_id, "running");
                            changed = true;
                        }
                    }
                    _ => {}
                }
                let line_for_hook = if kind == "assistant" {
                    line.clone()
                } else {
                    String::new()
                };
                send(AgentEvent::Line { line });
                if let Some((answer, note)) = ruled.take() {
                    let sent = map
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_mut(&session_id)
                        .map(|r| send_line(&mut r.stdin, &answer));
                    if matches!(sent, Some(Ok(()))) {
                        append_event(db, &session_id, &note);
                        send(AgentEvent::Line { line: note });
                    }
                }
                // Allowed earlier for the session or a few minutes: answered at once, shown as approved.
                if let Some((rid, input, job)) = auto {
                    let sent = map
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_mut(&session_id)
                        .map(|r| send_line(&mut r.stdin, &allow_line(&rid, &input)));
                    if matches!(sent, Some(Ok(()))) {
                        let mut note = json!({"type": "jagnar_permission", "request_id": rid, "allow": true, "auto": true});
                        if job {
                            note["job"] = json!(true);
                        }
                        let note = note.to_string();
                        append_event(db, &session_id, &note);
                        send(AgentEvent::Line { line: note });
                    }
                }
                if changed && let Ok(s) = get(db, &session_id) {
                    send(AgentEvent::Session {
                        session: Box::new(s),
                    });
                }
                // Step 59: a turn ended; the master looks at the chat's handover. A model call's size is looked at
                // too, so one long turn hands over in its middle.
                if kind == "result"
                    && let Some(f) = turn_end.lock().unwrap_or_else(|e| e.into_inner()).clone()
                {
                    let id = session_id.clone();
                    std::thread::spawn(move || f(&id, None));
                } else if kind == "assistant"
                    && line_for_hook.contains("\"usage\"")
                    && let Some(f) = turn_end.lock().unwrap_or_else(|e| e.into_inner()).clone()
                {
                    let id = session_id.clone();
                    let l = line_for_hook.clone();
                    std::thread::spawn(move || f(&id, Some(&l)));
                }
            }
            // The process ended, and with it any "Allow for this job" and its background tasks.
            job_grants
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&session_id);
            background
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&session_id);
            // Its last error lines (the exit cause comes last) are read before the note is written.
            let _ = stderr_done.recv_timeout(Duration::from_secs(2));
            let (code, exit_note) = finish_process(
                &map,
                &ending,
                &questions,
                &pending,
                &stderr_tail,
                db,
                &session_id,
                got_result,
            );
            send(AgentEvent::Line { line: exit_note });
            if let Ok(s) = get(db, &session_id) {
                send(AgentEvent::Session {
                    session: Box::new(s),
                });
            }
            send(AgentEvent::Exit { code });
        });

        get(db, &session.id)
    }

    /// Answers an agent's question card (its `AskUserQuestion` tool): the tool runs with the user's answers, one per
    /// question (a picked option, several, or the user's own words), keyed by the question's text.
    /// The answers are kept in the chat's record, so every device shows the card answered and with what.
    pub fn answer(
        &self,
        db: &Db,
        session_id: &str,
        request_id: &str,
        answers: &Value,
    ) -> Result<(), String> {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let running = map
            .get_mut(session_id)
            .ok_or("The session is no longer running.")?;
        let request = running
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(request_id)
            .ok_or("That request was already answered.")?;
        send_line(
            &mut running.stdin,
            &allow_line(request_id, &answered_input(&request["input"], answers)),
        )?;
        let note = json!({"type": "jagnar_permission", "request_id": request_id, "allow": true, "answers": answers})
            .to_string();
        append_event(db, session_id, &note);
        tell(&self.watchers, session_id, &AgentEvent::Line { line: note });
        Ok(())
    }

    /// Whether the session's running agent waits for request `request_id`.
    fn waits_for(&self, session_id: &str, request_id: &str) -> bool {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .is_some_and(|r| {
                r.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(request_id)
            })
    }

    /// `answer`, also for a question card whose agent ended before it was answered: `resume` starts the session's
    /// agent again (it resumes its session) with a first message that names the question and gives the answers.
    pub fn answer_or_resume(
        &self,
        db: &Db,
        session_id: &str,
        request_id: &str,
        answers: &Value,
        resume: impl FnOnce(&str) -> Result<Session, String>,
    ) -> Result<(), String> {
        if self.waits_for(session_id, request_id) {
            return self.answer(db, session_id, request_id, answers);
        }
        let lines = session_events(db, session_id)?;
        let Some(request) = crate::agent_exit::ended_question(&lines, request_id) else {
            return self.answer(db, session_id, request_id, answers);
        };
        resume(&crate::agent_exit::answer_after_exit(&request, answers))?;
        self.questions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(request_id);
        let note = json!({"type": "jagnar_permission", "request_id": request_id, "allow": true, "answers": answers})
            .to_string();
        append_event(db, session_id, &note);
        tell(&self.watchers, session_id, &AgentEvent::Line { line: note });
        Ok(())
    }

    /// "Not now" on a question card whose agent ended: only noted (nothing waits for it). False when it is no such card.
    fn decline_ended(&self, db: &Db, session_id: &str, request_id: &str) -> bool {
        if self.waits_for(session_id, request_id)
            || !session_events(db, session_id)
                .is_ok_and(|lines| crate::agent_exit::ended_question(&lines, request_id).is_some())
        {
            return false;
        }
        self.questions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(request_id);
        let note = json!({"type": "jagnar_permission", "request_id": request_id, "allow": false})
            .to_string();
        append_event(db, session_id, &note);
        tell(&self.watchers, session_id, &AgentEvent::Line { line: note });
        true
    }

    /// Question cards to tell the owner about now, each once: unanswered for `QUESTION_TELL_SECS`, or their agent
    /// ended. Cards answered meanwhile are forgotten.
    pub fn questions_to_tell(&self, at: i64) -> Vec<crate::agent_exit::WaitingQuestion> {
        let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let mut q = self.questions.lock().unwrap_or_else(|e| e.into_inner());
        q.retain(|rid, o| {
            o.ended
                || map.get(&o.session).is_some_and(|r| {
                    r.pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains_key(rid)
                })
        });
        let mut out = Vec::new();
        for (rid, o) in q.iter_mut() {
            if !o.told && (o.ended || at - o.asked >= crate::agent_exit::QUESTION_TELL_SECS) {
                o.told = true;
                out.push(crate::agent_exit::WaitingQuestion {
                    session_id: o.session.clone(),
                    request_id: rid.clone(),
                    text: o.text.clone(),
                    questions: o.questions.clone(),
                    ended: o.ended,
                });
            }
        }
        out
    }

    /// Tests elsewhere: session `session_id` runs a process (a long sleep) whose question card `request_id` waits.
    #[cfg(test)]
    pub(crate) fn hold_question_for_test(
        &self,
        session_id: &str,
        request_id: &str,
        request: &Value,
    ) {
        let mut child = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        }
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
        let stdin = child.stdin.take().unwrap();
        let r = Running {
            stdin,
            child,
            project_id: "p".into(),
            pending: Arc::default(),
            channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
            interrupted: Arc::default(),
        };
        hold_question(&r.pending, &self.questions, session_id, request_id, request);
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.to_string(), r);
    }

    /// Writes `prompt` to session `id`, starting its agent again as it was last started when it is not running.
    pub fn resume(&self, db: &Db, id: &str, prompt: &str, via: &str) -> Result<Session, String> {
        let s = get(db, id)?;
        let project = crate::projects::get(db, &s.project_id)?;
        let o = self.opts_of(db, id, &s.agent);
        with_via(via, || {
            self.start(
                db,
                &project,
                Some(id),
                prompt,
                &s.model,
                &s.mode,
                o.base_url.as_deref(),
                o.effort.as_deref(),
                false,
                o.index_tools,
                o.browser_tools,
                None,
                &[],
                &s.agent,
                o.setup.as_deref(),
                None,
                None,
                None,
            )
        })
    }

    /// Answers a permission request. Allowing passes the tool's input back unchanged.
    pub fn respond(
        &self,
        db: &Db,
        session_id: &str,
        request_id: &str,
        allow: bool,
        remember: &str,
    ) -> Result<(), String> {
        if !allow && self.decline_ended(db, session_id, request_id) {
            return Ok(());
        }
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let running = map
            .get_mut(session_id)
            .ok_or("The session is no longer running.")?;
        let mut pending = running.pending.lock().unwrap_or_else(|e| e.into_inner());
        // A question card is answered with its answers (`answer`); a plain allow would run the question tool with
        // none and the agent would go on guessing (an older phone showed questions as Allow/Deny). Declining skips it.
        if allow
            && pending
                .get(request_id)
                .is_some_and(|r| r["tool_name"] == QUESTION_TOOL)
        {
            return Err(
                "This is a question from the agent: answer it (pick an option or write a reply), or decline it to skip. \
                 Update the app if it shows only Allow and Deny."
                    .into(),
            );
        }
        let request = pending
            .remove(request_id)
            .ok_or("That request was already answered.")?;
        drop(pending);
        let tool = request["tool_name"].as_str().unwrap_or("");
        let line = if allow && ALWAYS_ASKED.contains(&tool) && tool != SIGN_IN_SAVE_TOOL {
            // The tool does an asked act only with this one-time id for exactly these acts.
            allow_line(
                request_id,
                &approve_screen_acts(&self.screen_approvals, tool, &request["input"], None),
            )
        } else if allow {
            allow_line(request_id, &request["input"])
        } else {
            json!({
                "type": "control_response",
                "response": {"subtype": "success", "request_id": request_id,
                             "response": {"behavior": "deny", "message": "The user refused this action in Jagnar."}}
            })
            .to_string()
        };
        send_line(&mut running.stdin, &line)?;
        // "For this job" on an asked screen act: the routine ones go ahead until the turn ends (`job_covers`).
        // Any Allow of a send, post or delete: that kind goes ahead for the rest of the job (level 1).
        if allow && tool == SCREEN_ACT_TOOL {
            let kinds = once_kinds(&request["input"]);
            if remember == "job" || kinds.is_some() {
                self.job_grants
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(session_id.to_string())
                    .or_default()
                    .extend(kinds.unwrap_or_default());
            }
        }
        // "For this session" / "for N minutes" ("minutes:15"; plain "minutes" is the default length): later requests
        // of the same kind are answered without asking.
        let minutes = grant_minutes(remember);
        // PLAN-SELF 2: "Allow for this session" (or for N minutes) of a command on a linked machine keeps a grant for
        // that machine only; its later commands are approved one by one without asking (`machine_granted`).
        if allow
            && (remember == "session" || minutes.is_some())
            && let Some(group) = machine_grant(tool, &request["input"])
        {
            let until = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
            self.grants
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(session_id.to_string())
                .or_default()
                .insert(group, until);
        }
        if allow && !ALWAYS_ASKED.contains(&tool) && (remember == "session" || minutes.is_some()) {
            let until = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
            self.grants
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(session_id.to_string())
                .or_default()
                .insert(
                    grant_group(request["tool_name"].as_str().unwrap_or("")),
                    until,
                );
        }
        let note = json!({"type": "jagnar_permission", "request_id": request_id, "allow": allow})
            .to_string();
        append_event(db, session_id, &note);
        // Another device that showed the question hears that it was answered.
        tell(&self.watchers, session_id, &AgentEvent::Line { line: note });
        Ok(())
    }

    /// Follows a session's events from here on beside whoever runs its turns (PLAN-MOBILE step 10); the watcher is
    /// dropped when its connection ends. Gives the session and its stored lines, read after the watcher is added, so
    /// nothing falls between them (a line may come twice: once stored, once live).
    pub fn watch(
        &self,
        db: &Db,
        session_id: &str,
        sink: Sink<AgentEvent>,
    ) -> Result<(Session, Vec<String>), String> {
        let session = self.follow(db, session_id, "", sink)?;
        Ok((session, session_events(db, session_id)?))
    }

    /// Adds a named watcher of a session (PLAN-LIVE-VIEW step 3: the window following the chat it shows); its
    /// stored lines are read after this, so nothing falls between them. A watcher of the same name is replaced.
    pub fn follow(
        &self,
        db: &Db,
        session_id: &str,
        name: &str,
        sink: Sink<AgentEvent>,
    ) -> Result<Session, String> {
        let session = get(db, session_id)?;
        let mut w = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        let list = w.entry(session_id.to_string()).or_default();
        if !name.is_empty() {
            list.retain(|(n, _)| n != name);
        }
        list.push((name.to_string(), sink));
        Ok(session)
    }

    /// Records a chat handover (`link`) and tells whoever watches the old session (a phone showing the chat) that
    /// the chat goes on in `id`: they hear the new session's record, whose `continues_from` names the old one.
    pub fn link(&self, db: &Db, id: &str, from: &str) -> Result<(), String> {
        link(db, id, from)?;
        // Step 58: the old session is closed from now on: its agent process ends here, in the master, whichever app
        // made the handover (messages for it go to the newest session, `newest`).
        self.stop(from);
        if get(db, from).is_ok_and(|s| ["running", "waiting", "idle"].contains(&s.status.as_str()))
        {
            mark_stopped(db, from);
        }
        let session = get(db, id)?;
        tell(
            &self.watchers,
            from,
            &AgentEvent::Session {
                session: Box::new(session),
            },
        );
        Ok(())
    }

    /// Stops a named watcher (the window left the chat).
    pub fn unfollow(&self, session_id: &str, name: &str) {
        let mut w = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(list) = w.get_mut(session_id) {
            list.retain(|(n, _)| n != name);
            if list.is_empty() {
                w.remove(session_id);
            }
        }
    }

    /// The standing approvals of a session that are still in force.
    pub fn grants(&self, session_id: &str) -> Vec<Grant> {
        let now = Instant::now();
        let mut list: Vec<Grant> = self
            .grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .map(|g| {
                g.iter()
                    .filter(|(_, until)| until.is_none_or(|t| now < t))
                    .map(|(group, until)| Grant {
                        group: group.clone(),
                        seconds_left: until.map(|t| (t - now).as_secs()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by(|a, b| a.group.cmp(&b.group));
        list
    }

    /// A plan run's rules for a session (24y): its permission requests are answered by them from now on, also the
    /// ones already waiting (one may come before the runner knew the new session's id). None: the user answers
    /// again (the run is over).
    pub fn set_policy(
        &self,
        db: &Db,
        session_id: &str,
        policy: Option<Arc<crate::run_rules::Policy>>,
    ) {
        {
            let mut p = self.policies.lock().unwrap_or_else(|e| e.into_inner());
            match policy {
                Some(policy) => p.insert(session_id.to_string(), policy),
                None => p.remove(session_id),
            };
        }
        self.answer_waiting(db, session_id, |rid, request| {
            by_policy_with(
                &self.policies,
                &self.refused,
                session_id,
                rid,
                request,
                false,
            )
        });
    }

    /// Marks a plan run's read-only session (its judge, a reviewer, the planner): its permission requests are
    /// answered at once from now on (`by_reader`), also the ones already waiting. `on` false: asked as before.
    pub fn set_reader(&self, db: &Db, session_id: &str, on: bool) {
        {
            let mut r = self.readers.lock().unwrap_or_else(|e| e.into_inner());
            if on {
                r.insert(session_id.to_string());
                let _ = db.conn().execute(
                    "UPDATE sessions SET run_reader = 1 WHERE id = ?1",
                    params![session_id],
                );
            } else {
                r.remove(session_id);
            }
        }
        self.answer_waiting(db, session_id, |rid, request| {
            by_reader(&self.readers, session_id, rid, request)
        });
    }

    /// Answers a session's waiting permission requests with `answer` (the line to send and the note to keep), in
    /// order, until it has no answer for one.
    fn answer_waiting(
        &self,
        db: &Db,
        session_id: &str,
        answer: impl Fn(&str, &Value) -> Option<(String, String)>,
    ) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let Some(running) = map.get_mut(session_id) else {
            return;
        };
        let waiting: Vec<(String, Value)> = running
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (rid, request) in waiting {
            let Some((line, note)) = answer(&rid, &request) else {
                break;
            };
            if send_line(&mut running.stdin, &line).is_ok() {
                running
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&rid);
                append_event(db, session_id, &note);
                emit(
                    &running.channel,
                    &self.watchers,
                    session_id,
                    AgentEvent::Line { line: note },
                );
            }
        }
    }

    /// What the run rules refused in a session since the last call (24y), for the runner to set the step aside.
    pub fn take_refused(&self, session_id: &str) -> Vec<crate::run_rules::Refusal> {
        self.refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id)
            .unwrap_or_default()
    }

    /// Takes back the standing approvals of a session: everything asks again.
    pub fn forget_grants(&self, session_id: &str) {
        self.grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
        self.end_job_grant(session_id);
    }

    /// Ends a chat's "Allow for this job" (its turn ended or it was stopped).
    fn end_job_grant(&self, session_id: &str) {
        self.job_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
    }

    /// Stops a session's agent process.
    /// Changes a running session's model or permission mode now (the user changed the picker while it works).
    pub fn configure(
        &self,
        db: &Db,
        id: &str,
        model: Option<&str>,
        mode: Option<&str>,
    ) -> Result<(), String> {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let running = map.get_mut(id).ok_or("The session is not running.")?;
        if let Some(m) = model {
            send_line(
                &mut running.stdin,
                &json!({"type": "control_request", "request_id": format!("jagnar-model-{}", crate::llm::short_id()),
                    "request": {"subtype": "set_model", "model": m}})
                .to_string(),
            )?;
            let _ = db.conn().execute(
                "UPDATE sessions SET model = ?2 WHERE id = ?1",
                params![id, m],
            );
        }
        if let Some(m) = mode {
            // Jagnar's own agent under run rules stays on "default" so the rules answer every ask; told "auto" it
            // would approve on its own and the never-lists would not be asked (the rules take the new mode at the
            // next turn). The session still shows the chosen mode.
            let ruled_own = self
                .policies
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(id)
                && get(db, id).is_ok_and(|s| s.agent == OWN_AGENT);
            if !ruled_own {
                send_line(
                    &mut running.stdin,
                    &json!({"type": "control_request", "request_id": format!("jagnar-mode-{}", crate::llm::short_id()),
                        "request": {"subtype": "set_permission_mode", "mode": m}})
                    .to_string(),
                )?;
            }
            let _ = db.conn().execute(
                "UPDATE sessions SET mode = ?2 WHERE id = ?1",
                params![id, m],
            );
        }
        Ok(())
    }

    /// "Stop this command, read my message now" (24r): what Esc does in Claude Code's own terminal. The turn and its
    /// command end, the session stays, and a message waiting in the agent's input is read next.
    pub fn interrupt(&self, db: &Db, id: &str) -> Result<(), String> {
        if get(db, id)?.agent == "jagnar" {
            return Err("Jagnar's own agent reads your message before its next step.".into());
        }
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let running = map.get_mut(id).ok_or("The session is not running.")?;
        running.interrupted.store(true, Ordering::SeqCst);
        send_line(
            &mut running.stdin,
            &json!({"type": "control_request", "request_id": format!("jagnar-interrupt-{}", crate::llm::short_id()),
                "request": {"subtype": "interrupt"}})
            .to_string(),
        )
    }

    /// Uses up the user's Allow `id` for screen acts: true only for the very acts allowed, within ten minutes.
    pub fn take_screen_approval(&self, id: &str, acts: &Value) -> bool {
        let mut all = self
            .screen_approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        all.retain(|_, (_, at)| at.elapsed().as_secs() < SCREEN_APPROVAL_SECS);
        all.remove(id).is_some_and(|(allowed, _)| &allowed == acts)
    }

    /// Closes the agent process of sessions idle for longer than `secs`: they free their memory, and the next message
    /// opens them again with their whole history (the agent resumes its session). Answers how many were closed.
    pub fn close_idle(&self, db: &Db, secs: i64) -> usize {
        let ids: Vec<String> = self
            .map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut closed = 0;
        for id in ids {
            if held.contains(&id) || self.has_background(&id) {
                continue;
            }
            if let Ok(s) = get(db, &id)
                && s.status == "idle"
                && now() - s.updated_at > secs
            {
                self.stop_for(&id, "idle_close");
                closed += 1;
            }
        }
        closed
    }

    /// How many agent processes are open now (busy or idle).
    pub fn count(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether the session's agent has background tasks running (see `background`).
    pub fn has_background(&self, session_id: &str) -> bool {
        self.background
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .is_some_and(|n| *n > 0)
    }

    /// A plan run's turn follows the session (true) or no longer does (false): see `held`.
    pub fn hold(&self, session_id: &str, on: bool) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if on {
            held.insert(session_id.to_string());
        } else {
            held.remove(session_id);
        }
    }

    pub fn stop(&self, session_id: &str) {
        self.stop_for(session_id, "stopped");
    }

    /// Ends the session's process; `reason` goes into its exit note ("stopped", "idle_close").
    fn stop_for(&self, session_id: &str, reason: &'static str) {
        self.end_job_grant(session_id);
        let running = {
            let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            let r = map.remove(session_id);
            // Named under the map's lock: the process's exit note, which takes it out of the map, reads it.
            if r.is_some() {
                self.ending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(session_id.to_string(), reason);
            }
            r
        };
        if let Some(mut r) = running {
            // The whole tree: a plain kill ends only the agent and leaves its MCP servers running.
            crate::checks::kill_tree(&mut r.child);
        }
    }

    pub fn stop_project(&self, project_id: &str) {
        let ids: Vec<String> = self
            .map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, r)| r.project_id == project_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.stop(&id);
        }
    }

    /// How many agent sessions have a process open (a master's restart says so first).
    pub fn open_count(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn stop_all(&self) {
        let ids: Vec<String> = self
            .map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.stop(&id);
        }
    }
}

/// Marks a session stopped by the user (kept apart from `stop` so the database is updated from the command).
pub fn mark_stopped(db: &Db, id: &str) {
    set_status(db, id, "stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_card_answer_goes_back_in_the_tools_input() {
        let input =
            json!({"questions": [{"question": "Which fruit?", "header": "Fruit", "options": []}]});
        let out = answered_input(
            &input,
            &json!({"Which fruit?": "Mango, and keep the list short"}),
        );
        assert_eq!(out["questions"], input["questions"]);
        assert_eq!(
            out["answers"]["Which fruit?"],
            "Mango, and keep the list short"
        );
        assert_eq!(
            answered_input(&Value::Null, &json!("x"))["answers"],
            json!({})
        );
    }

    #[test]
    fn a_question_needs_answers_a_plain_allow_is_refused_and_the_answers_are_kept_for_every_device()
    {
        // Seen live 2026-12-14: the phone showed an agent's question as a bare Allow/Deny, Allow ran the question tool
        // with no answers ("The user did not answer the questions") and the agent went on with its own guess.
        let (db, _dir) = db_in_folder();
        let agents = Agents::default();
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let pending: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
        let question = json!({"questions": [{"question": "Which green is Sea green?", "header": "Greens",
                                             "options": [{"label": "The deep one", "description": ""}]}]});
        pending.lock().unwrap().insert(
            "q1".into(),
            json!({"tool_name": QUESTION_TOOL, "input": question}),
        );
        agents.map.lock().unwrap().insert(
            "s1".into(),
            Running {
                stdin,
                child,
                project_id: "p1".into(),
                pending: pending.clone(),
                channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                interrupted: Arc::default(),
            },
        );
        let err = agents.respond(&db, "s1", "q1", true, "").unwrap_err();
        assert!(err.contains("question"), "{err}");
        assert!(
            pending.lock().unwrap().contains_key("q1"),
            "the question stays open"
        );
        assert!(session_events(&db, "s1").unwrap().is_empty());
        let answers = json!({"Which green is Sea green?": "The deep one"});
        agents.answer(&db, "s1", "q1", &answers).unwrap();
        assert!(pending.lock().unwrap().is_empty());
        let lines = session_events(&db, "s1").unwrap();
        let note: Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(note["type"], "jagnar_permission");
        assert_eq!(note["request_id"], "q1");
        assert_eq!(note["allow"], true);
        assert_eq!(
            note["answers"], answers,
            "another device shows what was answered"
        );
        let _ = agents
            .map
            .lock()
            .unwrap()
            .remove("s1")
            .map(|mut r| r.child.kill());
    }

    #[test]
    fn words_typed_while_a_question_card_is_open_answer_it() {
        // dirova 2026-12-17: the owner wrote "stop" three times while a question card was open; Claude Code kept the
        // messages queued behind the card and the agent never read them.
        let pending: Mutex<HashMap<String, Value>> = Mutex::default();
        pending.lock().unwrap().insert(
            "p1".into(),
            json!({"tool_name": "Bash", "input": {"command": "ls"}}),
        );
        assert_eq!(
            take_open_question(&pending),
            None,
            "a plain permission request is left alone"
        );
        pending.lock().unwrap().insert(
            "q1".into(),
            json!({"tool_name": QUESTION_TOOL, "input": {"questions": []}}),
        );
        assert_eq!(take_open_question(&pending).as_deref(), Some("q1"));
        assert!(pending.lock().unwrap().contains_key("p1"));
        assert!(!pending.lock().unwrap().contains_key("q1"));
        let line: Value =
            serde_json::from_str(&typed_instead_line("q1", "stop and talk first")).unwrap();
        let r = &line["response"]["response"];
        assert_eq!(line["response"]["request_id"], "q1");
        assert_eq!(r["behavior"], "deny");
        assert!(
            r["message"]
                .as_str()
                .unwrap()
                .ends_with("stop and talk first")
        );
    }

    #[test]
    fn a_question_card_is_never_answered_by_an_earlier_allow() {
        let grants: Grants = Default::default();
        grants
            .lock()
            .unwrap()
            .entry("s1".into())
            .or_default()
            .insert(QUESTION_TOOL.into(), None);
        let ask = json!({"tool_name": QUESTION_TOOL, "input": {"questions": []}});
        assert!(!granted(&grants, "s1", &ask));
        // Other tools' grants (a screen act's among them) work as before.
        grants
            .lock()
            .unwrap()
            .get_mut("s1")
            .unwrap()
            .insert(SCREEN_ACT_TOOL.into(), None);
        assert!(granted(
            &grants,
            "s1",
            &json!({"tool_name": SCREEN_ACT_TOOL, "input": {"acts": []}})
        ));
    }

    #[test]
    fn a_plan_runs_read_only_session_never_waits_for_an_answer() {
        // Lanes plan step 12 (Zorin, screen plan): the judge's screen_look asked for permission in its read-only
        // session, nobody was there to answer, and the run waited on it for over ten minutes.
        let readers: Readers = Default::default();
        let ask = |tool: &str| json!({"tool_name": tool, "input": {}});
        // Not a run's read-only session: asked as before.
        assert!(by_reader(&readers, "j1", "r0", &ask("mcp__jagnar__screen_look")).is_none());
        readers.lock().unwrap().insert("j1".into());
        let (line, note) =
            by_reader(&readers, "j1", "r1", &ask("mcp__jagnar__screen_look")).unwrap();
        assert!(
            line.contains("\"allow\"") && line.contains("\"r1\"") && note.contains("read-only")
        );
        let (line, _) = by_reader(&readers, "j1", "r1", &ask("mcp__jagnar__screen_wait")).unwrap();
        assert!(line.contains("\"allow\""));
        let (line, _) = by_reader(&readers, "j1", "r2", &ask("mcp__jagnar__find_symbol")).unwrap();
        assert!(line.contains("\"allow\""));
        for tool in [
            SCREEN_ACT_TOOL,
            "Bash",
            "Write",
            "mcp__jagnar__memory_suggest",
        ] {
            let (line, _) = by_reader(&readers, "j1", "r3", &ask(tool)).unwrap();
            assert!(
                line.contains("\"deny\"") && line.contains("only reads"),
                "{tool}"
            );
        }
    }

    /// dirova 2026-12-17: the owner asked a reviewer's session (from the Inbox) to describe its findings; the session,
    /// in plan mode, answered with ExitPlanMode and the owner got an Approve card for a plan that builds nothing.
    #[test]
    fn a_run_readers_plan_handoff_is_answered_in_words_and_an_own_chat_still_asks() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        for (id, title) in [
            ("rev", "Runner: quality review, step 31"),
            ("mine", "Plan the export"),
            ("new", "Runner: judge"),
        ] {
            db.conn()
                .execute(
                    "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, 'claude-code', 'm', 'plan', 'idle', 1, 1)",
                    params![id, project.id, title],
                )
                .unwrap();
        }
        // The reviewer's session was marked when its run turn began.
        db.conn()
            .execute("UPDATE sessions SET run_reader = 1 WHERE id = 'rev'", [])
            .unwrap();
        let exit =
            json!({"tool_name": EXIT_PLAN_TOOL, "input": {"plan": "# Step 31 review: findings"}});
        let (line, note) = by_run_chat(&db, "rev", "r1", &exit).unwrap();
        assert!(
            line.contains("\"deny\"") && line.contains("plain words") && note.contains("read-only"),
            "{line}"
        );
        // The owner's own chat in Plan mode keeps its Approve card; other tools in a reader's chat ask as before.
        assert!(by_run_chat(&db, "mine", "r2", &exit).is_none());
        assert!(
            by_run_chat(&db, "rev", "r3", &json!({"tool_name": "Bash", "input": {}})).is_none()
        );
        // A session the run marks read-only keeps the mark after its run turn ends.
        assert!(!run_reader(&db, "new"));
        let agents = Agents::default();
        agents.set_reader(&db, "new", true);
        agents.set_reader(&db, "new", false);
        assert!(run_reader(&db, "new"));
        assert!(by_run_chat(&db, "new", "r4", &exit).is_some());
    }

    #[test]
    fn jagnars_own_read_only_tools_never_wait_for_an_answer() {
        let grants: Grants = Default::default();
        let ask = |tool: &str| json!({"tool_name": tool, "input": {"query": "test-box ssh"}});
        assert!(granted(&grants, "s1", &ask("mcp__jagnar__memory_search")));
        assert!(granted(&grants, "s1", &ask("mcp__jagnar__find_symbol")));
        // Suggesting a memory entry, the browser and everything else still ask.
        assert!(!granted(&grants, "s1", &ask("mcp__jagnar__memory_suggest")));
        assert!(!granted(
            &grants,
            "s1",
            &ask("mcp__jagnar-browser__browser_open")
        ));
        assert!(!granted(&grants, "s1", &ask("mcp__other__memory_search")));
        assert!(!granted(&grants, "s1", &ask("Bash")));
    }

    #[test]
    fn claude_is_looked_for_where_its_installers_put_it() {
        let home = std::path::Path::new("/root");
        assert_eq!(
            claude_places(home, false),
            [
                home.join(".local/bin/claude"),
                home.join(".claude/local/claude")
            ]
        );
        assert_eq!(
            claude_places(home, true),
            [home.join(".local").join("bin").join("claude.exe")]
        );
    }

    #[test]
    fn a_runs_session_is_answered_by_its_run_rules_and_refusals_are_kept_for_the_runner() {
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::Project {
            id: "p".into(),
            name: "p".into(),
            path: dir.path().to_string_lossy().into(),
            kind: "rust".into(),
            tags: vec![],
            settings: Default::default(),
            added_at: 0,
            last_opened_at: 0,
            missing: false,
        };
        let policies: Policies = Default::default();
        let refused: Refused = Default::default();
        let ask = |c: &str| json!({"tool_name": "Bash", "input": {"command": c}});
        // No rules for the session: the user is asked as before.
        assert!(by_policy(&policies, &refused, "s1", "r0", &ask("cargo test")).is_none());
        policies.lock().unwrap().insert(
            "s1".into(),
            Arc::new(crate::run_rules::Policy::new(&project, None)),
        );
        let (line, note) = by_policy(&policies, &refused, "s1", "r1", &ask("cargo test")).unwrap();
        assert!(line.contains("\"allow\"") && note.contains("run rules"));
        let (line, _) = by_policy(&policies, &refused, "s1", "r2", &ask("cargo run")).unwrap();
        assert!(line.contains("\"deny\"") && line.contains("not in the project's run rules"));
        let (line, _) = by_policy(&policies, &refused, "s1", "r3", &ask("git push")).unwrap();
        assert!(line.contains("Do not try another way"));
        let kept = refused.lock().unwrap().remove("s1").unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].what, "cargo run");
        assert!(kept[0].never.is_empty() && !kept[1].never.is_empty());

        // The run-rules hook (Claude Code calls it before every tool, in Auto too): silent when the rules allow the
        // call or the session has none; a refusal denies it, is kept for the runner and noted with the command.
        let hook = |c: &str| {
            json!({"subtype": "hook_callback", "callback_id": RULES_HOOK,
                "input": {"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": c}}})
        };
        let (line, note) = by_hook(&policies, &refused, "s1", "h1", &hook("cargo test"));
        assert!(line.contains("\"h1\"") && line.contains("\"response\":{}") && note.is_none());
        let (line, note) = by_hook(&policies, &refused, "s2", "h2", &hook("node stamp.js"));
        assert!(line.contains("\"response\":{}") && note.is_none());
        let (line, note) = by_hook(&policies, &refused, "s1", "h3", &hook("node stamp.js"));
        assert!(
            line.contains("\"permissionDecision\":\"deny\"")
                && line.contains("not in the project's run rules")
        );
        let note = note.unwrap();
        assert!(
            note.contains("\"tool\":\"Bash\"")
                && note.contains("node stamp.js")
                && note.contains("run rules")
        );
        assert_eq!(
            refused.lock().unwrap().remove("s1").unwrap()[0].what,
            "node stamp.js"
        );
        assert!(initialize_line().contains(RULES_HOOK) && initialize_line().contains("PreToolUse"));
        // mk1: a call naming Jagnar's secrets file is refused in any session, run rules or not ("s2" has none).
        let (line, note) = by_hook(
            &policies,
            &refused,
            "s2",
            "h4",
            &hook("cat ~/Library/'Application Support'/dev.jagnar.desktop/jagnar-secrets.json"),
        );
        assert!(line.contains("\"permissionDecision\":\"deny\"") && line.contains("secrets file"));
        assert!(note.unwrap().contains("never-list"));
        assert!(!refused.lock().unwrap().contains_key("s2"));

        // Auto: the user gave Claude Code room. The hook lets an unlisted command be (its judgement decides) and still
        // refuses the never-lists; a permission request for an unlisted one (it was unsure, nobody is there) is
        // refused. Jagnar's own agent in Auto: what is not forbidden goes ahead.
        policies.lock().unwrap().insert(
            "auto".into(),
            Arc::new(crate::run_rules::Policy::new(&project, None).in_mode("auto", false)),
        );
        let (line, note) = by_hook(&policies, &refused, "auto", "h4", &hook("node stamp.js"));
        assert!(line.contains("\"response\":{}") && note.is_none());
        let (line, note) = by_hook(&policies, &refused, "auto", "h5", &hook("git commit -m x"));
        assert!(line.contains("\"deny\"") && note.is_some());
        let (line, _) =
            by_policy(&policies, &refused, "auto", "r5", &ask("node stamp.js")).unwrap();
        assert!(line.contains("\"deny\""));
        let kept = refused.lock().unwrap().remove("auto").unwrap();
        assert_eq!(
            kept.iter().map(|r| r.what.as_str()).collect::<Vec<_>>(),
            ["git commit -m x", "node stamp.js"]
        );
        policies.lock().unwrap().insert(
            "own".into(),
            Arc::new(crate::run_rules::Policy::new(&project, None).in_mode("auto", true)),
        );
        let (line, _) = by_policy(&policies, &refused, "own", "r6", &ask("node stamp.js")).unwrap();
        assert!(line.contains("\"allow\""));
        let (line, _) = by_policy(&policies, &refused, "own", "r7", &ask("git push")).unwrap();
        assert!(line.contains("\"deny\""));
    }

    #[test]
    fn standing_approvals_cover_their_kind_until_they_end_and_never_risky_commands() {
        let grants: Grants = Default::default();
        let edit = json!({"tool_name": "Write", "input": {"file_path": "a.txt"}});
        let safe = json!({"tool_name": "Bash", "input": {"command": "npm test"}});
        let risky = json!({"tool_name": "Bash", "input": {"command": "git push --force"}});
        assert!(!granted(&grants, "s1", &edit));
        {
            let mut g = grants.lock().unwrap();
            g.entry("s1".into())
                .or_default()
                .insert(grant_group("Edit"), None);
            g.entry("s1".into()).or_default().insert(
                grant_group("Bash"),
                Some(Instant::now() + Duration::from_secs(60)),
            );
            g.entry("s2".into()).or_default().insert(
                grant_group("Edit"),
                Some(Instant::now() - Duration::from_secs(1)),
            );
        }
        assert!(
            granted(&grants, "s1", &edit),
            "Edit allowed covers Write too"
        );
        assert!(granted(&grants, "s1", &safe));
        assert!(!granted(&grants, "s1", &risky), "risky commands always ask");
        assert!(!granted(&grants, "s2", &edit), "ended");
        assert!(!granted(&grants, "s3", &edit), "other sessions ask");
        assert_eq!(grant_minutes("minutes:15"), Some(15));
        assert_eq!(grant_minutes("minutes"), Some(GRANT_MINUTES));
        assert_eq!(grant_minutes("minutes:9999"), Some(240));
        assert_eq!(grant_minutes("session"), None);
    }

    #[test]
    fn usage_adds_up_sessions_since_a_moment() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        for (id, at, cost) in [("a", 100, 0.5), ("b", 200, 0.25), ("c", 300, 1.0)] {
            db.conn()
                .execute(
                    "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, cost_usd, input_tokens, created_at, updated_at)
                     VALUES (?1, ?2, 'T', 'claude-code', 'm', 'default', 'ended', ?3, 10, ?4, ?4)",
                    params![id, project.id, cost, at],
                )
                .unwrap();
        }
        let u = usage_since(&db, 200).unwrap();
        assert_eq!(u.sessions, 2);
        assert!((u.cost_usd - 1.25).abs() < 1e-9);
        assert_eq!(u.input_tokens, 20);
        assert_eq!(usage_since(&db, 1000).unwrap().cost_usd, 0.0);
    }

    #[test]
    fn titles_come_from_the_first_line() {
        assert_eq!(
            title_from("\n  Fix the cart total\nmore"),
            "Fix the cart total"
        );
        let long = "x".repeat(80);
        assert_eq!(title_from(&long).chars().count(), 61);
        assert_eq!(title_from("   "), "New session");
    }

    #[test]
    fn result_totals_count_cache_writes_as_input_and_keep_only_this_turns_cost() {
        let msg = json!({
            "type": "result",
            "duration_ms": 1200,
            "total_cost_usd": 0.05,
            "usage": {"input_tokens": 10, "cache_creation_input_tokens": 90, "cache_read_input_tokens": 500, "output_tokens": 40}
        });
        let t = totals_from_result(&msg, 0.02);
        assert_eq!(t.input_tokens, 100);
        assert_eq!(t.output_tokens, 40);
        assert_eq!(t.cache_read_tokens, 500);
        assert!((t.turn_cost_usd - 0.03).abs() < 1e-9);
        assert_eq!(t.duration_ms, 1200);
        assert_eq!(totals_from_result(&json!({}), 0.0), Totals::default());
    }

    #[test]
    fn a_sessions_tool_pictures_are_listed_and_fetched_one_by_one() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'Look', 'claude-code', 'm', 'default', 'ended', 1, 1)",
                [&project.id],
            )
            .unwrap();
        let lines = [
            json!({"type": "jagnar_user", "text": "look", "images": [{"name": "a.png", "file": "ab12.png"}]}),
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t1", "name": "mcp__jagnar__screen_look", "input": {}},
                {"type": "tool_use", "id": "t2", "name": "mcp__jagnar-browser__browser_screenshot", "input": {}}
            ]}}),
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": [
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAA"}},
                    {"type": "text", "text": "Screen 1"}
                ]},
                {"type": "tool_result", "tool_use_id": "t2", "content": [
                    {"type": "image", "data": "BBB", "mimeType": "image/jpeg"},
                    {"type": "image", "source": {"media_type": "text/html", "data": "x"}}
                ]},
                {"type": "tool_result", "tool_use_id": "t3", "content": "only text"}
            ]}}),
        ];
        for (i, l) in lines.iter().enumerate() {
            db.conn()
                .execute(
                    "INSERT INTO session_events (session_id, seq, line, at) VALUES ('s1', ?1, ?2, ?3)",
                    params![i as i64, l.to_string(), 100 + i as i64],
                )
                .unwrap();
        }
        assert_eq!(
            session_pictures(&db, "s1").unwrap(),
            vec![
                json!({"n": 0, "tool": "screen_look", "at": 102}),
                json!({"n": 1, "tool": "browser_screenshot", "at": 102}),
            ]
        );
        assert_eq!(
            session_picture(&db, "s1", 0).unwrap(),
            "data:image/png;base64,AAA"
        );
        assert_eq!(
            session_picture(&db, "s1", 1).unwrap(),
            "data:image/jpeg;base64,BBB"
        );
        assert!(session_picture(&db, "s1", 2).is_err());
        assert!(session_pictures(&db, "none").unwrap().is_empty());
    }

    #[test]
    fn a_handover_tells_the_old_sessions_watchers_where_the_chat_goes_on() {
        let (db, _dir) = db_in_folder();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 SELECT 's2', project_id, 'First', 'claude-code', 'm', 'default', 'running', 2, 2 FROM sessions
                  WHERE id = 's1'",
                [],
            )
            .unwrap();
        let agents = Agents::default();
        let heard = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
        let h = heard.clone();
        agents
            .follow(
                &db,
                "s1",
                "phone-1",
                Sink::new(move |e: AgentEvent| {
                    if let AgentEvent::Session { session } = e {
                        h.lock().unwrap().push((session.id, session.continues_from));
                    }
                    true
                }),
            )
            .unwrap();
        agents.link(&db, "s2", "s1").unwrap();
        assert_eq!(
            *heard.lock().unwrap(),
            vec![("s2".to_string(), Some("s1".to_string()))]
        );
        assert!(agents.link(&db, "s1", "s1").is_err());
        assert_eq!(heard.lock().unwrap().len(), 1, "a failed link tells nobody");
    }

    /// Step 58: a handed-over session is closed. Its chat goes on in the newest session of the chain, which every
    /// message for the old one reaches; the handover ends the old session in the master, whichever app made it.
    #[test]
    fn a_handed_over_session_is_closed_and_its_chat_goes_on_in_the_newest_one() {
        let (db, _dir) = db_in_folder();
        for (id, at) in [("s2", 2), ("s3", 3)] {
            db.conn()
                .execute(
                    "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                     SELECT ?1, project_id, 'First', 'claude-code', 'm', 'default', 'idle', ?2, ?2 FROM sessions
                      WHERE id = 's1'",
                    params![id, at],
                )
                .unwrap();
        }
        db.conn()
            .execute("UPDATE sessions SET status = 'idle' WHERE id = 's1'", [])
            .unwrap();
        assert_eq!(newest(&db, "s1"), "s1", "no handover yet");
        let agents = Agents::default();
        agents.link(&db, "s2", "s1").unwrap();
        assert_eq!(get(&db, "s1").unwrap().status, "stopped");
        assert_eq!(
            get(&db, "s2").unwrap().status,
            "idle",
            "the new one is untouched"
        );
        agents.link(&db, "s3", "s2").unwrap();
        assert_eq!(newest(&db, "s1"), "s3");
        assert_eq!(newest(&db, "s2"), "s3");
        assert_eq!(newest(&db, "s3"), "s3");
        assert_eq!(newest(&db, "none"), "none");
        // Damaged data with a loop still ends.
        db.conn()
            .execute(
                "UPDATE sessions SET continues_from = 's3' WHERE id = 's1'",
                [],
            )
            .unwrap();
        let _ = newest(&db, "s1");
    }

    /// Step 58: the chat keeps which app sent each message, when the app says so.
    #[test]
    fn the_chat_line_names_the_app_that_sent_it() {
        let line: Value =
            serde_json::from_str(&with_via("phone", || user_line("Hi", &[]))).unwrap();
        assert_eq!(line["via"], "phone");
        let line: Value = serde_json::from_str(&user_line("Hi", &[])).unwrap();
        assert!(line.get("via").is_none(), "{line}");
    }

    #[test]
    fn a_named_watch_is_replaced_by_its_name_and_stops_when_the_window_leaves() {
        let (db, _dir) = db_in_folder();
        let agents = Agents::default();
        let count = Arc::new(Mutex::new(0));
        let sink = || {
            let c = count.clone();
            Sink::new(move |_: AgentEvent| {
                *c.lock().unwrap() += 1;
                true
            })
        };
        agents.follow(&db, "s1", "w1", sink()).unwrap();
        // The same window following again (a reconnect) does not hear things twice.
        agents.follow(&db, "s1", "w1", sink()).unwrap();
        agents.follow(&db, "s1", "", sink()).unwrap();
        let line = AgentEvent::Line { line: "x".into() };
        tell(&agents.watchers, "s1", &line);
        assert_eq!(*count.lock().unwrap(), 2);
        // The window that sent a message does not get it back on its watch; the others do.
        tell_but(&agents.watchers, "s1", &line, Some("w1"));
        assert_eq!(*count.lock().unwrap(), 3);
        assert_eq!(
            agents.watchers.lock().unwrap()["s1"].len(),
            2,
            "the left-out watch stays"
        );
        agents.unfollow("s1", "w1");
        tell(&agents.watchers, "s1", &line);
        assert_eq!(*count.lock().unwrap(), 4, "the unnamed watch goes on");
        agents.unfollow("s1", "");
        assert!(agents.watchers.lock().unwrap().get("s1").is_none());
        assert!(agents.follow(&db, "nope", "w1", sink()).is_err());
    }

    #[test]
    fn a_watcher_gets_the_stored_lines_then_every_event_until_it_goes() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'Ask', 'claude-code', 'm', 'default', 'running', 1, 1)",
                [&project.id],
            )
            .unwrap();
        append_event(&db, "s1", r#"{"type":"jagnar_user","text":"hi"}"#);
        let agents = Agents::default();
        assert!(
            agents
                .watch(&db, "nope", Sink::new(|_: AgentEvent| true))
                .is_err()
        );

        let got = Arc::new(Mutex::new(Vec::<String>::new()));
        let g = got.clone();
        let (session, lines) = agents
            .watch(
                &db,
                "s1",
                Sink::new(move |e: AgentEvent| {
                    if let AgentEvent::Line { line } = e {
                        g.lock().unwrap().push(line);
                    }
                    true
                }),
            )
            .unwrap();
        assert_eq!(session.title, "Ask");
        assert_eq!(lines, vec![r#"{"type":"jagnar_user","text":"hi"}"#]);
        // A second watcher whose connection has ended.
        agents
            .watch(&db, "s1", Sink::new(|_: AgentEvent| false))
            .unwrap();

        // The turn's sender and the watchers both hear an event; the ended watcher is dropped.
        let sent = Arc::new(Mutex::new(0));
        let n = sent.clone();
        let channel = Mutex::new(Sink::new(move |_: AgentEvent| {
            *n.lock().unwrap() += 1;
            true
        }));
        emit(
            &channel,
            &agents.watchers,
            "s1",
            AgentEvent::Line { line: "a".into() },
        );
        assert_eq!(*sent.lock().unwrap(), 1);
        assert_eq!(*got.lock().unwrap(), vec!["a"]);
        assert_eq!(agents.watchers.lock().unwrap()["s1"].len(), 1);
        // Another session's events are not its own.
        emit(
            &channel,
            &agents.watchers,
            "s2",
            AgentEvent::Line { line: "b".into() },
        );
        assert_eq!(got.lock().unwrap().len(), 1);
    }

    #[test]
    fn asked_screen_acts_need_the_users_allow_once_for_those_acts() {
        assert!(screen_act_asked(
            &json!({"act": "click", "part": 1, "why": "Send"})
        ));
        assert!(screen_act_asked(
            &json!({"act": "window", "id": 3, "do": "close"})
        ));
        assert!(!screen_act_asked(&json!({"act": "click", "part": 1})));
        assert!(!screen_act_asked(
            &json!({"act": "click", "part": 1, "why": "look"})
        ));
        assert!(
            !screen_act_asked(&json!({"act": "click", "part": 1, "why": "sign_in"})),
            "the screen tool checks it"
        );
        assert!(screen_call_asked(
            &json!({"acts": [{"act": "keys", "keys": "tab"}, {"act": "click", "part": 2, "why": "delete"}]})
        ));
        assert!(!screen_call_asked(
            &json!({"acts": [{"act": "type", "text": "hi"}]})
        ));
        let req = |acts: Value| json!({"tool_name": SCREEN_ACT_TOOL, "input": {"acts": acts}});
        assert_eq!(
            screen_request(&req(json!([{"act": "type", "text": "hi"}])), false),
            Some(true)
        );
        assert_eq!(
            screen_request(
                &req(json!([{"act": "click", "part": 1, "why": "send"}])),
                false
            ),
            Some(false)
        );
        assert_eq!(
            screen_request(&req(json!([{"act": "type", "text": "hi"}])), true),
            None,
            "a run's rules answer"
        );
        assert_eq!(
            screen_request(&json!({"tool_name": "Bash", "input": {}}), false),
            None
        );

        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        let agents = Agents::default();
        let acts = json!([{"act": "click", "part": 1, "why": "send"}]);
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let pending: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
        for rid in ["r1", "r2"] {
            pending.lock().unwrap().insert(
                rid.into(),
                json!({"tool_name": SCREEN_ACT_TOOL, "input": {"acts": acts, "say": "Send it?"}}),
            );
        }
        agents.map.lock().unwrap().insert(
            "s1".into(),
            Running {
                stdin,
                child,
                project_id: project.id.clone(),
                pending,
                channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                interrupted: Arc::default(),
            },
        );
        // Deny: no approval is made.
        agents.respond(&db, "s1", "r2", false, "").unwrap();
        assert!(agents.screen_approvals.lock().unwrap().is_empty());
        // Allow, even "for this session": one approval for these acts, never a standing grant.
        agents.respond(&db, "s1", "r1", true, "session").unwrap();
        assert!(
            agents.grants("s1").is_empty(),
            "screen acts are asked every time"
        );
        let id = agents
            .screen_approvals
            .lock()
            .unwrap()
            .keys()
            .next()
            .cloned()
            .unwrap();
        assert!(
            !agents.take_screen_approval(&id, &json!([{"act": "click", "part": 2, "why": "send"}]))
        );
        // Taken once (the try with other acts above used it up too).
        let fresh = {
            let mut a = agents.screen_approvals.lock().unwrap();
            a.insert("again".into(), (acts.clone(), Instant::now()));
            "again".to_string()
        };
        assert!(agents.take_screen_approval(&fresh, &acts));
        assert!(!agents.take_screen_approval(&fresh, &acts));
        assert!(!agents.take_screen_approval("made-up", &acts));
        agents.stop("s1");
    }

    /// PLAN-SELF 2 (owner 2026-12-27): a command on a linked machine is asked; only the user's Allow approves it, and
    /// "Allow for this session" keeps a grant for that one machine, shown with the chat's grants and ended by "Ask again".
    #[test]
    fn a_command_on_another_machine_needs_the_users_allow_once_per_machine() {
        assert!(ALWAYS_ASKED.contains(&MACHINE_RUN_TOOL));
        let input = json!({"machine": " Mac-mini ", "command": " ls ~ "});
        assert_eq!(
            approval_scope(MACHINE_RUN_TOOL, &input),
            json!({"machine_run": "mac-mini", "command": "ls ~"})
        );
        assert_eq!(
            machine_grant(MACHINE_RUN_TOOL, &input).as_deref(),
            Some("commands on mac-mini")
        );
        assert_eq!(machine_grant(APP_CLOSE_TOOL, &input), None);
        assert_eq!(
            machine_grant(MACHINE_RUN_TOOL, &json!({"command": "ls"})),
            None
        );

        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        let agents = Agents::default();
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let pending: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
        for rid in ["r1", "r2", "r3"] {
            pending.lock().unwrap().insert(
                rid.into(),
                json!({"tool_name": MACHINE_RUN_TOOL, "input": input}),
            );
        }
        agents.map.lock().unwrap().insert(
            "s1".into(),
            Running {
                stdin,
                child,
                project_id: project.id.clone(),
                pending,
                channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                interrupted: Arc::default(),
            },
        );
        let request = json!({"tool_name": MACHINE_RUN_TOOL, "input": input});
        let other = json!({"tool_name": MACHINE_RUN_TOOL, "input": {"machine": "neel-X390", "command": "ls"}});
        // Deny: nothing approved, nothing kept.
        agents.respond(&db, "s1", "r1", false, "session").unwrap();
        assert!(agents.screen_approvals.lock().unwrap().is_empty());
        assert!(!machine_granted(&agents.grants, "s1", &request));
        // A plain Allow: this one command, once; no grant.
        agents.respond(&db, "s1", "r2", true, "").unwrap();
        let id = agents
            .screen_approvals
            .lock()
            .unwrap()
            .keys()
            .next()
            .cloned()
            .unwrap();
        let scope = approval_scope(MACHINE_RUN_TOOL, &input);
        assert!(!agents.take_screen_approval(
            &id,
            &json!({"machine_run": "mac-mini", "command": "rm -rf ~"})
        ));
        assert!(!machine_granted(&agents.grants, "s1", &request));
        // "Allow for this session": that machine is granted for this chat, no other machine and no other chat.
        agents.respond(&db, "s1", "r3", true, "session").unwrap();
        assert!(machine_granted(&agents.grants, "s1", &request));
        assert!(!machine_granted(&agents.grants, "s1", &other));
        assert!(!machine_granted(&agents.grants, "s2", &request));
        assert_eq!(agents.grants("s1")[0].group, "commands on mac-mini");
        // A granted call still goes with its own one-time approval, for its own command.
        let approvals: ScreenApprovals = Arc::default();
        let given = approve_screen_acts(&approvals, MACHINE_RUN_TOOL, &input, None);
        let mine = given["approved"].as_str().unwrap().to_string();
        assert_eq!(approvals.lock().unwrap()[&mine].0, scope);
        // "Ask again" ends it.
        agents.forget_grants("s1");
        assert!(!machine_granted(&agents.grants, "s1", &request));
        agents.stop("s1");
    }

    /// PLAN-SELF 3 (owner 2026-12-27): a settings change from a chat is asked every time; the Allow approves that key
    /// and that value once, and even "Allow for this session" keeps no grant for the next change.
    #[test]
    fn a_settings_change_is_always_asked_and_never_granted() {
        assert!(ALWAYS_ASKED.contains(&SETTINGS_SET_TOOL));
        assert!(!own_read_only(SETTINGS_SET_TOOL));
        let input = json!({"key": " voice.sign ", "value": "bubble", "say": "Use the bubble?"});
        assert_eq!(
            approval_scope(SETTINGS_SET_TOOL, &input),
            json!({"settings_set": "voice.sign", "value": "bubble"})
        );
        assert_eq!(machine_grant(SETTINGS_SET_TOOL, &input), None);

        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        let agents = Agents::default();
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let pending: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
        pending.lock().unwrap().insert(
            "r1".into(),
            json!({"tool_name": SETTINGS_SET_TOOL, "input": input}),
        );
        agents.map.lock().unwrap().insert(
            "s1".into(),
            Running {
                stdin,
                child,
                project_id: project.id.clone(),
                pending,
                channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                interrupted: Arc::default(),
            },
        );
        agents.respond(&db, "s1", "r1", true, "session").unwrap();
        assert!(agents.grants("s1").is_empty());
        let request = json!({"tool_name": SETTINGS_SET_TOOL, "input": input});
        assert!(!granted(&agents.grants, "s1", &request));
        let id = agents
            .screen_approvals
            .lock()
            .unwrap()
            .keys()
            .next()
            .cloned()
            .unwrap();
        // Another value is not covered; this one is, once.
        assert!(!agents.take_screen_approval(
            &id,
            &json!({"settings_set": "voice.sign", "value": "notice"})
        ));
        agents.stop("s1");
    }

    /// The chat's relaxed risk filter (owner 2026-12-19): routine acts go without a question, send/post/delete are
    /// asked once per job by kind, grave ones every time.
    #[test]
    fn chat_screen_acts_are_asked_by_risk() {
        let call = |why: &str, say: &str| json!({"acts": [{"act": "click", "part": 1, "why": why}], "say": say});
        for why in ["add", "submit", "close", "other"] {
            assert!(routine_call(&call(why, "Save the ad set?")), "{why}");
        }
        assert!(!routine_call(
            &json!({"acts": [{"act": "fill", "what": "card", "why": "other"}], "say": "Type it?"})
        ));
        assert!(!routine_call(&call("send", "Send it?")));
        assert_eq!(
            once_kinds(&call("send", "Send the mail to Sam?")).unwrap(),
            ["send".to_string()].into()
        );
        assert_eq!(
            once_kinds(&call("post", "Publish the ad?")).unwrap(),
            ["post".to_string()].into()
        );
        assert_eq!(
            once_kinds(&call("delete", "Delete the draft?")).unwrap(),
            ["delete".to_string()].into()
        );
        for (why, say) in [
            ("delete", "Delete all the drafts permanently?"),
            ("send", "Send the invite to Sam?"),
            ("post", "Post the new password?"),
            ("access", "Give Sam access?"),
            ("sign_up", "Sign up?"),
            ("add", "Add?"),
        ] {
            assert!(once_kinds(&call(why, say)).is_none(), "{why}: {say}");
        }
    }

    #[test]
    fn allow_for_this_job_covers_routine_acts_only() {
        let call = |why: &str, say: &str| json!({"acts": [{"act": "click", "part": 1, "why": why}], "say": say});
        for why in ["add", "submit", "close", "other", "Add"] {
            assert!(job_covers(&call(why, "Go on?")), "{why}");
        }
        assert!(job_covers(
            &json!({"acts": [{"act": "window", "id": 3, "do": "close"}], "say": "Close the dialog?"})
        ));
        for why in ["delete", "send", "post", "access", "sign_up", "pay"] {
            assert!(!job_covers(&call(why, "Go on?")), "{why} still asks");
        }
        // Words that delete, reach other people or give access keep it asked, whatever the why.
        for say in [
            "Add the invite for Sam?",
            "Create the API key?",
            "Remove the old bucket?",
            "Submit the new password?",
            "Add the Owner role and permissions?",
            "Publish the release?",
        ] {
            assert!(!job_covers(&call("add", say)), "{say}");
        }
        assert!(keeps_asking("Grant ACCESS"));
        assert!(
            !keeps_asking("Create bucket"),
            "keyboard-like words are no key"
        );
        assert!(!keeps_asking("Keyboard shortcuts"));
        // A mixed call is covered only when every asked act is.
        assert!(!job_covers(&json!({"acts": [
            {"act": "click", "part": 1, "why": "add"},
            {"act": "click", "part": 2, "why": "delete"}
        ], "say": "Go on?"})));
        assert!(
            !job_covers(&json!({"acts": [{"act": "type", "text": "hi"}]})),
            "nothing asked"
        );
        assert!(SCREEN_ASKED.contains(&"access"));
        for why in SCREEN_ASKED {
            assert!(
                crate::skills::WHYS.contains(why),
                "{why} is a why of the voice's jobs too"
            );
        }
    }

    #[test]
    fn allow_for_this_job_lasts_until_the_job_ends() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        let agents = Agents::default();
        let start = |id: &str, rids: &[&str], tool: &str| {
            let mut cmd = if cfg!(windows) {
                let mut c = Command::new("cmd");
                c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
                c
            } else {
                let mut c = Command::new("sleep");
                c.arg("30");
                c
            };
            let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
            let stdin = child.stdin.take().unwrap();
            let pending: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
            for rid in rids {
                pending.lock().unwrap().insert(
                    rid.to_string(),
                    json!({"tool_name": tool, "input": {"acts": [{"act": "click", "part": 1, "why": "add"}], "say": "Add it?"}}),
                );
            }
            agents.map.lock().unwrap().insert(
                id.into(),
                Running {
                    stdin,
                    child,
                    project_id: project.id.clone(),
                    pending,
                    channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                    interrupted: Arc::default(),
                },
            );
        };
        let has = |id: &str| agents.job_grants.lock().unwrap().contains_key(id);
        start("s1", &["r1", "r2", "r3"], SCREEN_ACT_TOOL);
        start("s2", &["r1"], SCREEN_ACT_TOOL);
        // A plain Allow, or a Deny, gives no job-wide grant.
        agents.respond(&db, "s1", "r1", true, "").unwrap();
        agents.respond(&db, "s1", "r2", false, "job").unwrap();
        assert!(!has("s1"));
        // "Allow for this job": that chat only, and the act itself is allowed once.
        agents.respond(&db, "s1", "r3", true, "job").unwrap();
        assert!(has("s1") && !has("s2"), "never another chat");
        assert!(agents.grants("s1").is_empty(), "no standing grant");
        let id = agents
            .screen_approvals
            .lock()
            .unwrap()
            .keys()
            .next()
            .cloned()
            .unwrap();
        let given = approve_for_job(
            &agents.screen_approvals,
            &json!({"acts": [{"act": "click", "part": 1, "why": "add"}], "job": true}),
        );
        assert_eq!(given["job"], true);
        assert!(agents.take_screen_approval(
            given["approved"].as_str().unwrap(),
            &json!([{"act": "click", "part": 1, "why": "add"}])
        ));
        assert!(!id.is_empty());
        // The chat stopped: it ends.
        agents.stop("s1");
        assert!(!has("s1"));
        // Taking back the grants ends it too.
        agents.respond(&db, "s2", "r1", true, "job").unwrap();
        assert!(has("s2"));
        agents.forget_grants("s2");
        assert!(!has("s2"));
        agents.stop("s2");
        // Only a screen act's question gives it.
        start("s3", &["r1"], "Bash");
        agents.respond(&db, "s3", "r1", true, "job").unwrap();
        assert!(!has("s3"));
        agents.stop("s3");
    }

    #[test]
    fn a_followed_skill_lets_only_what_it_earned_go_ahead() {
        let db = Db::open_in_memory().unwrap();
        let s = crate::skills::save(
            &db,
            "",
            "Weekly report",
            "1. Open the mail.\n2. Send it to the team.",
            false,
        )
        .unwrap();
        crate::skills::ran(&db, &s.id).unwrap();
        crate::skills::mark_proven(&db, &s.id).unwrap();
        let s = crate::skills::set_allow(&db, &s.id, &["send".into(), "close".into()]).unwrap();
        let unproven = crate::skills::Skill {
            proven: 0,
            ..s.clone()
        };
        let input = |acts: Value| json!({"acts": acts, "say": "Send it?"});
        assert!(earned_by(
            &s,
            &input(json!([{"act": "click", "part": 1, "why": "send"}]))
        ));
        assert!(earned_by(
            &s,
            &input(json!([{"act": "window", "id": 2, "do": "close"}]))
        ));
        assert!(!earned_by(
            &s,
            &input(json!([{"act": "click", "part": 1, "why": "delete"}]))
        ));
        assert!(!earned_by(
            &s,
            &input(
                json!([{"act": "click", "part": 1, "why": "send"}, {"act": "click", "part": 2, "why": "post"}])
            )
        ));
        assert!(
            !earned_by(&s, &input(json!([{"act": "type", "text": "hi"}]))),
            "nothing asked, nothing earned"
        );
        assert!(!earned_by(
            &s,
            &input(json!([{"act": "click", "part": 1, "why": "pay"}]))
        ));
        assert!(
            !earned_by(
                &unproven,
                &input(json!([{"act": "click", "part": 1, "why": "send"}]))
            ),
            "never proven"
        );
        let msg = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "I'll follow it."},
            {"type": "tool_use", "name": SKILL_STEPS_TOOL, "input": {"name": " Weekly report "}}]}});
        assert_eq!(skill_named(&msg).as_deref(), Some("Weekly report"));
        assert_eq!(
            skill_named(&json!({"type": "assistant", "message": {"content": []}})),
            None
        );
        // The approval it makes is for exactly these acts, once, and names the skill.
        let approvals: ScreenApprovals = Arc::default();
        let acts = json!([{"act": "click", "part": 1, "why": "send"}]);
        let given = approve_screen_acts(
            &approvals,
            SCREEN_ACT_TOOL,
            &input(acts.clone()),
            Some("Weekly report"),
        );
        assert_eq!(given["earned"], "Weekly report");
        let agents = Agents {
            screen_approvals: approvals,
            ..Default::default()
        };
        assert!(agents.take_screen_approval(given["approved"].as_str().unwrap(), &acts));
        assert!(!agents.take_screen_approval(given["approved"].as_str().unwrap(), &acts));
        // An app close is approved for that app only, and never by a standing grant.
        assert_eq!(
            approval_scope(APP_CLOSE_TOOL, &json!({"name": " Notes ", "say": "Close?"})),
            json!({"close_app": "notes"})
        );
        assert!(
            ALWAYS_ASKED.contains(&APP_CLOSE_TOOL)
                && ALWAYS_ASKED.contains(&SIGN_IN_SAVE_TOOL)
                && ALWAYS_ASKED.contains(&SCREEN_ADMIN_TOOL)
        );
    }

    #[test]
    fn only_agents_idle_past_the_limit_are_closed() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        let old = now() - IDLE_CLOSE_SECS - 5;
        for (id, status, at) in [
            ("old", "idle", old),
            ("new", "idle", now()),
            ("busy", "running", old),
            ("held", "idle", old),
            ("watching", "idle", old),
        ] {
            db.conn()
                .execute(
                    "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                     VALUES (?1, ?2, 'T', 'claude-code', 'm', 'default', ?3, ?4, ?4)",
                    rusqlite::params![id, project.id, status, at],
                )
                .unwrap();
        }
        let agents = Agents::default();
        for id in ["old", "new", "busy", "held", "watching"] {
            let mut cmd = if cfg!(windows) {
                let mut c = Command::new("cmd");
                c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
                c
            } else {
                let mut c = Command::new("sleep");
                c.arg("30");
                c
            };
            let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
            let stdin = child.stdin.take().unwrap();
            agents.map.lock().unwrap().insert(
                id.to_string(),
                Running {
                    stdin,
                    child,
                    project_id: project.id.clone(),
                    pending: Arc::default(),
                    channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                    interrupted: Arc::default(),
                },
            );
        }
        // A plan run's turn still follows "held" (it waits for the agent's background command): never closed (F28).
        agents.hold("held", true);
        // A chat whose turn ended with a watcher still running is not idle: closing it ended the watcher and its
        // notification never came (the 0.1.95 publish watch, 2026-12-13).
        let changed = |tasks: Value| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks});
        note_background(
            &agents.background,
            "watching",
            &changed(json!([{"task_id": "b1", "task_type": "local_bash"}])),
        );
        assert_eq!(agents.close_idle(&db, IDLE_CLOSE_SECS), 1);
        let mut left: Vec<String> = agents.map.lock().unwrap().keys().cloned().collect();
        left.sort();
        assert_eq!(left, vec!["busy", "held", "new", "watching"]);
        agents.hold("held", false);
        note_background(&agents.background, "watching", &changed(json!([])));
        assert!(!agents.has_background("watching"));
        assert_eq!(agents.close_idle(&db, IDLE_CLOSE_SECS), 2);
        // The closed chat stays a chat: its next message opens it again.
        assert_eq!(get(&db, "old").unwrap().status, "idle");
        for id in ["new", "busy"] {
            agents.stop(id);
        }
    }

    /// A process for a session's place in the map: `script` run by the shell (sleep 30 when None).
    fn process(script: Option<(&str, &str)>) -> (Running, Option<std::process::ChildStderr>) {
        let mut cmd = match (script, cfg!(windows)) {
            (Some((_, win)), true) => {
                let mut c = Command::new("cmd");
                c.args(["/c", win]);
                c
            }
            (Some((unix, _)), false) => {
                let mut c = Command::new("sh");
                c.args(["-c", unix]);
                c
            }
            (None, true) => {
                let mut c = Command::new("cmd");
                c.args(["/c", "ping -n 30 127.0.0.1 >NUL"]);
                c
            }
            (None, false) => {
                let mut c = Command::new("sleep");
                c.arg("30");
                c
            }
        };
        let mut child = cmd
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stderr = child.stderr.take();
        (
            Running {
                stdin,
                child,
                project_id: "p".into(),
                pending: Arc::default(),
                channel: Arc::new(Mutex::new(Sink::new(|_: AgentEvent| true))),
                interrupted: Arc::default(),
            },
            stderr,
        )
    }

    fn add_session(db: &Db, id: &str, status: &str, at: i64) {
        let project: String = db
            .conn()
            .query_row("SELECT project_id FROM sessions WHERE id = 's1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES (?1, ?2, 'T', 'claude-code', 'm', 'default', ?3, ?4, ?4)",
                rusqlite::params![id, project, status, at],
            )
            .unwrap();
    }

    fn last_line(db: &Db, id: &str) -> Value {
        serde_json::from_str(session_events(db, id).unwrap().last().unwrap()).unwrap()
    }

    fn finish(
        agents: &Agents,
        db: &Db,
        id: &str,
        tail: &Mutex<VecDeque<String>>,
    ) -> (Option<i32>, String) {
        let pending = agents
            .map
            .lock()
            .unwrap()
            .get(id)
            .map(|r| r.pending.clone())
            .unwrap_or_default();
        finish_process(
            &agents.map,
            &agents.ending,
            &agents.questions,
            &pending,
            tail,
            db,
            id,
            false,
        )
    }

    #[test]
    fn a_stopped_a_closed_and_a_self_ended_agent_process_each_leave_their_exit() {
        let (db, _dir) = db_in_folder();
        add_session(&db, "closed", "idle", now() - IDLE_CLOSE_SECS - 5);
        add_session(&db, "self", "running", now());
        let agents = Agents::default();
        for id in ["s1", "closed"] {
            let (r, _) = process(None);
            agents.map.lock().unwrap().insert(id.into(), r);
        }
        let (r, stderr) = process(Some((
            "echo starting >&2; echo 'exit cause: out of memory' >&2; exit 3",
            "echo starting 1>&2 & echo exit cause: out of memory 1>&2 & exit 3",
        )));
        agents.map.lock().unwrap().insert("self".into(), r);
        let tail = Mutex::new(VecDeque::new());
        for line in BufReader::new(stderr.unwrap())
            .lines()
            .map_while(Result::ok)
        {
            crate::agent_exit::keep_stderr(&tail, line.trim());
        }

        agents.stop("s1");
        assert_eq!(agents.close_idle(&db, IDLE_CLOSE_SECS), 1);
        let none = Mutex::new(VecDeque::new());
        for (id, reason) in [("s1", "stopped"), ("closed", "idle_close")] {
            let (code, _) = finish(&agents, &db, id, &none);
            assert_eq!(code, None);
            let v = last_line(&db, id);
            assert_eq!(
                (v["type"].as_str(), v["reason"].as_str()),
                (Some("jagnar_exit"), Some(reason))
            );
            assert!(v["at"].as_i64().unwrap() > 0);
        }

        let (code, line) = finish(&agents, &db, "self", &tail);
        assert_eq!(code, Some(3));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, last_line(&db, "self"));
        assert_eq!(
            (v["reason"].as_str(), v["code"].as_i64()),
            (Some("self"), Some(3))
        );
        assert_eq!(
            v["stderr"].as_array().unwrap().last().unwrap(),
            "exit cause: out of memory"
        );
        assert_eq!(get(&db, "self").unwrap().status, "failed");
    }

    #[test]
    fn an_open_question_outlives_its_agent_and_its_answer_starts_the_agent_again() {
        let (db, _dir) = db_in_folder();
        let agents = Agents::default();
        let request = json!({"subtype": "can_use_tool", "tool_name": QUESTION_TOOL,
            "input": {"questions": [{"question": "Which port?", "options": []}]}});
        append_event(
            &db,
            "s1",
            &json!({"type": "control_request", "request_id": "q1", "request": request}).to_string(),
        );
        let (r, _) = process(Some(("exit 0", "exit 0")));
        hold_question(&r.pending, &agents.questions, "s1", "q1", &request);
        agents.map.lock().unwrap().insert("s1".into(), r);
        // Waiting, not yet ten minutes: nothing to tell.
        assert!(agents.questions_to_tell(now()).is_empty());
        finish(&agents, &db, "s1", &Mutex::new(VecDeque::new()));
        assert_eq!(last_line(&db, "s1")["type"], "jagnar_exit");

        // Its agent ended: told once.
        let told = agents.questions_to_tell(now());
        assert_eq!(told.len(), 1);
        assert!(told[0].ended && told[0].text == "Which port?" && told[0].session_id == "s1");
        assert_eq!(told[0].questions, request["input"]["questions"]);
        assert!(agents.questions_to_tell(now()).is_empty());
        let item = crate::agent_exit::question_item(&told[0], "First");
        crate::inbox::add_new(&db, &item).unwrap();
        crate::inbox::add_new(&db, &item).unwrap();
        let items: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM inbox", [], |r| r.get(0))
            .unwrap();
        assert_eq!(items, 1);

        // Answering starts the agent again with the question and the answer as its first message.
        let mut sent = String::new();
        agents
            .answer_or_resume(&db, "s1", "q1", &json!({"Which port?": "8080"}), |p| {
                sent = p.to_string();
                get(&db, "s1")
            })
            .unwrap();
        assert!(
            sent.contains("Which port?") && sent.contains("8080"),
            "{sent}"
        );
        let v = last_line(&db, "s1");
        assert_eq!(
            (v["type"].as_str(), v["allow"].as_bool()),
            (Some("jagnar_permission"), Some(true))
        );
        assert!(agents.questions.lock().unwrap().is_empty());
        assert!(
            agents
                .answer_or_resume(&db, "s1", "q1", &json!({}), |_| get(&db, "s1"))
                .is_err()
        );
    }

    #[test]
    fn a_question_waiting_ten_minutes_is_told_once() {
        let agents = Agents::default();
        let request =
            json!({"tool_name": QUESTION_TOOL, "input": {"questions": [{"question": "Go on?"}]}});
        let (r, _) = process(None);
        hold_question(&r.pending, &agents.questions, "s1", "q1", &request);
        agents.map.lock().unwrap().insert("s1".into(), r);
        let later = now() + crate::agent_exit::QUESTION_TELL_SECS;
        let told = agents.questions_to_tell(later);
        assert_eq!(told.len(), 1);
        assert!(!told[0].ended);
        assert!(agents.questions_to_tell(later + 60).is_empty());
        agents.stop("s1");
    }

    /// A database in a data folder of its own, with one session "s1" (pictures go to the folder's `attachments`).
    fn db_in_folder() -> (Db, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("jagnar.db")).unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'First', 'claude-code', 'm', 'default', 'ended', 1, 1)",
                [&project.id],
            )
            .unwrap();
        (db, dir)
    }

    /// A tool answer with a screenshot of about `size` bytes, in the agent's form and the MCP form.
    fn screenshot_line(size: usize) -> String {
        use base64::Engine;
        let png: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_use", "id": "t1", "name": "mcp__jagnar__screen_look", "input": {}},
            {"type": "tool_result", "tool_use_id": "t1", "content": [
                {"type": "text", "text": "the screen"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}},
                {"type": "image", "data": data, "mimeType": "image/png"}
            ]}
        ]}})
        .to_string()
    }

    #[test]
    fn a_screenshot_in_a_new_line_is_stored_as_a_file_and_the_line_stays_small() {
        let (db, dir) = db_in_folder();
        let big = screenshot_line(1_000_000);
        assert!(big.len() > 1_000_000);
        let sent = append_event(&db, "s1", &big);
        assert!(
            sent.len() < 1_000,
            "the line sent on is small too: {}",
            sent.len()
        );
        let lines = session_events(&db, "s1").unwrap();
        assert_eq!(lines, vec![sent.clone()]);
        let v: Value = serde_json::from_str(&lines[0]).unwrap();
        let parts = &v["message"]["content"][1]["content"];
        let file = parts[1]["file"].as_str().unwrap();
        assert_eq!(parts[1], json!({"type": "image", "file": file}));
        assert_eq!(parts[2]["file"], file, "the same picture is one file");
        assert_eq!(parts[0]["text"], "the screen");
        let att = dir.path().join("attachments");
        assert_eq!(std::fs::metadata(att.join(file)).unwrap().len(), 1_000_000);
        // The picture comes back by its name, and with the session's pictures (the phone's list).
        let shown = crate::attachments::stored_image(&att, file).unwrap();
        assert!(shown.starts_with("data:image/png;base64,"));
        assert_eq!(session_pictures(&db, "s1").unwrap().len(), 2);
        assert_eq!(session_picture(&db, "s1", 0).unwrap(), shown);
        // A used picture is not cleaned away.
        assert_eq!(remove_unused_images(&db, &att, Duration::ZERO).unwrap(), 0);
        // Small lines and lines without pictures are kept as they are.
        assert_eq!(
            append_event(&db, "s1", "{\"type\":\"image\"}"),
            "{\"type\":\"image\"}"
        );
    }

    #[test]
    fn an_old_line_with_a_screenshot_is_changed_once_when_read() {
        let (db, dir) = db_in_folder();
        let big = screenshot_line(300_000);
        db.conn()
            .execute(
                "INSERT INTO session_events (session_id, seq, line) VALUES ('s1', 1, ?1)",
                [&big],
            )
            .unwrap();
        let lines = session_events(&db, "s1").unwrap();
        assert!(lines[0].len() < 1_000);
        let stored: String = db
            .conn()
            .query_row("SELECT line FROM session_events WHERE seq = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored, lines[0], "rewritten in the database");
        assert_eq!(session_events(&db, "s1").unwrap(), lines);
        assert_eq!(
            std::fs::read_dir(dir.path().join("attachments"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn an_image_read_and_an_edits_whole_file_are_left_out_of_the_line() {
        use base64::Engine;
        let (db, dir) = db_in_folder();
        let data = base64::engine::general_purpose::STANDARD.encode(vec![7u8; 50_000]);
        let read = json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1",
            "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}}]}]},
            "tool_use_result": {"type": "image", "file": {"base64": data, "type": "image/png", "originalSize": 50000}}})
        .to_string();
        let mcp = json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t0",
            "content": [{"type": "text", "text": "y".repeat(5_000)}]}]},
            "tool_use_result": [{"type": "text", "text": "y".repeat(5_000)}]})
        .to_string();
        let kept: Value = serde_json::from_str(&append_event(&db, "s1", &mcp)).unwrap();
        assert!(kept.get("tool_use_result").is_none());
        assert_eq!(
            kept["message"]["content"][0]["content"][0]["text"]
                .as_str()
                .unwrap()
                .len(),
            5_000
        );
        let kept: Value = serde_json::from_str(&append_event(&db, "s1", &read)).unwrap();
        let file = kept["tool_use_result"]["file"].as_str().unwrap();
        assert_eq!(kept["message"]["content"][0]["content"][0]["file"], file);
        assert_eq!(
            std::fs::read_dir(dir.path().join("attachments"))
                .unwrap()
                .count(),
            1
        );
        let edit = json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t2",
            "content": "The file a.rs has been updated successfully."}]},
            "tool_use_result": {"filePath": "a.rs", "oldString": "a", "newString": "b", "originalFile": "x".repeat(9_000)}})
        .to_string();
        let kept: Value = serde_json::from_str(&append_event(&db, "s1", &edit)).unwrap();
        assert_eq!(
            kept["tool_use_result"],
            json!({"filePath": "a.rs", "oldString": "a", "newString": "b"})
        );
    }

    #[test]
    fn a_chat_is_read_in_parts_from_its_end() {
        let (db, _dir) = db_in_folder();
        for i in 0..7 {
            append_event(&db, "s1", &format!("line {i}"));
        }
        let page = |before, limit| session_page(&db, "s1", before, limit, None).unwrap();
        let last = page(None, Some(3));
        assert_eq!(last["lines"], json!(["line 4", "line 5", "line 6"]));
        assert_eq!(
            (last["from"].clone(), last["total"].clone()),
            (json!(4), json!(7))
        );
        assert!(
            last["times"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t.as_i64().unwrap() > 0)
        );
        let earlier = page(Some(4), Some(3));
        assert_eq!(earlier["lines"], json!(["line 1", "line 2", "line 3"]));
        assert_eq!(earlier["from"], 1);
        let first = page(Some(1), Some(3));
        assert_eq!(first["lines"], json!(["line 0"]));
        assert_eq!(first["from"], 0, "nothing older is left");
        // The default part is the chat's end; a short chat comes whole; a place past the end reads as the end.
        assert_eq!(page(None, None)["from"], 0);
        assert_eq!(
            page(Some(99), Some(2))["lines"],
            json!(["line 5", "line 6"])
        );
        assert_eq!(
            session_page(&db, "none", None, None, None).unwrap(),
            json!({"lines": [], "times": [], "from": 0, "total": 0})
        );
    }

    #[test]
    fn a_part_of_a_chat_never_starts_between_a_tool_step_and_its_answer() {
        let (db, _dir) = db_in_folder();
        let kinds = [
            "system",
            "assistant",
            "user",
            "assistant",
            "assistant",
            "user",
            "user",
            "assistant",
            "result",
        ];
        for (i, k) in kinds.iter().enumerate() {
            append_event(&db, "s1", &json!({"type": k, "n": i}).to_string());
        }
        let first = |before, limit| {
            session_page(&db, "s1", before, Some(limit), None).unwrap()["from"]
                .as_i64()
                .unwrap()
        };
        // 4 would part the two steps asked together (3 and 4) from their answers (5, 6): the part starts at 3.
        assert_eq!(first(None, 5), 3);
        assert_eq!(first(None, 2), 7);
        assert_eq!(first(Some(3), 2), 1);
        // From a place to the end, as it is.
        let rest = session_page(&db, "s1", None, None, Some(6)).unwrap();
        assert_eq!(
            (
                rest["from"].clone(),
                rest["lines"].as_array().unwrap().len()
            ),
            (json!(6), 3)
        );
    }

    #[test]
    fn a_picture_that_cannot_be_stored_stays_in_the_line() {
        let dir = tempfile::tempdir().unwrap();
        let line = json!({"content": [{"type": "image", "source": {"media_type": "text/html", "data": "x".repeat(5_000)}}]})
            .to_string();
        assert_eq!(lift_pictures(dir.path(), &line), None);
        // A database in memory has no data folder: lines are kept whole.
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.dir(), None);
    }

    #[test]
    fn unused_stored_images_are_removed_and_used_ones_kept() {
        // In memory (the shared connection) and in a file (the scan reads on its own read-only connection, so loading
        // chats never waits behind it).
        for in_file in [false, true] {
            unused_images_case(in_file);
        }
    }

    fn unused_images_case(in_file: bool) {
        let dir = tempfile::tempdir().unwrap();
        let db = if in_file {
            Db::open(&dir.path().join("jagnar.db")).unwrap()
        } else {
            Db::open_in_memory().unwrap()
        };
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'First', 'claude-code', 'm', 'default', 'ended', 1, 1)",
                [&project.id],
            )
            .unwrap();
        let line = json!({"type": "jagnar_user", "text": "see", "images": [{"name": "a.png", "file": "ab12.png"}]});
        db.conn()
            .execute(
                "INSERT INTO session_events (session_id, seq, line) VALUES ('s1', 1, ?1)",
                [line.to_string()],
            )
            .unwrap();
        let att = dir.path().join("attachments");
        std::fs::create_dir_all(&att).unwrap();
        for name in [
            "ab12.png",
            "cd34.jpg",
            "ef56.webp.part",
            "notes.txt",
            "zz.png",
        ] {
            std::fs::write(att.join(name), b"x").unwrap();
        }
        // Too new: nothing goes yet.
        assert_eq!(
            remove_unused_images(&db, &att, UNUSED_IMAGE_AGE).unwrap(),
            0
        );
        assert_eq!(remove_unused_images(&db, &att, Duration::ZERO).unwrap(), 2);
        let mut left: Vec<String> = std::fs::read_dir(&att)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(left, ["ab12.png", "notes.txt", "zz.png"]);
        // No folder yet: nothing to do.
        assert_eq!(
            remove_unused_images(&db, &att.join("none"), Duration::ZERO).unwrap(),
            0
        );
    }

    #[test]
    fn sessions_are_stored_renamed_listed_and_deleted() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'First', 'claude-code', 'm', 'default', 'running', 1, 1)",
                [&project.id],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO session_events (session_id, seq, line) VALUES ('s1', 1, '{}')",
                [],
            )
            .unwrap();
        assert_eq!(list_sessions(&db, &project.id).unwrap().len(), 1);
        // The switcher counts it as working until its turn ends.
        assert_eq!(working_count(&db), 1);
        assert_eq!(session_events(&db, "s1").unwrap(), vec!["{}"]);
        rename(&db, "s1", "  Better title ").unwrap();
        assert_eq!(get(&db, "s1").unwrap().title, "Better title");
        assert!(rename(&db, "s1", " ").is_err());
        assert_eq!(get(&db, "s1").unwrap().continues_from, None);
        assert!(link(&db, "s1", "s1").is_err());
        link(&db, "s1", "s0").unwrap();
        set_handover_off(&db, "s1", true).unwrap();
        let s = get(&db, "s1").unwrap();
        assert_eq!(s.continues_from.as_deref(), Some("s0"));
        assert!(s.handover_off);

        // Bookmarks (24s part 2): a starred chat is not deleted; its star moves on with a handover.
        assert!(!s.saved);
        set_saved(&db, "s1", true).unwrap();
        assert!(get(&db, "s1").unwrap().saved);
        assert!(delete(&db, "s1").is_err());
        assert!(get(&db, "s1").is_ok());
        assert!(set_saved(&db, "nope", true).is_err());
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s2', ?1, 'Next', 'claude-code', 'm', 'default', 'idle', 2, 2)",
                [&project.id],
            )
            .unwrap();
        link(&db, "s2", "s1").unwrap();
        assert!(get(&db, "s2").unwrap().saved);
        assert!(!get(&db, "s1").unwrap().saved);
        assert!(delete(&db, "s2").is_err());
        set_saved(&db, "s2", false).unwrap();
        delete(&db, "s2").unwrap();

        mark_interrupted(&db);
        assert_eq!(get(&db, "s1").unwrap().status, "ended");

        delete(&db, "s1").unwrap();
        assert!(list_sessions(&db, &project.id).unwrap().is_empty());

        // Chat clean-up (24t): old chats go whole; starred, plan-step, live and open chats stay.
        let day = 86_400;
        let add = |id: &str, status: &str, updated: i64| {
            db.conn()
                .execute(
                    "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                     VALUES (?1, ?2, 't', 'claude-code', 'm', 'default', ?3, 1, ?4)",
                    params![id, &project.id, status, updated],
                )
                .unwrap();
        };
        let at = 100 * day;
        add("old", "ended", at - 70 * day);
        append_event(&db, "old", "{}");
        add("chain-a", "ended", at - 90 * day);
        add("chain-b", "ended", at - 10 * day); // newer part keeps the whole chain
        link(&db, "chain-b", "chain-a").unwrap();
        add("gone-a", "ended", at - 90 * day);
        add("gone-b", "ended", at - 80 * day);
        link(&db, "gone-b", "gone-a").unwrap();
        add("star", "ended", at - 90 * day);
        set_saved(&db, "star", true).unwrap();
        add("step", "ended", at - 90 * day);
        crate::runs::save(
            &db,
            &project.id,
            "r1",
            "PLAN.md",
            "done",
            "{\"steps\":[{\"attempts\":[{\"sessionId\":\"step\"}]}]}",
        )
        .unwrap();
        add("live", "running", at - 90 * day);
        add("open", "ended", at - 90 * day);
        add("fresh", "ended", at - 5 * day);
        assert_eq!(clean_up_chats(&db, 0, &[], at).unwrap(), 0);
        assert_eq!(
            clean_up_chats(&db, 60, &["open".to_string()], at).unwrap(),
            2
        );
        for id in ["old", "gone-a", "gone-b"] {
            assert!(get(&db, id).is_err(), "{id} should be removed");
        }
        assert!(session_events(&db, "old").unwrap().is_empty());
        for id in [
            "chain-a", "chain-b", "star", "step", "live", "open", "fresh",
        ] {
            assert!(get(&db, id).is_ok(), "{id} should stay");
        }
        assert_eq!(
            clean_up_chats(&db, 60, &["open".to_string()], at).unwrap(),
            0
        );
        assert!(
            session_events(&db, "s1").unwrap().is_empty(),
            "events go with the session"
        );
    }

    #[test]
    fn removing_a_project_removes_its_sessions() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'First', 'claude-code', 'm', 'default', 'ended', 1, 1)",
                [&project.id],
            )
            .unwrap();
        crate::projects::remove(&db, &project.id).unwrap();
        assert!(get(&db, "s1").is_err());
    }

    #[test]
    fn history_keeps_the_order_of_agent_output_and_user_notes() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'T', 'claude-code', 'm', 'default', 'idle', 1, 1)",
                [&project.id],
            )
            .unwrap();
        append_event(&db, "s1", "a");
        append_event(&db, "s1", "b");
        append_event(&db, "s1", "c");
        assert_eq!(session_events(&db, "s1").unwrap(), vec!["a", "b", "c"]);
        let times = session_event_times(&db, "s1").unwrap();
        assert_eq!(times.len(), 3);
        assert!(times.iter().all(|t| *t > 1_700_000_000));
    }

    #[test]
    fn checks_the_proxy_address_and_offers_auto_but_never_bypass() {
        assert_eq!(check_base_url("").unwrap(), None);
        assert_eq!(check_base_url("  ").unwrap(), None);
        assert_eq!(
            check_base_url(" http://127.0.0.1:8787 ")
                .unwrap()
                .as_deref(),
            Some("http://127.0.0.1:8787")
        );
        assert!(check_base_url("https://proxy.example.com/v1").is_ok());
        assert!(check_base_url("127.0.0.1:8787").is_err());
        assert!(check_base_url("http://a b").is_err());
        assert!(check_base_url("file:///etc/passwd").is_err());
        assert!(MODES.contains(&"auto"));
        assert!(!MODES.contains(&"bypassPermissions"));
    }

    #[test]
    fn more_servers_join_the_config_with_the_sessions_id() {
        let mut v: Value =
            serde_json::from_str(&mcp_config_json("/bin/jagnar", "/p", true, None, None)).unwrap();
        let entry = json!({"type": "stdio", "command": "/bin/jagnar", "args": ["--mcp-run", "/p", "--session", SESSION_ARG]});
        add_servers(&mut v, &[("jagnar-run".into(), entry)], "abc");
        assert_eq!(v["mcpServers"]["jagnar-run"]["args"][3], "abc");
        assert!(v["mcpServers"]["jagnar"].is_object());
    }

    #[test]
    fn mcp_config_starts_jagnar_for_the_index_and_the_browser() {
        let v: Value = serde_json::from_str(&mcp_config_json(
            r"C:Appsjagnar.exe",
            r"E:Sitesshop",
            true,
            None,
            None,
        ))
        .unwrap();
        let s = &v["mcpServers"]["jagnar"];
        assert_eq!(s["command"], r"C:Appsjagnar.exe");
        assert_eq!(s["args"], json!(["--mcp", r"E:Sitesshop"]));
        assert!(v["mcpServers"].get("jagnar-browser").is_none());
        let both: Value = serde_json::from_str(&mcp_config_json(
            "q.exe",
            "/p",
            false,
            Some("/data/browser/s1.json"),
            None,
        ))
        .unwrap();
        assert!(both["mcpServers"].get("jagnar").is_none());
        assert_eq!(
            both["mcpServers"]["jagnar-browser"]["args"],
            json!(["--mcp-browser", "/p", "/data/browser/s1.json"])
        );
    }

    #[test]
    fn memory_goes_before_the_message_and_only_when_there_is_some() {
        assert_eq!(with_context(None, "Fix it"), "Fix it");
        assert_eq!(with_context(Some("  "), "Fix it"), "Fix it");
        assert_eq!(
            with_context(Some("Notes"), "Fix it"),
            "Notes

---

Fix it"
        );
        let v: Value = serde_json::from_str(&mcp_config_json(
            "q",
            "/p",
            true,
            None,
            Some(("/d/jagnar.db", "p1")),
        ))
        .unwrap();
        assert_eq!(
            v["mcpServers"]["jagnar"]["args"],
            json!(["--mcp", "/p", "--memory", "/d/jagnar.db", "--scope", "p1"])
        );
    }

    #[test]
    fn the_memory_server_is_told_its_chat_session() {
        let with = mcp_config_json("q", "/p", true, None, Some(("/d/jagnar.db", "p1")));
        let v: Value = serde_json::from_str(&with_session_arg(&with, "s7")).unwrap();
        assert_eq!(
            v["mcpServers"]["jagnar"]["args"],
            json!([
                "--mcp",
                "/p",
                "--memory",
                "/d/jagnar.db",
                "--scope",
                "p1",
                "--session",
                "s7"
            ])
        );
        let bare = mcp_config_json("q", "/p", true, None, None);
        let v: Value = serde_json::from_str(&with_session_arg(&bare, "s7")).unwrap();
        assert_eq!(v["mcpServers"]["jagnar"]["args"], json!(["--mcp", "/p"]));
        assert_eq!(
            crate::mcp_session_arg(&[
                "jagnar".into(),
                "--mcp".into(),
                "/p".into(),
                "--session".into(),
                "s7".into()
            ]),
            Some("s7")
        );
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::*;

    fn file(name: &str, kind: &str, data: &str) -> Attachment {
        Attachment {
            name: name.into(),
            kind: kind.into(),
            media_type: "image/png".into(),
            data: data.into(),
        }
    }

    #[test]
    fn images_go_as_images_and_text_goes_before_the_words() {
        let files = [
            file("shot.png", "image", "QUJD"),
            file("notes.txt", "text", "milk"),
        ];
        let msg: Value = serde_json::from_str(&user_message("Look", &files)).unwrap();
        let content = &msg["message"]["content"];
        assert_eq!(content[0]["text"], "Look");
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["source"]["data"], "QUJD");
        let ctx = context_with(Some("memory"), &files).unwrap();
        assert!(ctx.starts_with("memory"));
        assert!(
            ctx.contains("Attached file: notes.txt")
                && ctx.contains("milk")
                && !ctx.contains("QUJD")
        );
        let line: Value = serde_json::from_str(&user_line("Look", &files)).unwrap();
        assert_eq!(line["attachments"], json!(["shot.png", "notes.txt"]));
        // The image is kept for the conversation to show; the text file is not.
        assert_eq!(line["images"].as_array().map(Vec::len), Some(1));
        assert_eq!(line["images"][0]["name"], "shot.png");
        assert!(
            line["images"][0]["file"]
                .as_str()
                .unwrap()
                .ends_with(".png")
        );
    }

    #[test]
    fn stored_requests_keep_no_plan_logins() {
        let prompt = format!(
            "Step 1a

{PRIVATE_HEAD} (logins, passwords). Use them:
- db user test, password secret123
- api key abc

The step text."
        );
        let line: Value = serde_json::from_str(&user_line(&prompt, &[])).unwrap();
        let text = line["text"].as_str().unwrap();
        assert!(!text.contains("secret123") && !text.contains("abc"));
        assert!(text.contains(PRIVATE_HEAD) && text.ends_with("The step text."));
        assert_eq!(text.matches(PRIVATE_MASK).count(), 2);
        assert_eq!(
            mask_private(
                "- a list line
no block"
            ),
            "- a list line
no block"
        );
    }

    #[test]
    fn without_attachments_the_message_stays_plain_text() {
        let msg: Value = serde_json::from_str(&user_message("Hi", &[])).unwrap();
        assert_eq!(msg["message"]["content"], "Hi");
        assert!(context_with(None, &[]).is_none());
        let line: Value = serde_json::from_str(&user_line("Hi", &[])).unwrap();
        assert!(line.get("attachments").is_none());
    }
}

#[cfg(test)]
mod file_history_tests {
    use super::*;

    #[test]
    fn changes_are_found_by_any_path_form_and_reads_are_not() {
        let edit = |name: &str, path: &str| {
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "name": name, "input": {"file_path": path}}
            ]}})
            .to_string()
        };
        assert_eq!(
            edits_in(
                &edit("Edit", "E:\\Projects\\shop\\src\\cart.ts"),
                "src/cart.ts"
            ),
            1
        );
        assert_eq!(edits_in(&edit("Write", "src/cart.ts"), "src/cart.ts"), 1);
        assert_eq!(edits_in(&edit("Read", "src/cart.ts"), "src/cart.ts"), 0);
        assert_eq!(edits_in(&edit("Edit", "src/mycart.ts"), "src/cart.ts"), 0);
        assert_eq!(
            edits_in(
                &edit("mcp__jagnar__read_lines", "src/cart.ts"),
                "src/cart.ts"
            ),
            0
        );
        assert_eq!(edits_in("not json", "src/cart.ts"), 0);
    }

    /// ST3b (split run, 2026-11-29): told by the stop hint to give its server's number, the agent wrote `kill <pid>`;
    /// left to Claude Code's own judgement in Auto it was refused and the demo server stayed running. A stop of a
    /// process Jagnar found in the project is answered with an explicit yes; any other kill is not.
    #[cfg(unix)]
    #[test]
    fn st3b_a_stop_of_the_projects_own_process_is_a_clear_yes_in_auto() {
        let dir = tempfile::tempdir().unwrap();
        let project = crate::projects::Project {
            id: "p".into(),
            name: "p".into(),
            path: dir.path().to_string_lossy().into(),
            kind: "node".into(),
            tags: vec![],
            settings: Default::default(),
            added_at: 0,
            last_opened_at: 0,
            missing: false,
        };
        let policies: Policies = Default::default();
        let refused: Refused = Default::default();
        policies.lock().unwrap().insert(
            "auto".into(),
            Arc::new(crate::run_rules::Policy::new(&project, None).in_mode("auto", false)),
        );
        let hook = |c: &str| {
            json!({"subtype": "hook_callback", "callback_id": RULES_HOOK,
                "input": {"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": c}}})
        };
        let mut own = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(dir.path())
            .spawn()
            .unwrap();
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(std::env::temp_dir())
            .spawn()
            .unwrap();
        let (yes, _) = by_hook(
            &policies,
            &refused,
            "auto",
            "h1",
            &hook(&format!("kill {}", own.id())),
        );
        let (not_own, _) = by_hook(
            &policies,
            &refused,
            "auto",
            "h2",
            &hook(&format!("kill {}", other.id())),
        );
        let (plain, _) = by_hook(&policies, &refused, "auto", "h3", &hook("node stamp.js"));
        let (mixed, _) = by_hook(
            &policies,
            &refused,
            "auto",
            "h4",
            &hook(&format!("kill {}; node stamp.js", own.id())),
        );
        for c in [&mut own, &mut other] {
            let _ = c.kill();
            let _ = c.wait();
        }
        assert!(yes.contains("\"permissionDecision\":\"allow\""), "{yes}");
        assert!(
            not_own.contains("\"permissionDecision\":\"deny\""),
            "{not_own}"
        );
        assert!(plain.contains("\"response\":{}"), "{plain}");
        assert!(
            !mixed.contains("\"permissionDecision\":\"allow\""),
            "{mixed}"
        );
    }
}

#[cfg(test)]
mod v2_gate_tests {
    use super::*;
    use crate::plan::v2::grants::{Gate, gate_session, session_take_refused, ungate_session};

    /// A plan run's sessions get Claude Code's output cap through the command line's settings, beside an env that is
    /// there already (the Headroom address), and at the index-first limit.
    #[test]
    fn a_run_session_gets_the_output_cap_in_its_settings() {
        let mut s = json!({"env": {"ANTHROPIC_BASE_URL": "http://127.0.0.1:1"}});
        with_output_cap(&mut s);
        assert_eq!(s["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:1");
        assert_eq!(s["env"]["BASH_MAX_OUTPUT_LENGTH"], "12000");
        let mut empty = json!({});
        with_output_cap(&mut empty);
        assert_eq!(
            empty["env"]["BASH_MAX_OUTPUT_LENGTH"],
            BASH_OUTPUT_CAP.to_string()
        );
    }

    fn hook(tool: &str, input: Value) -> Value {
        json!({"callback_id": RULES_HOOK, "input": {"hook_event_name": "PreToolUse", "tool_name": tool,
            "tool_input": input}})
    }

    fn decision(line: &str) -> String {
        let v: Value = serde_json::from_str(line).unwrap();
        v["response"]["response"]["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    /// V-8: an agent writing to the plan file is refused, by the hook and by a permission request; the refusal is
    /// kept for the runner. A refusal names the grant that is missing.
    #[test]
    fn v8_the_plan_file_is_refused_and_the_gate_answers_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let plan = root.join("PLAN.md");
        let policies: Policies = Default::default();
        let refused: Refused = Default::default();
        gate_session("v2s", Gate::new(root, &plan), None);
        let (line, note) = by_hook(
            &policies,
            &refused,
            "v2s",
            "h1",
            &hook("Edit", json!({"file_path": plan})),
        );
        assert_eq!(decision(&line), "deny");
        assert!(line.contains("plan file"), "{line}");
        assert!(note.is_some());
        let (line, _) = by_hook(
            &policies,
            &refused,
            "v2s",
            "h2",
            &hook("Bash", json!({"command": "echo x >> PLAN.md"})),
        );
        assert_eq!(decision(&line), "deny");
        let (line, _) = by_hook(
            &policies,
            &refused,
            "v2s",
            "h3",
            &hook("Edit", json!({"file_path": root.join("src/a.rs")})),
        );
        assert_eq!(decision(&line), "allow");
        // A permission request is answered by the gate too, naming the missing grant.
        let ask = json!({"tool_name": "Bash", "input": {"command": "ssh othervm9 'systemctl restart nginx'"}});
        let (line, note) = by_policy(&policies, &refused, "v2s", "r1", &ask).unwrap();
        assert!(line.contains("\"deny\""), "{line}");
        assert!(line.contains("restart service nginx on othervm9"), "{line}");
        assert!(note.contains("runner gate"));
        assert_eq!(session_take_refused("v2s").len(), 3);
        assert_eq!(refused.lock().unwrap().get("v2s").map(|v| v.len()), Some(3));
        // Another session is not under the gate: the run rules answer it as before (none here).
        assert!(by_policy(&policies, &refused, "other", "r2", &ask).is_none());
        ungate_session("v2s");
        assert!(by_policy(&policies, &refused, "v2s", "r3", &ask).is_none());
    }

    /// PLAN-SLIM step 8: a whole read of a big project source file in a step session is answered with its outline
    /// (no refusal kept for the runner); a ranged read, a second whole read and a session outside a run pass.
    #[test]
    fn a_whole_read_of_a_big_file_in_a_step_session_answers_with_its_outline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut php = String::from("<?php\nclass Invoices {\n");
        for i in 0..60 {
            php.push_str(&format!("    public function total{i}($x) {{\n"));
            for _ in 0..8 {
                php.push_str(
                    "        $x = $x + 1; // ordinary code that makes the file long enough\n",
                );
            }
            php.push_str("    }\n");
        }
        php.push_str("}\n");
        std::fs::create_dir_all(root.join("inc")).unwrap();
        std::fs::write(root.join("inc/invoices.php"), &php).unwrap();
        let policies: Policies = Default::default();
        let refused: Refused = Default::default();
        gate_session("v2i", Gate::new(root, &root.join("PLAN.md")), None);
        let file = root.join("inc/invoices.php");
        let read =
            |id: &str, input: Value| by_hook(&policies, &refused, id, "h", &hook("Read", input));
        let (line, note) = read("v2i", json!({"file_path": file}));
        assert_eq!(decision(&line), "deny");
        assert!(
            line.contains("3-12  method total0") && line.contains("offset and limit"),
            "{line}"
        );
        assert!(note.is_none());
        assert!(session_take_refused("v2i").is_empty());
        // A ranged read passes; the same whole read again passes too.
        let (line, _) = read("v2i", json!({"file_path": file, "offset": 3, "limit": 40}));
        assert_ne!(decision(&line), "deny");
        let (line, _) = read("v2i", json!({"file_path": file}));
        assert_ne!(decision(&line), "deny");
        // dirova 2026-12-17: a big ranged read (offset 600, limit 491: 35.8k characters) is answered with the outline
        // of the lines it covers; the same read again goes through.
        let big = json!({"file_path": file, "offset": 100, "limit": 400});
        let (line, _) = read("v2i", big.clone());
        assert_eq!(decision(&line), "deny", "{line}");
        assert!(
            line.contains("Lines 100-499") && !line.contains("method total0\n"),
            "{line}"
        );
        let (line, _) = read("v2i", big);
        assert_ne!(decision(&line), "deny");
        // A big sed range through Bash, relative to a cd into the project, gets the outline once.
        let cmd = format!("cd {} && sed -n '1,500p' inc/invoices.php", root.display());
        let (line, _) = by_hook(
            &policies,
            &refused,
            "v2j",
            "h",
            &hook("Bash", json!({"command": cmd})),
        );
        assert_ne!(decision(&line), "deny", "not a step session");
        gate_session("v2j", Gate::new(root, &root.join("PLAN.md")), None);
        let (line, _) = by_hook(
            &policies,
            &refused,
            "v2j",
            "h",
            &hook("Bash", json!({"command": cmd})),
        );
        assert_eq!(decision(&line), "deny");
        assert!(line.contains("Lines 1-500"), "{line}");
        ungate_session("v2i");
        ungate_session("v2j");
    }
}

#[cfg(test)]
mod real_copy {
    /// Reads a chat from a copy of a real database (JAGNAR_DB_COPY, JAGNAR_CHAT) and says its size before and after.
    #[test]
    #[ignore]
    fn a_real_chat_with_screenshots_reads_small() {
        let (Ok(file), Ok(chat)) = (
            std::env::var("JAGNAR_DB_COPY"),
            std::env::var("JAGNAR_CHAT"),
        ) else {
            return;
        };
        let db = crate::store::Db::open(std::path::Path::new(&file)).unwrap();
        let t = std::time::Instant::now();
        let first: usize = super::session_events(&db, &chat)
            .unwrap()
            .iter()
            .map(String::len)
            .sum();
        let once = t.elapsed();
        let t = std::time::Instant::now();
        let again: usize = super::session_events(&db, &chat)
            .unwrap()
            .iter()
            .map(String::len)
            .sum();
        println!(
            "first read {first} bytes in {once:?}; again {again} bytes in {:?}",
            t.elapsed()
        );
        assert!(again < 2_000_000);
    }
}

#[cfg(test)]
mod resumable_tests {
    use super::claude_transcript_in;

    /// A plan step's session goes on with `--resume` only while Claude Code still has its transcript, in whichever
    /// project folder it keeps it.
    #[test]
    fn a_claude_transcript_is_found_in_any_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("projects").join("-Users-test-project");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("abc-123.jsonl"), "{}\n").unwrap();
        assert!(claude_transcript_in(Some(dir.path()), "abc-123"));
        assert!(!claude_transcript_in(Some(dir.path()), "abc-999"));
        assert!(!claude_transcript_in(None, "abc-123"));
        assert!(!claude_transcript_in(
            Some(&dir.path().join("missing")),
            "abc-123"
        ));
    }
}
