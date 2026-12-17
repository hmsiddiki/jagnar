//! A world from memory for driving the plan runner in tests (ported from `src/lib/stores/testing/fakeCore.ts`):
//! project files, Jagnar's snapshots, agent turns run by a script, checks, run records, the Inbox, plan data and
//! project settings. The clock only moves when asked to wait, so limit waits take no time.

use crate::agent::{AgentEvent, Usage};
use crate::checks::CheckResult;
use crate::inbox::{InboxItem, NewItem};
use crate::plan::env::{FileText, Flow, RunEnv, TurnEnd, TurnRequest};
use crate::plan_data::Kind;
use crate::projects::ProjectSettings;
use crate::runs::RunRecord;
use crate::snapshots::{Change, Changes, Taken};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the scripted agent sees of one turn.
pub struct AgentCall<'a> {
    pub prompt: &'a str,
    pub model: &'a str,
    pub agent: &'a str,
    pub mode: &'a str,
    pub title: Option<&'a str>,
    pub session_id: &'a str,
    /// Turns sent to this session so far (1 = the first).
    pub turn: u32,
    pub env: &'a FakeEnv,
    /// Y10 d1: the turn was given leave to delete files inside the project.
    pub delete_inside: bool,
}

/// How the scripted turn ended (defaults: idle, $0.01, no final answer). Each turn adds 1000 input and 100 output
/// tokens (and 5000 read from the cache) and 2 seconds of work to its session.
#[derive(Clone, Debug, Default)]
pub struct AgentReply {
    pub status: Option<&'static str>,
    pub cost: Option<f64>,
    pub result: Option<String>,
    pub is_error: bool,
    /// Agent lines sent before the end (a usage line, say).
    pub lines: Vec<String>,
    /// Quiet seconds before the end (the clock moves one second each).
    pub ticks: u32,
    /// Held at its end, the session starts its next turn by itself after this many quiet seconds (a background
    /// command of the agent finished); the next prompt is WOKE.
    pub wake_after: Option<u32>,
}

/// The prompt of a turn the stand-in session started by itself (`AgentReply::wake_after`).
pub const WOKE: &str = "(background command finished)";

type AgentScript = Arc<dyn Fn(&AgentCall) -> AgentReply + Send + Sync>;
type CheckScript = Arc<dyn Fn(&str) -> (bool, String) + Send + Sync>;
type DecideScript = Arc<dyn Fn(&str) -> Result<(String, String), String> + Send + Sync>;
type TickScript = Arc<dyn Fn(&FakeEnv) + Send + Sync>;

#[derive(Clone)]
struct File {
    text: String,
    hash: String,
    at: i64,
}

#[derive(Default)]
struct World {
    files: BTreeMap<String, File>,
    snapshots: HashMap<String, BTreeMap<String, String>>,
    turns: HashMap<String, u32>,
    costs: HashMap<String, f64>,
    stopped: Vec<String>,
    /// Messages sent into running turns: session and text.
    sent: Vec<(String, String)>,
    /// Per session: input tokens, output tokens, working milliseconds, cache-read tokens.
    tokens: HashMap<String, (i64, i64, i64, i64)>,
    runs: BTreeMap<String, RunRecord>,
    settings: ProjectSettings,
    calls: Vec<String>,
    prompts: Vec<(String, String)>,
    requests: Vec<TurnRequest>,
    /// Agent lines per session (what `session_lines` answers).
    lines: HashMap<String, Vec<String>>,
    /// The plan's private details.
    private: Vec<String>,
    /// What the run rules refused per session (24y), as the core's agents keep it.
    refused: HashMap<String, Vec<crate::run_rules::Refusal>>,
    /// Servers listening now (step 64) and the ones the runner stopped.
    listeners: Vec<crate::step_servers::Listener>,
    servers_stopped: Vec<u32>,
    /// What serves a port (a server the owner keeps running, with its folder).
    served: HashMap<u16, crate::step_servers::ServedBy>,
    n: u64,
    clock: i64,
}

pub struct FakeEnv {
    w: Mutex<World>,
    /// The Inbox and plan data are the real modules on a database in memory (their rules are the real ones).
    db: crate::store::Db,
    agent: Mutex<AgentScript>,
    checks: Mutex<CheckScript>,
    /// A core whose diff sees nothing (what git did in a folder it ignores, PLAN-F 2026-11-14).
    pub blind_diff: Mutex<bool>,
    /// Plan folders no git repository sees (reported with each snapshot).
    pub git_blind: Mutex<Vec<String>>,
    /// What the memory slice answers (None: nothing applies).
    pub memory: Mutex<Option<String>>,
    /// Why the agent cannot work here (None: it is installed).
    pub missing_agent: Mutex<Option<String>>,
    /// The free models' answers to a decision (by its prompt); none: no free models.
    decide: Mutex<Option<DecideScript>>,
    /// Called each quiet second of a turn (the owner acting while the agent works or waits).
    on_tick: Mutex<Option<TickScript>>,
    /// The project is a git repository (24y Y3: the plan's branch and its commits are recorded, not made).
    pub git: Mutex<bool>,
    /// The branch the plan's work is on, and the commits made there: message and files.
    pub branch: Mutex<Option<String>>,
    pub commits: Mutex<Vec<(String, Vec<String>)>>,
    /// Undos asked for: the snapshot each went back to.
    pub undos: Mutex<Vec<String>>,
    /// Commands the run rules refuse when the runner would run them (a step's check).
    pub never: Mutex<Vec<String>>,
    /// Y7: whether the proxy answers, one per look (the last one stays); empty: it always does.
    pub up: Mutex<Vec<bool>>,
    /// Y7: the proxy Claude Code's settings name here (none by default).
    pub proxy: Mutex<Option<String>>,
    /// The test browser's page text (None: no test browser here).
    pub page_text: Mutex<Option<String>>,
    /// Y8: free memory answers in MB, one per look (the last one stays); empty: it cannot be read.
    pub free_mb: Mutex<Vec<u64>>,
    /// Y8: the test build recipes run, in order.
    pub test_builds: Mutex<Vec<crate::test_build::TestBuild>>,
    /// O1-K: the knowledge release's smart responses here (empty: the release in JAGNAR_TEST_KNOWLEDGE, if any).
    pub responses: Mutex<Vec<crate::knowledge_pack::Response>>,
    /// What new session ids start with ("s": s1, s2 ...). Tests that look at a session's gate (a table shared by the
    /// whole process) give their own, so tests running at the same time never share a session id.
    pub session_prefix: Mutex<String>,
    /// The plan's judge (a turn titled "Judge: ...") answers by itself when the script gives it no judge answer (step
    /// 52b: a run never goes on without its judge). Tests of a silent or unreadable judge set this: the script's
    /// judge replies then go as they are.
    pub judge_silent: Mutex<bool>,
    /// Sessions whose conversation is gone (the agent cannot go on in them); every other session it started can.
    pub gone_sessions: Mutex<Vec<String>>,
}

impl Default for FakeEnv {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeEnv {
    /// The project's memory entries (active and suggested), as the real module keeps them.
    pub fn memory_entries(&self) -> Vec<crate::memory::Entry> {
        crate::memory::list(&self.db, Some("p1"), true).unwrap_or_default()
    }

    pub fn new() -> Self {
        FakeEnv {
            w: Mutex::new(World {
                clock: 1_800_000_000_000,
                ..Default::default()
            }),
            db: crate::store::Db::open_in_memory().expect("in-memory database"),
            agent: Mutex::new(Arc::new(|_| AgentReply::default())),
            checks: Mutex::new(Arc::new(|_| (true, String::new()))),
            blind_diff: Mutex::new(false),
            git_blind: Mutex::new(Vec::new()),
            missing_agent: Mutex::new(None),
            memory: Mutex::new(None),
            decide: Mutex::new(None),
            on_tick: Mutex::new(None),
            git: Mutex::new(false),
            branch: Mutex::new(None),
            commits: Mutex::new(Vec::new()),
            undos: Mutex::new(Vec::new()),
            never: Mutex::new(Vec::new()),
            up: Mutex::new(Vec::new()),
            proxy: Mutex::new(None),
            page_text: Mutex::new(None),
            free_mb: Mutex::new(Vec::new()),
            test_builds: Mutex::new(Vec::new()),
            responses: Mutex::new(Vec::new()),
            session_prefix: Mutex::new("s".into()),
            judge_silent: Mutex::new(false),
            gone_sessions: Mutex::new(Vec::new()),
        }
    }

    fn w(&self) -> std::sync::MutexGuard<'_, World> {
        self.w.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds a line to a session's stored lines, as the agent would have written it.
    pub fn add_session_line(&self, session_id: &str, line: &str) {
        self.w()
            .lines
            .entry(session_id.to_string())
            .or_default()
            .push(line.to_string());
    }

    /// The scripted agent: edits files through `call.env`, answers how the turn ended.
    pub fn set_agent(&self, f: impl Fn(&AgentCall) -> AgentReply + Send + Sync + 'static) {
        *self.agent.lock().unwrap() = Arc::new(f);
    }

    /// The free models answer decisions: who answered and the text, by the prompt.
    pub fn set_decide(
        &self,
        f: impl Fn(&str) -> Result<(String, String), String> + Send + Sync + 'static,
    ) {
        *self.decide.lock().unwrap() = Some(Arc::new(f));
    }

    /// What happens each quiet second of a turn.
    pub fn set_tick(&self, f: impl Fn(&FakeEnv) + Send + Sync + 'static) {
        *self.on_tick.lock().unwrap() = Some(Arc::new(f));
    }

    /// One quiet second: the clock moves, then the tick script runs.
    fn tick(&self) {
        self.w().clock += 1000;
        let f = self.on_tick.lock().unwrap().clone();
        if let Some(f) = f {
            f(self);
        }
    }

    /// The test command's answer: passed, and its output.
    pub fn set_checks(&self, f: impl Fn(&str) -> (bool, String) + Send + Sync + 'static) {
        *self.checks.lock().unwrap() = Arc::new(f);
    }

    pub fn set_settings(&self, s: ProjectSettings) {
        self.w().settings = s;
    }

    pub fn put(&self, path: &str, text: &str) {
        let mut w = self.w();
        w.n += 1;
        w.clock += 1;
        let (hash, at) = (format!("h{}", w.n), w.clock);
        w.files.insert(
            path.into(),
            File {
                text: text.into(),
                hash,
                at,
            },
        );
    }

    pub fn text(&self, path: &str) -> String {
        self.w()
            .files
            .get(path)
            .map(|f| f.text.clone())
            .unwrap_or_default()
    }

    /// Ticks (or marks) a step by its number in a plan file, as an agent does.
    /// The run rules refused a command in a session (24y): never (with why) or only not listed (empty why).
    pub fn refuse(&self, session_id: &str, what: &str, never: &str) {
        self.w()
            .refused
            .entry(session_id.into())
            .or_default()
            .push(crate::run_rules::Refusal {
                what: what.into(),
                never: never.into(),
            });
    }

    pub fn mark(&self, file: &str, number: &str, status: char) {
        let line = Regex::new(&format!(
            r"^ ?- \[[ xX!-]\] \*\*{}\.\s",
            regex::escape(number)
        ))
        .unwrap();
        let text = self.text(file);
        let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
        let i = lines
            .iter()
            .position(|l| line.is_match(l))
            .unwrap_or_else(|| panic!("fake env: step {number} is not in {file}"));
        let at = lines[i].find('[').unwrap() + 1;
        lines[i].replace_range(at..at + 1, &status.to_string());
        self.put(file, &lines.join("\n"));
    }

    /// Every command the runner used, in order.
    pub fn calls(&self) -> Vec<String> {
        self.w().calls.clone()
    }

    /// A scripted step starts a server on a port (step 64).
    pub fn listen(&self, pid: u32, port: u16) {
        self.w()
            .listeners
            .push(crate::step_servers::Listener { pid, port });
    }

    /// A server the owner keeps running serves `port` from its folder (copy-first runs).
    pub fn serve_folder(&self, port: u16, served: crate::step_servers::ServedBy) {
        self.w().served.insert(port, served);
    }

    /// The servers the runner stopped, in order.
    pub fn servers_stopped(&self) -> Vec<u32> {
        self.w().servers_stopped.clone()
    }

    /// Prompts sent to agents, in order: (model, prompt).
    pub fn prompts(&self) -> Vec<(String, String)> {
        self.w().prompts.clone()
    }

    /// Every turn request, in order.
    pub fn requests(&self) -> Vec<TurnRequest> {
        self.w().requests.clone()
    }

    pub fn stopped(&self) -> Vec<String> {
        self.w().stopped.clone()
    }

    /// Messages sent into running turns, in order: (session, text).
    pub fn sent(&self) -> Vec<(String, String)> {
        self.w().sent.clone()
    }

    pub fn inbox(&self) -> Vec<InboxItem> {
        crate::inbox::list(&self.db).unwrap_or_default()
    }

    /// The owner answers an open Inbox question (by its key).
    pub fn answer(&self, key: &str, answer: Value) {
        crate::inbox::answer_key(&self.db, key, &answer, "owner").unwrap();
    }
    pub fn runs(&self) -> Vec<RunRecord> {
        self.w().runs.values().cloned().collect()
    }

    /// Gives the plan private details (a login the owner added).
    pub fn set_private(&self, details: &[&str]) {
        self.w().private = details.iter().map(|d| d.to_string()).collect();
    }

    pub fn settings(&self) -> ProjectSettings {
        self.w().settings.clone()
    }

    fn own(path: &str) -> bool {
        !path.starts_with(".jagnar/")
    }

    fn call(&self, name: &str) {
        self.w().calls.push(name.into());
    }

    fn take(&self) -> Taken {
        let mut w = self.w();
        w.n += 1;
        let id = format!("snap{}", w.n);
        let files: BTreeMap<String, String> = w
            .files
            .iter()
            .filter(|(p, _)| Self::own(p))
            .map(|(p, f)| (p.clone(), f.text.clone()))
            .collect();
        let count = files.len();
        w.snapshots.insert(id.clone(), files);
        drop(w);
        Taken {
            id,
            files: count,
            stored: 0,
            truncated: false,
            ms: 0,
            git_blind: self.git_blind.lock().unwrap().clone(),
        }
    }
}

impl RunEnv for FakeEnv {
    fn project_id(&self) -> &str {
        "p1"
    }

    fn test_browser(&self) -> Option<Box<dyn crate::plan::v2::checks::PageReader + Send>> {
        let text = self.page_text.lock().unwrap().clone()?;
        Some(Box::new(FakePage(text)))
    }

    fn agent_missing(&self, _provider: &str) -> Option<String> {
        self.missing_agent.lock().unwrap().clone()
    }

    fn now_ms(&self) -> i64 {
        self.w().clock
    }

    fn sleep(&self, d: Duration) {
        self.w().clock += d.as_millis() as i64;
    }

    fn read(&self, path: &str) -> Result<FileText, String> {
        self.call("files_read");
        let w = self.w();
        let f = w
            .files
            .get(path)
            .ok_or_else(|| format!("{path} cannot be found."))?;
        Ok(FileText {
            text: f.text.clone(),
            hash: f.hash.clone(),
        })
    }

    fn write(&self, path: &str, text: &str, expected_hash: Option<&str>) -> Result<String, String> {
        self.call("files_write");
        if let (Some(want), Some(f)) = (expected_hash, self.w().files.get(path))
            && f.hash != want
        {
            return Err(format!("{path} changed on disk since it was read."));
        }
        self.put(path, text);
        Ok(self.w().files[path].hash.clone())
    }

    fn log_append(&self, path: &str, text: &str) -> Result<(), String> {
        self.call("files_log_append");
        let now = self.text(path);
        self.put(path, &format!("{now}{text}"));
        Ok(())
    }

    fn changed_since(&self, since_ms: i64) -> Result<Vec<String>, String> {
        self.call("files_changed_since");
        Ok(self
            .w()
            .files
            .iter()
            .filter(|(p, f)| Self::own(p) && f.at >= since_ms)
            .map(|(p, _)| p.clone())
            .collect())
    }

    fn snapshot_take(&self, _also: &[String]) -> Result<Taken, String> {
        self.call("snapshots_take");
        Ok(self.take())
    }

    fn return_point_save(
        &self,
        _run_id: &str,
        _plan_file: &str,
        snapshot: &str,
        _also: &[String],
    ) -> Result<String, String> {
        self.call(&format!("return_point_save {snapshot}"));
        Ok("the project's files are saved; \"Rewind to before this run\" puts them back".into())
    }

    fn return_point_close(&self, _run_id: &str) -> Result<(), String> {
        self.call("return_point_close");
        Ok(())
    }

    fn servers_listening(&self) -> Vec<crate::step_servers::Listener> {
        self.w().listeners.clone()
    }

    fn server_on_port(&self, port: u16) -> Option<crate::step_servers::ServedBy> {
        self.w().served.get(&port).cloned()
    }

    fn stop_step_server(&self, pid: u32) -> bool {
        let mut w = self.w();
        let had = w.listeners.iter().any(|l| l.pid == pid);
        w.listeners.retain(|l| l.pid != pid);
        if had {
            w.servers_stopped.push(pid);
        }
        had
    }

    fn snapshot_undo(
        &self,
        before: &str,
        _also: &[String],
        plan_file: &str,
    ) -> Result<crate::snapshots::Undone, String> {
        self.call("snapshots_undo");
        let was = self
            .w()
            .snapshots
            .get(before)
            .cloned()
            .ok_or("The snapshot is gone.")?;
        let after = self.take();
        let now = self.w().snapshots[&after.id].clone();
        let logs = crate::plan::guidance::log_dir(plan_file);
        let mut out = crate::snapshots::Undone {
            after: after.id,
            ..Default::default()
        };
        let mut paths: Vec<String> = was.keys().chain(now.keys()).cloned().collect();
        paths.sort();
        paths.dedup();
        for p in paths {
            if crate::plan::finishing::is_plan_file(&p, plan_file, &logs) {
                continue;
            }
            match (was.get(&p), now.get(&p)) {
                (Some(b), Some(n)) if b == n => {}
                (Some(b), _) => {
                    self.put(&p, b);
                    out.restored.push(p);
                }
                (None, Some(_)) => {
                    self.w().files.remove(&p);
                    out.removed.push(p);
                }
                (None, None) => {}
            }
        }
        if !out.removed.is_empty() {
            out.moved_to = "undone".into();
        }
        self.undos.lock().unwrap().push(before.to_string());
        Ok(out)
    }

    fn plan_branch(&self, name: &str) -> Result<String, String> {
        self.call("git_plan_branch");
        if !*self.git.lock().unwrap() {
            return Err("the project is not in a git repository".into());
        }
        *self.branch.lock().unwrap() = Some(name.to_string());
        Ok(format!("made {name} from main"))
    }

    fn commit_step(
        &self,
        branch: &str,
        paths: &[String],
        message: &str,
    ) -> Result<Option<String>, String> {
        self.call("git_commit_step");
        if self.branch.lock().unwrap().as_deref() != Some(branch) {
            return Err(format!("{branch} is no longer checked out"));
        }
        if paths.is_empty() {
            return Ok(None);
        }
        let mut c = self.commits.lock().unwrap();
        c.push((message.to_string(), paths.to_vec()));
        Ok(Some(format!("c{}", c.len())))
    }

    fn rules_verdict(
        &self,
        command: &str,
        _plan_rules: Option<&crate::run_rules::RunRules>,
        _mode: &str,
    ) -> crate::run_rules::Verdict {
        if self.never.lock().unwrap().iter().any(|n| n == command) {
            crate::run_rules::Verdict::Never("this project's run rules forbid it".into())
        } else {
            crate::run_rules::Verdict::Allow
        }
    }

    fn has_program(&self, name: &str) -> bool {
        // The programs this fake machine has.
        ["npm", "node", "cargo", "php", "make"].contains(&name)
    }

    fn snapshot_changes(
        &self,
        before: &str,
        _also: &[String],
        git: bool,
        skip: Option<&str>,
    ) -> Result<Changes, String> {
        self.call("snapshots_changes");
        let was = self
            .w()
            .snapshots
            .get(before)
            .cloned()
            .ok_or("The snapshot is gone (older than two weeks, or the data folder moved).")?;
        let after = self.take();
        if *self.blind_diff.lock().unwrap() {
            return Ok(Changes {
                changes: vec![],
                unseen: vec![],
                after: after.id,
            });
        }
        let now = self.w().snapshots[&after.id].clone();
        let mut paths: Vec<&String> = was.keys().chain(now.keys()).collect();
        paths.sort();
        paths.dedup();
        let mut changes = Vec::new();
        for p in paths {
            if skip == Some(p.as_str()) {
                continue;
            }
            let (b, n) = (was.get(p), now.get(p));
            if b == n {
                continue;
            }
            let kind = match (b, n) {
                (None, _) => "added",
                (_, None) => "deleted",
                _ => "changed",
            };
            let mut diff = vec![
                format!("--- {p} (before this step)"),
                format!("+++ {p} (after)"),
            ];
            diff.extend(
                b.into_iter()
                    .flat_map(|t| t.split('\n'))
                    .map(|l| format!("-{l}")),
            );
            diff.extend(
                n.into_iter()
                    .flat_map(|t| t.split('\n'))
                    .map(|l| format!("+{l}")),
            );
            changes.push(Change {
                path: p.clone(),
                kind,
                diff: diff.join("\n"),
            });
        }
        let blind = self.git_blind.lock().unwrap().clone();
        let unseen = if git {
            changes
                .iter()
                .map(|c| c.path.clone())
                .filter(|p| blind.iter().any(|d| p.starts_with(&format!("{d}/"))))
                .collect()
        } else {
            vec![]
        };
        Ok(Changes {
            changes,
            unseen,
            after: after.id,
        })
    }

    fn agent_turn(
        &self,
        req: &TurnRequest,
        on_event: &mut dyn FnMut(Option<&AgentEvent>) -> Flow,
    ) -> Result<TurnEnd, String> {
        self.call("agent_start");
        let prefix = self.session_prefix.lock().unwrap().clone();
        let id = {
            let mut w = self.w();
            w.n += 1;
            req.session_id
                .clone()
                .unwrap_or_else(|| format!("{prefix}{}", w.n))
        };
        let script = self.agent.lock().unwrap().clone();
        let mut prompt = req.prompt.clone();
        // A message sent to a turn that waits at its end (Flow::Hold) or at its end itself is the agent's next turn
        // in the same session; a few at most, so a script that never settles cannot loop.
        for round in 0..20 {
            let turn = {
                let mut w = self.w();
                let turn = w.turns.get(&id).copied().unwrap_or(0) + 1;
                w.turns.insert(id.clone(), turn);
                w.prompts.push((req.model.clone(), prompt.clone()));
                if round == 0 {
                    w.requests.push(req.clone());
                }
                turn
            };
            let mut reply = script(&AgentCall {
                prompt: &prompt,
                model: &req.model,
                agent: &req.agent,
                mode: &req.mode,
                title: req.title.as_deref(),
                session_id: &id,
                turn,
                env: self,
                delete_inside: req.plan_rules.as_ref().is_some_and(|r| r.delete_inside),
            });
            // The stand-in judge: a judge turn the script gives no judge answer (none, or text that is not one)
            // is answered here; a step verdict holds what hard evidence holds (as "ask the owner" does), a question
            // whether the owner already answered something is never answered for him (it goes to him), anything else
            // is "decided".
            if !reply.is_error
                && reply.status.is_none()
                && req
                    .title
                    .as_deref()
                    .is_some_and(|t| t.starts_with("Judge:"))
                && !reply
                    .result
                    .as_deref()
                    .is_some_and(|r| r.contains("\"verdict\""))
                && !*self.judge_silent.lock().unwrap()
            {
                reply.result = Some(if prompt.contains("QUESTION (step_verdict)") {
                    serde_json::json!({"verdict": "ask_owner", "problem": "hard evidence decides (stand-in judge)",
                                       "options": ["hold", "pass"], "recommended": 1})
                    .to_string()
                } else if prompt.contains("QUESTION (owner_on_record)") {
                    serde_json::json!({"verdict": "ask_owner", "problem": "only the owner knows (stand-in judge)",
                                       "options": []})
                    .to_string()
                } else {
                    serde_json::json!({"verdict": "decided", "answer": "go on", "why": "stand-in judge"})
                        .to_string()
                });
            }
            let (cost, tokens) = {
                let mut w = self.w();
                let c = w.costs.entry(id.clone()).or_insert(0.0);
                *c += reply.cost.unwrap_or(0.01);
                let c = *c;
                let t = w.tokens.entry(id.clone()).or_insert((0, 0, 0, 0));
                *t = (t.0 + 1000, t.1 + 100, t.2 + 2000, t.3 + 5000);
                (c, *t)
            };
            {
                let mut w = self.w();
                let kept = w.lines.entry(id.clone()).or_default();
                kept.extend(reply.lines.iter().cloned());
                if let Some(text) = &reply.result {
                    kept.push(serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}).to_string());
                }
            }
            let mut end = TurnEnd {
                session_id: id.clone(),
                status: "running".into(),
                cost_usd: cost,
                input_tokens: tokens.0,
                output_tokens: tokens.1,
                duration_ms: tokens.2,
                cache_read_tokens: tokens.3,
                ..Default::default()
            };
            let session = |status: &str| AgentEvent::Session {
                session: Box::new(crate::agent::Session {
                    id: id.clone(),
                    status: status.into(),
                    cost_usd: cost,
                    input_tokens: tokens.0,
                    output_tokens: tokens.1,
                    duration_ms: tokens.2,
                    cache_read_tokens: tokens.3,
                    model: req.model.clone(),
                    mode: req.mode.clone(),
                    ..Default::default()
                }),
            };
            // What the runner answered: a message is kept, a stop or an end finishes the turn here.
            let steer = |flow: Flow, end: &mut TurnEnd| -> bool {
                match flow {
                    Flow::Go | Flow::Hold => false,
                    Flow::Send(text) => {
                        self.w().sent.push((id.clone(), text));
                        false
                    }
                    Flow::Stop => {
                        self.w().stopped.push(id.clone());
                        end.status = "stopped".into();
                        end.cut_short = true;
                        true
                    }
                    Flow::End => {
                        end.cut_short = true;
                        true
                    }
                }
            };
            if steer(on_event(Some(&session("running"))), &mut end) {
                return Ok(end);
            }
            // Every agent line was kept with its session above, once, as the core keeps it (session_lines answers them).
            for line in &reply.lines {
                if steer(
                    on_event(Some(&AgentEvent::Line { line: line.clone() })),
                    &mut end,
                ) {
                    return Ok(end);
                }
            }
            for _ in 0..reply.ticks {
                self.tick();
                if steer(on_event(None), &mut end) {
                    return Ok(end);
                }
            }
            if let Some(text) = &reply.result {
                let line =
                    serde_json::json!({"type": "result", "result": text, "is_error": reply.is_error})
                        .to_string();
                self.keep_line(&id, &line);
                if steer(on_event(Some(&AgentEvent::Line { line })), &mut end) {
                    return Ok(end);
                }
            }
            end.result = reply.result.clone();
            end.is_error = reply.is_error;
            end.status = reply.status.unwrap_or("idle").into();
            let mut flow = on_event(Some(&session(&end.status)));
            // Held at its end (an interrupt, the owner being asked): quiet seconds until the runner sends, stops or
            // ends the turn.
            let mut woke = false;
            if flow == Flow::Hold {
                for quiet in 1..=2000u32 {
                    self.tick();
                    if reply.wake_after == Some(quiet) {
                        woke = true;
                        break;
                    }
                    flow = on_event(None);
                    if !matches!(flow, Flow::Go | Flow::Hold) {
                        break;
                    }
                }
            }
            if woke {
                prompt = WOKE.into();
                continue;
            }
            match flow {
                Flow::Send(text) if end.status == "idle" => {
                    self.w().sent.push((id.clone(), text.clone()));
                    prompt = text;
                    continue;
                }
                other => {
                    steer(other, &mut end);
                    return Ok(end);
                }
            }
        }
        Err("the scripted agent never settled".into())
    }

    fn agent_stop(&self, session_id: &str) {
        self.call("agent_stop");
        self.w().stopped.push(session_id.into());
    }

    fn agent_refused(&self, session_id: &str) -> Vec<crate::run_rules::Refusal> {
        self.w().refused.remove(session_id).unwrap_or_default()
    }

    fn run_check(&self, command: &str, _timeout: Duration) -> Result<CheckResult, String> {
        self.call("checks_run");
        let script = self.checks.lock().unwrap().clone();
        let (ok, output) = script(command);
        Ok(CheckResult {
            ok,
            exit_code: Some(if ok { 0 } else { 1 }),
            timed_out: false,
            duration_ms: 1,
            output,
        })
    }

    fn reachable(&self, _url: &str) -> bool {
        self.call("health_probe");
        let mut u = self.up.lock().unwrap();
        match u.len() {
            0 => true,
            1 => u[0],
            _ => u.remove(0),
        }
    }

    fn agent_proxy(&self) -> Option<String> {
        self.proxy.lock().unwrap().clone()
    }

    fn free_memory_mb(&self) -> Option<u64> {
        let mut f = self.free_mb.lock().unwrap();
        match f.len() {
            0 => None,
            1 => Some(f[0]),
            _ => Some(f.remove(0)),
        }
    }

    /// The check script answers it as the command "test build".
    fn test_build(
        &self,
        recipe: &crate::test_build::TestBuild,
        _stop: &dyn Fn() -> bool,
    ) -> CheckResult {
        self.call("test_build");
        self.test_builds.lock().unwrap().push(recipe.clone());
        let script = self.checks.lock().unwrap().clone();
        let (ok, output) = script(crate::test_build::NAME);
        CheckResult {
            ok,
            exit_code: Some(if ok { 0 } else { 1 }),
            timed_out: false,
            duration_ms: 1,
            output,
        }
    }

    fn usage_since(&self, _since: i64) -> Result<Usage, String> {
        self.call("agent_usage_since");
        Ok(Usage {
            cost_usd: 0.0,
            sessions: 0,
            input_tokens: 0,
            output_tokens: 0,
        })
    }

    fn save_run(&self, id: &str, file: &str, status: &str, data: &str) -> Result<(), String> {
        self.call("runs_save");
        let mut w = self.w();
        let now = w.clock;
        let created = w.runs.get(id).map(|r| r.created_at).unwrap_or(now);
        w.runs.insert(
            id.into(),
            RunRecord {
                id: id.into(),
                file: file.into(),
                status: status.into(),
                data: data.into(),
                created_at: created,
                updated_at: now,
            },
        );
        Ok(())
    }

    fn list_runs(&self) -> Result<Vec<RunRecord>, String> {
        self.call("runs_list");
        Ok(self.runs())
    }

    fn inbox_add(&self, item: &NewItem) -> Result<InboxItem, String> {
        self.call("inbox_add");
        crate::inbox::add_new(&self.db, item).map(|(i, _)| i)
    }

    fn inbox_by_key(&self, key: &str) -> Result<Option<InboxItem>, String> {
        Ok(self
            .inbox()
            .into_iter()
            .filter(|i| i.key.as_deref() == Some(key))
            .max_by_key(|i| i.at))
    }

    fn inbox_resolve(&self, key: &str) -> Result<bool, String> {
        self.call("inbox_resolve");
        crate::inbox::resolve(&self.db, key)
    }

    fn plan_data_get(&self, file: &str, kind: Kind) -> Option<Value> {
        crate::plan_data::get(&self.db, "p1", file, kind)
            .ok()
            .flatten()
    }

    fn plan_data_set(&self, file: &str, kind: Kind, value: &Value) -> Result<(), String> {
        self.call("plan_data_set");
        crate::plan_data::set(&self.db, "p1", file, kind, value).map(|_| ())
    }
    fn memory_slice(&self, _request: &str, _budget: usize) -> Option<String> {
        self.call("memory_slice");
        self.memory.lock().unwrap().clone()
    }

    fn memory_keep(&self, title: &str, body: &str) -> Result<(), String> {
        self.call("memory_keep");
        crate::memory::keep_owner_fact(&self.db, "p1", title, body).map(|_| ())
    }

    fn memory_suggest(&self, title: &str, body: &str) -> Option<String> {
        self.call("memory_suggest");
        crate::memory::suggest_fact(&self.db, "p1", title, body)
            .ok()
            .flatten()
            .map(|e| e.id)
    }

    fn memory_approve(&self, ids: &[String]) -> usize {
        crate::memory::approve(&self.db, ids)
    }

    fn project_memory(&self) -> Vec<String> {
        crate::memory::project_lines(&self.db, "p1", 3000)
    }

    fn plan_fact_files(&self) -> Vec<String> {
        self.w()
            .files
            .keys()
            .filter(|k| k.starts_with(".jagnar/plan-logs/") && k.ends_with("/FACTS.md"))
            .cloned()
            .collect()
    }

    fn project_settings(&self) -> Result<ProjectSettings, String> {
        Ok(self.settings())
    }

    fn set_project_settings(&self, settings: &ProjectSettings) -> Result<(), String> {
        self.call("projects_update");
        self.w().settings = settings.clone();
        Ok(())
    }

    fn session_lines(&self, session_id: &str) -> Vec<String> {
        self.w().lines.get(session_id).cloned().unwrap_or_default()
    }

    fn session_resumable(&self, session_id: &str) -> bool {
        self.w().costs.contains_key(session_id)
            && !self
                .gone_sessions
                .lock()
                .unwrap()
                .iter()
                .any(|s| s == session_id)
    }

    fn known_responses(&self) -> Vec<crate::knowledge_pack::Response> {
        let own = self.responses.lock().unwrap().clone();
        if !own.is_empty() {
            return own;
        }
        // A knowledge release being checked runs the baseline with all its responses, whatever Jagnar they need.
        std::env::var("JAGNAR_TEST_KNOWLEDGE")
            .ok()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| crate::knowledge_pack::parse(&t, "999.0.0").ok())
            .map(|p| p.responses())
            .unwrap_or_default()
    }

    fn keep_line(&self, session_id: &str, line: &str) {
        self.w()
            .lines
            .entry(session_id.to_string())
            .or_default()
            .push(line.to_string());
    }

    fn plan_private(&self, _file: &str) -> Vec<String> {
        self.w().private.clone()
    }

    fn plan_private_clear(&self, _file: &str) {
        self.call("plan_private_clear");
        self.w().private.clear();
    }

    fn outline(&self, _path: &str) -> Vec<crate::plan::packet::OutlineItem> {
        Vec::new()
    }

    fn find_symbols(&self, _name: &str) -> Vec<crate::plan::packet::Location> {
        Vec::new()
    }

    fn free_decide(
        &self,
        _setup: &str,
        _system: &str,
        prompt: &str,
    ) -> Result<(String, String), String> {
        self.call("free_decide");
        let f = self.decide.lock().unwrap().clone();
        match f {
            Some(f) => f(prompt),
            None => Err("no free models in the test world".into()),
        }
    }

    fn list_all_runs(&self, _limit: usize) -> Result<Vec<RunRecord>, String> {
        Ok(self.runs())
    }
}

/// A test browser that shows the same text at every address.
struct FakePage(String);

impl crate::plan::v2::checks::PageReader for FakePage {
    fn read(&mut self, _url: &str) -> Result<(String, Vec<String>), String> {
        Ok((self.0.clone(), Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::env::{MemoryUse, PlannerAsk, ask_planner, memory_context};
    use serde_json::json;

    const ON: MemoryUse = MemoryUse {
        on: true,
        budget: 4000,
    };

    #[test]
    fn marks_steps_and_snapshots_show_what_changed_without_the_plan_file() {
        let env = FakeEnv::new();
        env.put(
            "PLAN.md",
            "# Plan\n\n- [ ] **97a. Storage**\n- [ ] **97b. Phone**\n",
        );
        let before = env.snapshot_take(&[]).unwrap();
        env.put("src/A.php", "<?php // a\n");
        env.mark("PLAN.md", "97a", 'x');
        assert!(env.text("PLAN.md").contains("- [x] **97a. Storage**"));
        assert!(env.text("PLAN.md").contains("- [ ] **97b. Phone**"));
        let c = env
            .snapshot_changes(&before.id, &[], false, Some("PLAN.md"))
            .unwrap();
        assert_eq!(
            c.changes
                .iter()
                .map(|c| (c.path.as_str(), c.kind))
                .collect::<Vec<_>>(),
            vec![("src/A.php", "added")]
        );
        assert!(c.changes[0].diff.contains("+<?php // a"));
        *env.blind_diff.lock().unwrap() = true;
        assert!(
            env.snapshot_changes(&c.after, &[], false, None)
                .unwrap()
                .changes
                .is_empty()
        );
    }

    #[test]
    fn git_blind_folders_come_back_as_unseen_only_with_git() {
        let env = FakeEnv::new();
        *env.git_blind.lock().unwrap() = vec!["content/plugins/shop".into()];
        let before = env.snapshot_take(&[]).unwrap();
        assert_eq!(before.git_blind, vec!["content/plugins/shop".to_string()]);
        env.put("content/plugins/shop/src/S.php", "x");
        assert_eq!(
            env.snapshot_changes(&before.id, &[], true, None)
                .unwrap()
                .unseen,
            vec!["content/plugins/shop/src/S.php".to_string()]
        );
        assert!(
            env.snapshot_changes(&before.id, &[], false, None)
                .unwrap()
                .unseen
                .is_empty()
        );
    }

    #[test]
    fn a_hash_mismatch_refuses_the_write() {
        let env = FakeEnv::new();
        env.put("a.txt", "1");
        let h = env.read("a.txt").unwrap().hash;
        env.put("a.txt", "2");
        assert!(
            env.write("a.txt", "3", Some(&h))
                .unwrap_err()
                .contains("changed on disk")
        );
    }

    #[test]
    fn turns_count_per_session_and_costs_add_up() {
        let env = FakeEnv::new();
        env.set_agent(|c| AgentReply {
            cost: Some(0.5),
            result: Some(format!(
                "turn {} {} {} {}",
                c.turn, c.session_id, c.model, c.agent
            )),
            ..Default::default()
        });
        let first = env
            .agent_turn(
                &TurnRequest {
                    prompt: "a".into(),
                    ..Default::default()
                },
                &mut |_| Flow::Go,
            )
            .unwrap();
        let again = TurnRequest {
            session_id: Some(first.session_id.clone()),
            prompt: "b".into(),
            model: "m".into(),
            agent: "claude-code".into(),
            ..Default::default()
        };
        let second = env.agent_turn(&again, &mut |_| Flow::Go).unwrap();
        assert_eq!(
            second.result.as_deref(),
            Some(format!("turn 2 {} m claude-code", first.session_id).as_str())
        );
        assert_eq!(second.cost_usd, 1.0);
        assert_eq!(env.prompts().len(), 2);
    }

    #[test]
    fn the_planner_gets_a_read_only_session_with_memory_and_it_is_stopped_after() {
        let env = FakeEnv::new();
        *env.memory.lock().unwrap() = Some("Rule: PHP 8.2".into());
        env.set_agent(|c| {
            assert_eq!(c.mode, "plan");
            assert_eq!(c.title, Some("Decider: review step 3"));
            AgentReply {
                result: Some(r#"{"ok": true}"#.into()),
                cost: Some(0.002),
                ..Default::default()
            }
        });
        let ask = PlannerAsk {
            prompt: "Review".into(),
            model: "m".into(),
            title: "Decider: review step 3".into(),
            lean: true,
            ..Default::default()
        };
        let a = ask_planner(&env, ON, &ask, &mut |_| {}).unwrap();
        assert_eq!(a.text, r#"{"ok": true}"#);
        assert_eq!(a.cost_usd, 0.002);
        assert_eq!(env.requests()[0].context.as_deref(), Some("Rule: PHP 8.2"));
        assert_eq!(env.stopped(), vec![a.session_id]);
        // Memory off: no slice asked for.
        let off = MemoryUse {
            on: false,
            budget: 4000,
        };
        ask_planner(&env, off, &ask, &mut |_| {}).unwrap();
        assert_eq!(env.requests()[1].context, None);
        assert_eq!(
            env.calls().iter().filter(|c| *c == "memory_slice").count(),
            1
        );
    }

    #[test]
    fn planner_errors_and_unfinished_turns_say_so() {
        let env = FakeEnv::new();
        let ask = PlannerAsk {
            prompt: "x".into(),
            ..Default::default()
        };
        env.set_agent(|_| AgentReply {
            result: Some(String::new()),
            is_error: true,
            ..Default::default()
        });
        assert_eq!(
            ask_planner(&env, ON, &ask, &mut |_| {}).unwrap_err(),
            "The planner stopped with an error."
        );
        env.set_agent(|_| AgentReply {
            result: Some("over the limit".into()),
            is_error: true,
            ..Default::default()
        });
        assert_eq!(
            ask_planner(&env, ON, &ask, &mut |_| {}).unwrap_err(),
            "over the limit"
        );
        env.set_agent(|_| AgentReply {
            status: Some("failed"),
            ..Default::default()
        });
        assert_eq!(
            ask_planner(&env, ON, &ask, &mut |_| {}).unwrap_err(),
            "The planner did not finish."
        );
        // Stopped, but it had answered: the answer counts.
        env.set_agent(|_| AgentReply {
            status: Some("stopped"),
            result: Some("fine".into()),
            ..Default::default()
        });
        assert_eq!(
            ask_planner(&env, ON, &ask, &mut |_| {}).unwrap().text,
            "fine"
        );
    }

    #[test]
    fn an_empty_memory_slice_gives_no_context() {
        let env = FakeEnv::new();
        *env.memory.lock().unwrap() = Some(String::new());
        assert_eq!(memory_context(&env, ON, "x"), None);
    }

    #[test]
    fn inbox_questions_by_key_are_replaced_answered_and_resolved() {
        let env = FakeEnv::new();
        let q = NewItem {
            kind_of: "answer".into(),
            kind: "run".into(),
            title: "Step 1 needs you".into(),
            text: String::new(),
            key: Some("hold:p1:PLAN.md:1".into()),
            open: None,
            form: Some(json!({"choices": [{"id": "go", "label": "Try again"}]})),
            source: None,
        };
        env.inbox_add(&q).unwrap();
        env.inbox_add(&q).unwrap();
        assert_eq!(env.inbox().len(), 1);
        env.answer(
            "hold:p1:PLAN.md:1",
            json!({"choice": "go", "text": "key added"}),
        );
        let got = env.inbox_by_key("hold:p1:PLAN.md:1").unwrap().unwrap();
        assert_eq!(got.status, "answered");
        // Asked again while answered: the answer stays.
        env.inbox_add(&q).unwrap();
        assert_eq!(
            env.inbox_by_key("hold:p1:PLAN.md:1")
                .unwrap()
                .unwrap()
                .status,
            "answered"
        );
        assert!(env.inbox_resolve("hold:p1:PLAN.md:1").unwrap());
        assert!(env.inbox().is_empty());
    }
}
