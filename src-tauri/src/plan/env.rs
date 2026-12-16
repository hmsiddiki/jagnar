//! What the plan runner needs from the world (24z R2a), as one trait: the project's files, Jagnar's snapshots, agent
//! turns, checks, run records, the Inbox, what a plan keeps between runs and the user's memory. The core answers it
//! (`CoreEnv`, used on the desktop and later in jagnar-master); the scenario tests answer it from memory
//! (`runner::fake`), so the run loop is tested end to end without a window, an agent or a disk.
//!
//! Built here on top of it: the memory slice a request gets and the planner call (a read-only turn whose final
//! answer is the result), both as the window did them.

use crate::agent::{AgentEvent, Usage};
use crate::checks::CheckResult;
use crate::inbox::{InboxItem, NewItem};
use crate::plan_data::Kind;
use crate::projects::ProjectSettings;
use crate::runs::RunRecord;
use crate::snapshots::{Changes, Taken};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct FileText {
    pub text: String,
    pub hash: String,
}

/// One message to an agent: a new session (no `session_id`) or the next turn of one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnRequest {
    pub session_id: Option<String>,
    pub prompt: String,
    pub model: String,
    /// The permission mode ("auto", "plan" for read-only, ...).
    pub mode: String,
    /// The agent ("claude-code", "jagnar", ...).
    pub agent: String,
    pub base_url: Option<String>,
    pub effort: Option<String>,
    pub lean: bool,
    pub index_tools: bool,
    pub browser_tools: bool,
    /// Given before the prompt (the memory slice, a work packet).
    pub context: Option<String>,
    /// The Jagnar agent's setup, with its keys filled in.
    pub setup: Option<String>,
    /// A new session's title in the agent list ("Decider: review step 3").
    pub title: Option<String>,
    /// 24y: a plan run's turn, its permission requests answered by the run rules (nobody is asked).
    pub ruled: bool,
    /// The plan file's own "Run rules" section.
    pub plan_rules: Option<crate::run_rules::RunRules>,
    /// More MCP servers for the session (runner v2: the step's runner tools): name and config entry.
    pub mcp_servers: Vec<(String, Value)>,
}

/// How a turn ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnEnd {
    pub session_id: String,
    /// The session's status at the end: "idle" (answered), "failed", "stopped", "ended".
    pub status: String,
    /// The session's cost so far (all its turns), US dollars.
    pub cost_usd: f64,
    /// The turn's final answer, when it gave one.
    pub result: Option<String>,
    /// The final answer was an error.
    pub is_error: bool,
    /// The session's totals so far (all its turns): tokens and the agent's working time.
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub duration_ms: i64,
    /// The session's cache-read tokens so far (all its turns; `input_tokens` counts cache writes).
    pub cache_read_tokens: i64,
    /// The runner ended the turn itself (`Flow::Stop` or `Flow::End`), not the agent.
    pub cut_short: bool,
}

/// What the runner wants while a turn runs, answered to every event and to every quiet second (`None`).
#[derive(Clone, Debug, PartialEq)]
pub enum Flow {
    /// Keep waiting; a turn that is over ends.
    Go,
    /// Keep waiting, also when the turn looks over (the agent stopped to read the owner's message and goes on).
    Hold,
    /// Send this message to the session now; it joins the turn (a pause, a handover, a stop request).
    Send(String),
    /// Stop the session and end the turn.
    Stop,
    /// End the turn and leave the session as it is.
    End,
}

/// How long a turn that sent a message mid-work waits at idle for the agent to read it and go on.
const IDLE_GRACE: Duration = Duration::from_millis(1500);

/// A session status that ends a turn.
pub fn turn_over(status: &str) -> bool {
    matches!(status, "idle" | "failed" | "stopped" | "ended")
}

/// Reads one agent line: the turn's final answer and whether it was an error.
pub fn result_of(line: &str) -> Option<(String, bool)> {
    let msg: Value = serde_json::from_str(line).ok()?;
    if msg.get("type")?.as_str()? != "result" {
        return None;
    }
    let text = msg
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some((
        text,
        msg.get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    ))
}

/// The text blocks of one agent line of type "assistant" (None for any other line or no text).
pub fn assistant_text(line: &str) -> Option<String> {
    let msg: Value = serde_json::from_str(line).ok()?;
    if msg.get("type")?.as_str()? != "assistant" {
        return None;
    }
    let text: String = msg["message"]["content"]
        .as_array()?
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    (!text.is_empty()).then_some(text)
}

/// The answer a turn gave: its result, unless a proxy that compresses context (Headroom) left a placeholder in it
/// ("<<ccr:…>>"); then the agent's last text, which holds the real words (PLAN-F 97a-2: the review's reason was only
/// a placeholder).
pub fn final_text(result: String, last_assistant: &str) -> String {
    if result.contains("<<ccr:") && !last_assistant.trim().is_empty() {
        last_assistant.to_string()
    } else {
        result
    }
}

pub trait RunEnv: Send + Sync {
    fn project_id(&self) -> &str;
    /// Why the run's agent cannot work on this machine (its program is not installed), or None.
    fn agent_missing(&self, _provider: &str) -> Option<String> {
        None
    }
    /// Milliseconds since 1970.
    fn now_ms(&self) -> i64;
    fn sleep(&self, d: Duration);

    // The project's files (paths from the project's folder).
    fn read(&self, path: &str) -> Result<FileText, String>;
    /// Writes a file; with `expected_hash`, only when nobody changed it since it was read. Answers the new hash.
    fn write(&self, path: &str, text: &str, expected_hash: Option<&str>) -> Result<String, String>;
    fn log_append(&self, path: &str, text: &str) -> Result<(), String>;
    /// Files changed at or after a moment (milliseconds), Jagnar's own folder left out.
    fn changed_since(&self, since_ms: i64) -> Result<Vec<String>, String>;

    // Jagnar's snapshots (git optional).
    fn snapshot_take(&self, also: &[String]) -> Result<Taken, String>;
    fn snapshot_changes(
        &self,
        before: &str,
        also: &[String],
        git: bool,
        skip: Option<&str>,
    ) -> Result<Changes, String>;
    /// Puts the files changed since snapshot `before` back as they were (24y Y3: a failed step undone); the plan's
    /// own files (the plan, its archive and logs) are left alone. Added files are moved into Jagnar's data folder.
    fn snapshot_undo(
        &self,
        _before: &str,
        _also: &[String],
        _plan_file: &str,
    ) -> Result<crate::snapshots::Undone, String> {
        Err("undo is not available here".into())
    }
    /// The run's return point (owner 2026-12-02): the start snapshot `snapshot` and the project's database are kept,
    /// so the whole run can be rewound in one action. Answers what was saved, in plain words.
    fn return_point_save(
        &self,
        _run_id: &str,
        _plan_file: &str,
        _snapshot: &str,
        _also: &[String],
    ) -> Result<String, String> {
        Err("return points are not available here".into())
    }
    /// The run ended: the files as it left them are recorded with its return point.
    fn return_point_close(&self, _run_id: &str) -> Result<(), String> {
        Ok(())
    }
    /// Processes listening on a TCP port now (step 64: the servers a step leaves running are stopped at its end).
    fn servers_listening(&self) -> Vec<crate::step_servers::Listener> {
        Vec::new()
    }
    /// Stops a server a step left running, only when it belongs to the run; answers whether it was stopped.
    fn stop_step_server(&self, _pid: u32) -> bool {
        false
    }
    /// The process listening on a local port, with its folder and command line (a copy-first run tells whether the
    /// owner's server serves the original project).
    fn server_on_port(&self, _port: u16) -> Option<crate::step_servers::ServedBy> {
        None
    }
    /// Puts the project on the plan's own branch (24y Y3, only after the user's yes); answers what was done.
    fn plan_branch(&self, _name: &str) -> Result<String, String> {
        Err("the project is not in a git repository".into())
    }
    /// Commits a finished step's files on the plan's branch; None when there was nothing to commit.
    fn commit_step(
        &self,
        _branch: &str,
        _paths: &[String],
        _message: &str,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// What the run rules say about a command the runner itself runs (a step's check, 24y Y4). Unlisted ones go
    /// ahead only in Auto, where the user gave the run room.
    fn rules_verdict(
        &self,
        _command: &str,
        _plan_rules: Option<&crate::run_rules::RunRules>,
        _mode: &str,
    ) -> crate::run_rules::Verdict {
        crate::run_rules::Verdict::Allow
    }
    /// A program of this name can be started here (a check written without backticks must name one).
    fn has_program(&self, name: &str) -> bool {
        crate::terminal::find_on_path(name).is_some()
    }

    /// Sends a message and waits until the turn is over. `on_event` hears every event (first the session as it
    /// started, so its id is known at once) and, while nothing comes, about once a second `None`; what it answers
    /// steers the turn.
    fn agent_turn(
        &self,
        req: &TurnRequest,
        on_event: &mut dyn FnMut(Option<&AgentEvent>) -> Flow,
    ) -> Result<TurnEnd, String>;
    fn agent_stop(&self, session_id: &str);
    /// What the run rules refused in a session since the last call (24y): the commands, for setting the step aside.
    fn agent_refused(&self, _session_id: &str) -> Vec<crate::run_rules::Refusal> {
        Vec::new()
    }

    /// Runs a command in the project's folder (the test command, a step's check).
    fn run_check(&self, command: &str, timeout: Duration) -> Result<CheckResult, String>;
    /// y9-1: the names of the project's secrets (never their values), for the check before a run.
    fn secret_names(&self) -> Vec<String> {
        Vec::new()
    }
    /// Y7: whether something answers on the address's port (the run's proxy).
    fn reachable(&self, url: &str) -> bool {
        super::health::reachable(url)
    }
    /// O1-K: the smart responses of this machine's knowledge release (none without one).
    fn known_responses(&self) -> Vec<crate::knowledge_pack::Response> {
        Vec::new()
    }
    /// Y7: the proxy Claude Code's own settings on this machine send it to, if any (headroom wrap sets one).
    fn agent_proxy(&self) -> Option<String> {
        crate::claude_update::settings_base_url()
    }
    /// Y8: free memory here in MB (a test build waits while it is low); None when it cannot be read.
    fn free_memory_mb(&self) -> Option<u64> {
        None
    }
    /// Y8: runs the project's test build recipe (build, start on fresh data, check, close).
    fn test_build(
        &self,
        _recipe: &crate::test_build::TestBuild,
        _stop: &dyn Fn() -> bool,
    ) -> CheckResult {
        CheckResult {
            ok: false,
            exit_code: None,
            timed_out: false,
            duration_ms: 0,
            output: "Test builds do not run here.".into(),
        }
    }
    /// What all agent sessions cost since a moment (seconds since 1970), for the monthly budget.
    fn usage_since(&self, since: i64) -> Result<Usage, String>;

    fn save_run(&self, id: &str, file: &str, status: &str, data: &str) -> Result<(), String>;
    fn list_runs(&self) -> Result<Vec<RunRecord>, String>;

    fn inbox_add(&self, item: &NewItem) -> Result<InboxItem, String>;
    /// The newest item with this key (a held step's question and its answer).
    fn inbox_by_key(&self, key: &str) -> Result<Option<InboxItem>, String>;
    /// Questions with this key are settled (the step got done, or it runs again).
    fn inbox_resolve(&self, key: &str) -> Result<bool, String>;

    fn plan_data_get(&self, file: &str, kind: Kind) -> Option<Value>;
    fn plan_data_set(&self, file: &str, kind: Kind, value: &Value) -> Result<(), String>;

    /// The part of the user's memory for a request, at most `budget` characters; None when nothing applies.
    fn memory_slice(&self, request: &str, budget: usize) -> Option<String>;

    /// The project's settings now (the test command, where plan step changes come from).
    fn project_settings(&self) -> Result<ProjectSettings, String>;
    /// Changes them (the owner's answer "Use Jagnar's snapshots" to the changes-from question).
    fn set_project_settings(&self, settings: &ProjectSettings) -> Result<(), String>;

    // Added for the run loop (24z R2c).
    /// A session's agent lines so far (its log, notes, a usage limit's reset time, its context size).
    fn session_lines(&self, session_id: &str) -> Vec<String>;
    /// A session's agent lines from line `from` on (the slim meter reads only what came after it last looked).
    fn session_lines_from(&self, session_id: &str, from: usize) -> Vec<String> {
        self.session_lines(session_id)
            .into_iter()
            .skip(from)
            .collect()
    }
    /// Whether a session can go on where it stopped: Jagnar still has it and its agent still has its conversation
    /// (Claude Code's transcript, or Jagnar's own agent's history). False when either is gone.
    fn session_resumable(&self, _session_id: &str) -> bool {
        false
    }
    /// Keeps a line of Jagnar's own in the session's stored events (what the runner told the owner in the step's
    /// chat), so the chat shows it when opened again later, not only while it is watched.
    fn keep_line(&self, session_id: &str, line: &str);
    /// The plan's private details (logins), kept in the credential store; empty when none or no store.
    fn plan_private(&self, file: &str) -> Vec<String>;
    /// The whole plan is done: its private details go.
    fn plan_private_clear(&self, file: &str);
    /// What this machine set up for local test certificates (local_trust), said once to the run; None when nothing.
    fn local_trust(&self) -> Option<String> {
        None
    }
    /// The headless test browser the runner's page checks and page proofs read with (None: they fail with "no test
    /// browser here").
    fn test_browser(&self) -> Option<Box<dyn crate::plan::v2::checks::PageReader + Send>> {
        None
    }
    /// The code index's outline of a file (empty when not indexed).
    fn outline(&self, path: &str) -> Vec<OutlineItem>;
    /// Definitions with this name in the code index.
    fn find_symbols(&self, name: &str) -> Vec<Location>;
    /// Asks Jagnar core's own models (the setup's, in order) for a decision; answers who answered and the text.
    fn free_decide(
        &self,
        setup: &str,
        system: &str,
        prompt: &str,
    ) -> Result<(String, String), String>;
    /// The latest runs of every project (what earlier runs taught about models).
    fn list_all_runs(&self, limit: usize) -> Result<Vec<RunRecord>, String>;

    // Project memory (PM, owner agreed 2026-11-21).
    /// PM a: the owner's answer about the project, kept in This project memory at once (it is theirs).
    fn memory_keep(&self, title: &str, body: &str) -> Result<(), String>;
    /// PM b + e: a fact a run learned, offered as a suggestion; its id, None when the memory has it already.
    fn memory_suggest(&self, title: &str, body: &str) -> Option<String>;
    /// PM b: the owner kept a run's suggestions (the Inbox's "Keep all"); how many became active.
    fn memory_approve(&self, ids: &[String]) -> usize;
    /// PM c: what the memory knows that applies to this project, one line per entry.
    fn project_memory(&self) -> Vec<String>;
    /// PM e: the project's plan notes files (every plan's FACTS.md), relative to the project.
    fn plan_fact_files(&self) -> Vec<String>;
}

use crate::plan::packet::{Location, OutlineItem};

/// Whether requests get the user's memory, and how much (Settings > Memory, sent with the run's start).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUse {
    pub on: bool,
    pub budget: usize,
}

/// The memory slice for a request, as the window's `memoryContext` gave it.
pub fn memory_context(env: &dyn RunEnv, memory: MemoryUse, request: &str) -> Option<String> {
    if !memory.on {
        return None;
    }
    env.memory_slice(request, memory.budget)
        .filter(|t| !t.is_empty())
}

/// A question to the planner (the decider's reviews, a rewrite into smaller steps, a finishing pass).
#[derive(Clone, Debug, Default)]
pub struct PlannerAsk {
    pub prompt: String,
    pub model: String,
    /// The session's title in the agent list ("Decider: review step 3").
    pub title: String,
    pub agent: String,
    pub base_url: Option<String>,
    pub effort: Option<String>,
    pub lean: bool,
    pub index_tools: bool,
    pub setup: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannerAnswer {
    pub text: String,
    pub cost_usd: f64,
    pub session_id: String,
    /// What the turn used (the session was new, so these are the turn's own).
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub duration_ms: i64,
}

/// Asks the planner and answers its final text. The session is read-only, gets the memory slice for the question,
/// and is stopped afterwards (as `planner.ask` in the window).
pub fn ask_planner(
    env: &dyn RunEnv,
    memory: MemoryUse,
    ask: &PlannerAsk,
    on_event: &mut dyn FnMut(&AgentEvent),
) -> Result<PlannerAnswer, String> {
    ask_planner_in(env, memory, ask, None, on_event)
}

/// As `ask_planner`, going on in an earlier read-only session when `session_id` names one (PLAN-SLIM step 6: one
/// checker session per step). The session is stopped after the turn either way.
pub fn ask_planner_in(
    env: &dyn RunEnv,
    memory: MemoryUse,
    ask: &PlannerAsk,
    session_id: Option<&str>,
    on_event: &mut dyn FnMut(&AgentEvent),
) -> Result<PlannerAnswer, String> {
    let req = TurnRequest {
        session_id: session_id.map(str::to_string),
        prompt: ask.prompt.clone(),
        model: ask.model.clone(),
        mode: "plan".into(),
        agent: ask.agent.clone(),
        base_url: ask.base_url.clone(),
        effort: ask.effort.clone(),
        lean: ask.lean,
        index_tools: ask.index_tools,
        browser_tools: false,
        context: memory_context(env, memory, &ask.prompt),
        setup: ask.setup.clone(),
        title: Some(ask.title.clone()).filter(|t| !t.is_empty()),
        ruled: false,
        plan_rules: None,
        mcp_servers: Vec::new(),
    };
    let end = env.agent_turn(&req, &mut |e| {
        if let Some(e) = e {
            on_event(e);
        }
        Flow::Go
    });
    if let Ok(e) = &end {
        env.agent_stop(&e.session_id);
    }
    let end = end?;
    let text = end.result.clone().unwrap_or_default();
    if end.is_error {
        return Err(if text.is_empty() {
            "The planner stopped with an error.".into()
        } else {
            text
        });
    }
    if end.status != "idle" && text.is_empty() {
        return Err("The planner did not finish.".into());
    }
    Ok(PlannerAnswer {
        text,
        cost_usd: end.cost_usd,
        session_id: end.session_id,
        input_tokens: end.input_tokens,
        output_tokens: end.output_tokens,
        cache_read_tokens: end.cache_read_tokens,
        duration_ms: end.duration_ms,
    })
}

// ---------- The core's answer ----------

/// Tells the windows (or a master's stream) about a change: the event name and its payload.
pub type Notify = std::sync::Arc<dyn Fn(&str, Value) + Send + Sync>;

/// The runner's world in the core: the database, the agents and the project's folder.
pub struct CoreEnv<'a> {
    pub db: crate::store::Db,
    pub agents: &'a crate::agent::Agents,
    pub indexes: &'a crate::index::Indexes,
    pub project: crate::projects::Project,
    pub notify: Notify,
    /// Copy-first: `project.path` is the copy and this is the real project (its return point is saved there).
    pub real_root: Option<std::path::PathBuf>,
    /// Copy-first: what Claude Code's Auto check is told about the copy (`copy_first::auto_mode_note`).
    pub scratch: Option<(String, String)>,
}

impl CoreEnv<'_> {
    fn root(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.project.path)
    }
}

impl RunEnv for CoreEnv<'_> {
    fn project_id(&self) -> &str {
        &self.project.id
    }

    fn agent_missing(&self, provider: &str) -> Option<String> {
        crate::agent::missing(provider)
    }

    fn now_ms(&self) -> i64 {
        crate::inbox::now_ms()
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }

    fn read(&self, path: &str) -> Result<FileText, String> {
        let f = crate::files::read_file(&self.root(), path)?;
        Ok(FileText {
            text: f.text,
            hash: f.hash,
        })
    }

    fn write(&self, path: &str, text: &str, expected_hash: Option<&str>) -> Result<String, String> {
        crate::files::write_file(&self.root(), path, text, expected_hash)
    }

    fn log_append(&self, path: &str, text: &str) -> Result<(), String> {
        crate::files::log_append(&self.root(), path, text)
    }

    fn changed_since(&self, since_ms: i64) -> Result<Vec<String>, String> {
        let since = std::time::UNIX_EPOCH + Duration::from_millis(since_ms.max(0) as u64);
        crate::files::changed_since(&self.root(), since, 500)
    }

    fn snapshot_take(&self, also: &[String]) -> Result<Taken, String> {
        crate::snapshots::take(&self.root(), also)
    }

    fn snapshot_changes(
        &self,
        before: &str,
        also: &[String],
        git: bool,
        skip: Option<&str>,
    ) -> Result<Changes, String> {
        let skip = skip.unwrap_or("");
        crate::snapshots::changes(&self.root(), before, also, git, &|p| {
            !skip.is_empty() && p == skip
        })
    }

    fn snapshot_undo(
        &self,
        before: &str,
        also: &[String],
        plan_file: &str,
    ) -> Result<crate::snapshots::Undone, String> {
        let logs = super::guidance::log_dir(plan_file);
        crate::snapshots::undo(&self.root(), before, also, &|p| {
            super::finishing::is_plan_file(p, plan_file, &logs)
        })
    }

    fn return_point_save(
        &self,
        run_id: &str,
        plan_file: &str,
        snapshot: &str,
        also: &[String],
    ) -> Result<String, String> {
        // Copy-first: the return point is the real project's, taken now (the run's snapshot is the copy's).
        let (root, snap) = match &self.real_root {
            Some(real) => (real.clone(), crate::snapshots::take(real, also)?.id),
            None => (self.root(), snapshot.to_string()),
        };
        crate::return_points::save(&root, run_id, plan_file, &snap, also)
            .map(|p| crate::return_points::said(&p))
    }

    fn return_point_close(&self, run_id: &str) -> Result<(), String> {
        crate::return_points::close(self.real_root.as_deref().unwrap_or(&self.root()), run_id)
    }

    fn servers_listening(&self) -> Vec<crate::step_servers::Listener> {
        crate::step_servers::listening()
    }

    fn stop_step_server(&self, pid: u32) -> bool {
        crate::own_process::started_by_run(pid, &self.root()) && crate::step_servers::stop(pid)
    }

    fn server_on_port(&self, port: u16) -> Option<crate::step_servers::ServedBy> {
        crate::step_servers::served_by(port)
    }

    fn plan_branch(&self, name: &str) -> Result<String, String> {
        crate::git::to_plan_branch(&self.root(), name)
    }

    fn commit_step(
        &self,
        branch: &str,
        paths: &[String],
        message: &str,
    ) -> Result<Option<String>, String> {
        crate::git::commit_step(&self.root(), branch, paths, message)
    }

    fn rules_verdict(
        &self,
        command: &str,
        plan_rules: Option<&crate::run_rules::RunRules>,
        mode: &str,
    ) -> crate::run_rules::Verdict {
        use crate::run_rules::{Policy, Unlisted, Verdict};
        let mut project = self.project.clone();
        if let Ok(s) = self.project_settings() {
            project.settings = s;
        }
        let policy = Policy::new(&project, plan_rules)
            .in_mode(mode, true)
            .with_vars(crate::secrets::env(&project.id));
        match policy.command(command) {
            Verdict::Unlisted if policy.unlisted() == Unlisted::Allow => Verdict::Allow,
            v => v,
        }
    }

    fn agent_turn(
        &self,
        req: &TurnRequest,
        on_event: &mut dyn FnMut(Option<&AgentEvent>) -> Flow,
    ) -> Result<TurnEnd, String> {
        use std::sync::mpsc::RecvTimeoutError;
        let (tx, rx) = std::sync::mpsc::channel::<AgentEvent>();
        // Only the session's sinks hold the sender: when the agent's process is gone, the channel closes.
        let tx = std::sync::Arc::new(tx);
        let weak = std::sync::Arc::downgrade(&tx);
        let agent = if req.agent.is_empty() {
            "claude-code"
        } else {
            &req.agent
        };
        // 24y: a run's turn is answered by the run rules (the settings as they are now, the plan's section winning),
        // handed to the session as it starts, so they hold from its first tool call.
        let policy = req.ruled.then(|| {
            let mut project = self.project.clone();
            if let Ok(s) = self.project_settings() {
                project.settings = s;
            }
            // In Auto the user gave the agent room: only the never-lists hold, the rest is its judgement.
            std::sync::Arc::new(
                crate::run_rules::Policy::new(&project, req.plan_rules.as_ref())
                    .in_mode(&req.mode, agent == crate::agent::OWN_AGENT)
                    // The values the session gets in its environment (agent.rs), for fetches that name one.
                    .with_vars(crate::secrets::env(&project.id))
                    .with_scratch(self.scratch.clone()),
            )
        });
        let send = |tx: std::sync::Arc<std::sync::mpsc::Sender<AgentEvent>>,
                    session_id: Option<&str>,
                    prompt: &str,
                    context: Option<&str>| {
            self.agents.start_with_servers(
                &self.db,
                &self.project,
                session_id,
                prompt,
                &req.model,
                &req.mode,
                req.base_url.as_deref(),
                req.effort.as_deref(),
                req.lean,
                req.index_tools,
                req.browser_tools,
                context,
                &[],
                agent,
                req.setup.as_deref(),
                policy.clone(),
                Some(crate::sink::Sink::new(move |e| tx.send(e).is_ok())),
                &req.mcp_servers,
                None,
            )
        };
        let started = send(
            tx,
            req.session_id.as_deref(),
            &req.prompt,
            req.context.as_deref(),
        )?;
        if let Some(title) = &req.title {
            let _ = crate::agent::rename(&self.db, &started.id, title);
        }
        // Followed by this turn until it ends: idle to the chat is not idle to the run (F28).
        self.agents.hold(&started.id, true);
        // Requests that came before the session's id was known are answered now too.
        if policy.is_some() {
            self.agents
                .set_policy(&self.db, &started.id, policy.clone());
        }
        // A read-only turn (the judge, a reviewer, the planner): nobody is there to answer its permission requests, so
        // they are answered at once (lanes plan step 12).
        if !req.ruled {
            self.agents.set_reader(&self.db, &started.id, true);
        }
        let mut end = TurnEnd {
            session_id: started.id.clone(),
            status: started.status.clone(),
            cost_usd: started.cost_usd,
            input_tokens: started.input_tokens,
            output_tokens: started.output_tokens,
            duration_ms: started.duration_ms,
            cache_read_tokens: started.cache_read_tokens,
            ..Default::default()
        };
        let mut flow = on_event(Some(&AgentEvent::Session {
            session: Box::new(started),
        }));
        let mut last_said = String::new();
        // A message sent while the agent worked (the owner's words): Jagnar's own agent may read it only after it
        // went idle, and work on. The turn then waits a moment at idle, so that work is followed and answered by the
        // run rules, not left behind with nobody listening (2026-11-28: step 2 found the session busy and failed).
        let mut sent_during = false;
        let mut idle_since: Option<std::time::Instant> = None;
        // Events until the turn is over; a closed channel means the session's process is gone.
        loop {
            match flow {
                Flow::Go | Flow::Hold => {}
                Flow::Send(text) => {
                    // A message that cannot be sent (the agent just ended) changes nothing: its end comes as an event.
                    if let Some(tx) = weak.upgrade() {
                        sent_during |= !turn_over(&end.status);
                        let _ = send(tx, Some(&end.session_id), &text, None);
                    }
                }
                Flow::Stop => {
                    self.agents.stop(&end.session_id);
                    crate::agent::mark_stopped(&self.db, &end.session_id);
                    end.status = "stopped".into();
                    end.cut_short = true;
                    break;
                }
                Flow::End => {
                    end.cut_short = true;
                    break;
                }
            }
            let event = match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(e) => e,
                Err(RecvTimeoutError::Timeout) => {
                    if idle_since.is_some_and(|t| t.elapsed() >= IDLE_GRACE) {
                        break;
                    }
                    flow = on_event(None);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    if !turn_over(&end.status) {
                        end.status = "ended".into();
                    }
                    break;
                }
            };
            flow = on_event(Some(&event));
            match &event {
                AgentEvent::Line { line } => {
                    if let Some(text) = assistant_text(line) {
                        last_said = text;
                    }
                    if let Some((text, is_error)) = result_of(line) {
                        end.result = Some(final_text(text, &last_said));
                        end.is_error = is_error;
                    }
                }
                AgentEvent::Session { session } => {
                    end.status = session.status.clone();
                    end.cost_usd = session.cost_usd;
                    end.input_tokens = session.input_tokens;
                    end.output_tokens = session.output_tokens;
                    end.duration_ms = session.duration_ms;
                    end.cache_read_tokens = session.cache_read_tokens;
                    // What the runner answered to the end still counts (it may keep waiting: an interrupt).
                    if turn_over(&session.status) && flow == Flow::Go {
                        if sent_during && session.status == "idle" && idle_since.is_none() {
                            idle_since = Some(std::time::Instant::now());
                            continue;
                        }
                        if idle_since.is_none() || session.status != "idle" {
                            break;
                        }
                    } else if !turn_over(&session.status) {
                        // Working again (it read the waiting message): followed to its next end.
                        idle_since = None;
                    }
                }
                AgentEvent::Exit { .. } => {
                    if !turn_over(&end.status) {
                        end.status = "ended".into();
                    }
                    break;
                }
                AgentEvent::Error { .. } | AgentEvent::Handover { .. } => {}
            }
        }
        self.agents.hold(&end.session_id, false);
        // The turn is over: the user answers this session's requests again (the next run turn sets the rules anew).
        if req.ruled {
            self.agents.set_policy(&self.db, &end.session_id, None);
        } else {
            self.agents.set_reader(&self.db, &end.session_id, false);
        }
        Ok(end)
    }

    fn agent_stop(&self, session_id: &str) {
        self.agents.stop(session_id);
    }

    fn agent_refused(&self, session_id: &str) -> Vec<crate::run_rules::Refusal> {
        self.agents.take_refused(session_id)
    }

    fn run_check(&self, command: &str, timeout: Duration) -> Result<CheckResult, String> {
        crate::checks::run_like_agent(&self.root(), command, timeout)
    }

    fn free_memory_mb(&self) -> Option<u64> {
        crate::machine::free_ram_bytes().map(|b| b / (1024 * 1024))
    }

    fn secret_names(&self) -> Vec<String> {
        crate::secrets::names(&self.project.id)
    }

    fn test_build(
        &self,
        recipe: &crate::test_build::TestBuild,
        stop: &dyn Fn() -> bool,
    ) -> CheckResult {
        let dirs = crate::test_build::dirs(&crate::paths::data_dir(), &self.project.id);
        crate::test_build::run(&self.root(), recipe, &dirs, stop)
    }

    fn usage_since(&self, since: i64) -> Result<Usage, String> {
        crate::agent::usage_since(&self.db, since)
    }

    fn save_run(&self, id: &str, file: &str, status: &str, data: &str) -> Result<(), String> {
        crate::runs::save(&self.db, &self.project.id, id, file, status, data)
    }

    fn list_runs(&self) -> Result<Vec<RunRecord>, String> {
        crate::runs::list(&self.db, &self.project.id)
    }

    fn inbox_add(&self, item: &NewItem) -> Result<InboxItem, String> {
        let (added, new) = crate::inbox::add_new(&self.db, item)?;
        // `new`: not an update of an item with the same key (the desktop shows a notification only then).
        (self.notify)(
            "jagnar-inbox",
            serde_json::json!({"change": "add", "item": added, "new": new}),
        );
        Ok(added)
    }

    fn inbox_by_key(&self, key: &str) -> Result<Option<InboxItem>, String> {
        Ok(crate::inbox::list(&self.db)?
            .into_iter()
            .filter(|i| i.key.as_deref() == Some(key))
            .max_by_key(|i| i.at))
    }

    fn inbox_resolve(&self, key: &str) -> Result<bool, String> {
        let gone = crate::inbox::resolve(&self.db, key)?;
        if gone {
            (self.notify)(
                "jagnar-inbox",
                serde_json::json!({"change": "resolve", "item": null}),
            );
        }
        Ok(gone)
    }

    fn plan_data_get(&self, file: &str, kind: Kind) -> Option<Value> {
        crate::plan_data::get(&self.db, &self.project.id, file, kind)
            .ok()
            .flatten()
    }

    fn plan_data_set(&self, file: &str, kind: Kind, value: &Value) -> Result<(), String> {
        let kept = crate::plan_data::set(&self.db, &self.project.id, file, kind, value)?;
        (self.notify)(
            "jagnar-plan-data",
            serde_json::json!({"project_id": self.project.id, "file": file, "kind": kind, "value": kept.map(|e| e.value)}),
        );
        Ok(())
    }

    fn project_settings(&self) -> Result<ProjectSettings, String> {
        Ok(crate::projects::get(&self.db, &self.project.id)?.settings)
    }

    fn set_project_settings(&self, settings: &ProjectSettings) -> Result<(), String> {
        let now = crate::projects::get(&self.db, &self.project.id)?;
        crate::projects::update(&self.db, &now.id, &now.name, settings).map(|_| ())
    }

    fn memory_slice(&self, request: &str, budget: usize) -> Option<String> {
        crate::memory::slice(&self.db, Some(&self.project.id), request, budget, true)
            .ok()
            .map(|s| s.text)
    }

    fn memory_keep(&self, title: &str, body: &str) -> Result<(), String> {
        crate::memory::keep_owner_fact(&self.db, &self.project.id, title, body).map(|_| ())
    }

    fn memory_suggest(&self, title: &str, body: &str) -> Option<String> {
        crate::memory::suggest_fact(&self.db, &self.project.id, title, body)
            .ok()
            .flatten()
            .map(|e| e.id)
    }

    fn memory_approve(&self, ids: &[String]) -> usize {
        crate::memory::approve(&self.db, ids)
    }

    fn project_memory(&self) -> Vec<String> {
        crate::memory::project_lines(&self.db, &self.project.id, 3000)
    }

    fn plan_fact_files(&self) -> Vec<String> {
        let dir = self.root().join(".jagnar/plan-logs");
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().join("FACTS.md").is_file())
                    .map(|e| {
                        format!(
                            ".jagnar/plan-logs/{}/FACTS.md",
                            e.file_name().to_string_lossy()
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    fn session_lines(&self, session_id: &str) -> Vec<String> {
        crate::agent::session_events(&self.db, session_id).unwrap_or_default()
    }

    fn session_lines_from(&self, session_id: &str, from: usize) -> Vec<String> {
        crate::agent::session_events_from(&self.db, session_id, from as i64).unwrap_or_default()
    }

    fn session_resumable(&self, session_id: &str) -> bool {
        crate::agent::resumable(&self.db, session_id)
    }

    fn known_responses(&self) -> Vec<crate::knowledge_pack::Response> {
        crate::knowledge_pack::responses(&self.db)
    }

    fn keep_line(&self, session_id: &str, line: &str) {
        crate::agent::append_event(&self.db, session_id, line);
    }

    fn plan_private(&self, file: &str) -> Vec<String> {
        crate::secrets::plan_private(&self.project.id, file)
    }

    fn plan_private_clear(&self, file: &str) {
        let _ = crate::secrets::plan_private_clear(&self.project.id, file);
    }

    fn local_trust(&self) -> Option<String> {
        crate::local_trust::active().then(|| crate::local_trust::SAID.to_string())
    }

    fn test_browser(&self) -> Option<Box<dyn crate::plan::v2::checks::PageReader + Send>> {
        // Started on the first page check, not before.
        Some(Box::new(crate::plan::v2::checks::HeadlessPage::new()))
    }

    fn outline(&self, path: &str) -> Vec<OutlineItem> {
        self.indexes
            .with(&self.root(), |idx| {
                idx.outline(path)
                    .unwrap_or_default()
                    .iter()
                    .map(|s| OutlineItem {
                        name: s.name.clone(),
                        kind: s.kind.to_string(),
                        line: s.line as i64,
                        container: s.container.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn find_symbols(&self, name: &str) -> Vec<Location> {
        self.indexes
            .with(&self.root(), |idx| {
                idx.find(name, None, 80)
                    .into_iter()
                    .map(|f| Location {
                        name: f.symbol.name,
                        kind: f.symbol.kind.to_string(),
                        path: f.path,
                        line: f.symbol.line as i64,
                        container: f.symbol.container,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn free_decide(
        &self,
        setup: &str,
        system: &str,
        prompt: &str,
    ) -> Result<(String, String), String> {
        let setup: crate::brain::Setup = serde_json::from_str(setup).map_err(|e| e.to_string())?;
        crate::brain::decide(&setup, system, prompt)
    }

    fn list_all_runs(&self, limit: usize) -> Result<Vec<RunRecord>, String> {
        crate::runs::list_all(&self.db, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placeholder_result_gives_way_to_the_agents_last_text() {
        let line = serde_json::json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "{\"ok\": false, \"why\": \"the diff is empty\"}"}, {"type": "tool_use"}]}})
        .to_string();
        let said = assistant_text(&line).unwrap();
        assert_eq!(said, "{\"ok\": false, \"why\": \"the diff is empty\"}");
        let hidden = "{\"ok\":false,\"why\":\"<<ccr:d244e686c105,string,349B>>\"}".to_string();
        assert_eq!(final_text(hidden.clone(), &said), said);
        assert_eq!(final_text(hidden.clone(), ""), hidden);
        assert_eq!(final_text("{\"ok\":true}".into(), &said), "{\"ok\":true}");
        assert_eq!(assistant_text("{\"type\":\"user\"}"), None);
    }
}
