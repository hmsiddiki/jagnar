//! The gate's one place (docs/RUNNER-V2.md section 9): structured grants (target + action) plus the always-allowed
//! rules and the never-list, matched by code against what `commands.rs` reads from a command.
//!
//! - Always allowed: reading (not secrets), writing and deleting inside the project (the return point covers it),
//!   except the plan file; the run's own temp files and own processes; read-only remote checks to hosts the plan
//!   names; the project's own commands.
//! - Granted: a grant covers its whole kind for the whole plan ("restart php-fpm on basevm376" also covers reloading
//!   it and reading its logs), never one exact command.
//! - Never: deleting outside the project and its own temp files, force-push and history rewrite, dropping a real
//!   database, sending mail, changing the plan file, and the project's own never-list.
//! - A command the parser does not know goes to a model (`Judge`) only to be read into the same shape; the verdict is
//!   still the code's. Inside the plan's own targets and undoable: allowed.

use super::commands::{self, Action, Kind, Op};
use super::db::{self, Grant, NewGrant, Res};
use super::procgrant::{self, Pattern};
use crate::own_process::Seen;
use crate::store::Db;
use std::path::{Component, Path, PathBuf};

/// What the gate says about one request.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// Goes ahead; why, for the timeline ("inside the project", "grant 3: restart php-fpm on basevm376").
    Allow(String),
    /// A grant is missing: the run asks once (Inbox) and goes on with other work.
    Need(Needed),
    /// Never during a run, whatever the grants say.
    Never(String),
    /// Another lane holds the file this write needs (runner lanes, per-file lock); the write waited and gave up.
    Wait(String),
}

impl Decision {
    pub fn allowed(&self) -> bool {
        matches!(self, Decision::Allow(_))
    }

    /// The words an agent is answered with when it is refused: the grant that is missing, or the never rule.
    pub fn message(&self) -> String {
        match self {
            Decision::Allow(w) => format!("allowed: {w}"),
            Decision::Need(n) => format!(
                "refused: no grant to {}{}. Ask for it with grant_request (kind {}, target {}, action {}{}) and go on \
                 with other work; it is asked once and never again for this plan",
                n.words(),
                if n.part.is_empty() {
                    String::new()
                } else {
                    format!(
                        " (the part `{}`)",
                        n.part.chars().take(160).collect::<String>()
                    )
                },
                n.kind,
                n.target,
                n.action,
                n.host
                    .as_ref()
                    .map(|h| format!(", host {h}"))
                    .unwrap_or_default()
            ),
            Decision::Never(w) => format!("refused, never during a run: {w}"),
            Decision::Wait(w) => {
                format!("refused for now: {w}. Go on with other work and come back to this file")
            }
        }
    }
}

/// The grant a request needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Needed {
    pub kind: String,
    pub target: String,
    pub action: String,
    pub host: Option<String>,
    /// The part of the command that needs it.
    pub part: String,
}

impl Needed {
    pub fn words(&self) -> String {
        let on = self
            .host
            .as_ref()
            .map(|h| format!(" on {h}"))
            .unwrap_or_default();
        format!("{} {} {}{on}", self.action, self.kind, self.target)
    }

    fn from_op(o: &Op, part: &str) -> Needed {
        Needed {
            kind: o.kind.as_str().into(),
            target: o.target.clone(),
            action: o.action.as_str().into(),
            host: o.host.clone(),
            part: part.into(),
        }
    }
}

/// The op a part the parser cannot read stands for: running those words, here or on the host they name.
fn unknown_op(part: &str, host: Option<String>) -> Op {
    Op {
        kind: Kind::Program,
        target: part.into(),
        action: Action::Run,
        host,
    }
}

/// Reads a command the parser does not know into the same shape (a model; tests use a fake). It never decides.
pub trait Judge {
    /// The ops the command does, or None when it can't tell.
    fn read(&self, command: &str) -> Option<Vec<Op>>;
}

/// The addresses the run's copy is served at, shared between the runner (which adds one when it moves an address)
/// and the gate (which reads the current list at each check, so an address moved mid-step counts at once).
#[derive(Clone, Debug, Default)]
pub struct OwnUrls(std::sync::Arc<std::sync::RwLock<Vec<String>>>);

impl OwnUrls {
    pub fn get(&self) -> Vec<String> {
        self.0.read().map(|v| v.clone()).unwrap_or_default()
    }
    pub fn set(&self, urls: Vec<String>) {
        if let Ok(mut v) = self.0.write() {
            *v = urls;
        }
    }
}

/// What the gate knows about this run.
#[derive(Clone, Debug, Default)]
pub struct Gate {
    /// The project folder (or the copy in copy-first mode).
    pub root: PathBuf,
    /// The plan's Markdown file: only the runner writes it.
    pub plan_file: PathBuf,
    /// Hosts the plan names (brief, steps, grants): read-only checks to them need no grant.
    pub plan_hosts: Vec<String>,
    /// The grants of the plan and of this step (and the project-wide ones).
    pub grants: Vec<Grant>,
    /// The owner's remembered "no"s for this step: the act is refused and not asked again.
    pub denied: Vec<Grant>,
    /// The project's own never patterns (run rules).
    pub never: Vec<String>,
    /// Files and folders this run made outside the project (temp files), tracked by the runner.
    pub own_files: Vec<PathBuf>,
    /// Processes this run started, by process ID.
    pub own_pids: Vec<u32>,
    /// Local test servers this session started (the words that started each, `php -S 127.0.0.1:8765 -t public`):
    /// stopping one by its words or its port (`pkill -f "php -S 127.0.0.1:8765"`) is the step's own cleanup.
    pub own_servers: Vec<String>,
    /// Whether a process number is the run's own (started from the project, or by this Jagnar on Windows); the
    /// system's answer from `Gate::new`, a fake in tests. None: only `own_pids` count.
    pub belongs: Option<fn(u32, &Path) -> bool>,
    /// What a process number is now (program, command line, listening ports); the system's answer from
    /// `Gate::for_step`, a fake in tests. None: a process is only known by its number.
    pub describe: Option<fn(u32) -> Seen>,
    /// The addresses the run's copy is served at (a copy-first run, `copysite.rs`): writing to a page under one is
    /// the project's own work, whatever the host.
    pub own_urls: OwnUrls,
    /// The system's temp folders (where a run may make its own temp files).
    pub temp_dirs: Vec<PathBuf>,
    /// The run is in Auto: what is not on the never-list and needs no grant (another machine, sending, publishing,
    /// pushing, deploying, money, accounts or permissions) goes ahead, as a chat agent in auto mode would.
    pub auto: bool,
    /// The run whose return point keeps the originals of outside files (empty: none kept, as in tests).
    pub run_id: String,
    /// Files outside the project an allowed request is about to write (absolute), taken by the session before the
    /// tool runs so their originals are kept.
    pub outside: Vec<PathBuf>,
}

impl Gate {
    pub fn new(root: &Path, plan_file: &Path) -> Gate {
        let mut temp_dirs = vec![std::env::temp_dir()];
        for t in ["/tmp", "/private/tmp", "/var/tmp"] {
            temp_dirs.push(PathBuf::from(t));
        }
        Gate {
            root: root.to_path_buf(),
            plan_file: plan_file.to_path_buf(),
            temp_dirs,
            belongs: Some(crate::own_process::belongs_number),
            ..Default::default()
        }
    }

    /// The gate for a plan's step, with its grants and the hosts the plan names.
    pub fn for_step(
        db: &Db,
        plan_id: i64,
        step_id: Option<i64>,
        root: &Path,
        plan_file: &Path,
    ) -> Res<Gate> {
        upgrade_word_grants(db, plan_id)?;
        let mut g = Gate::new(root, plan_file);
        g.grants = db::grants_for(db, plan_id, step_id)?;
        g.denied = db::denials_for(db, plan_id, step_id)?;
        g.describe = Some(crate::own_process::describe);
        g.plan_hosts = plan_hosts(db, plan_id)?;
        Ok(g)
    }

    /// The runner noted a file the run made (a temp file it may remove later).
    pub fn own_file(&mut self, p: &Path) {
        if !self.own_files.iter().any(|f| f == p) {
            self.own_files.push(p.to_path_buf());
        }
    }

    pub fn own_pid(&mut self, pid: u32) {
        if !self.own_pids.contains(&pid) {
            self.own_pids.push(pid);
        }
    }

    /// Answers a shell command.
    pub fn command(&mut self, command: &str, judge: Option<&dyn Judge>) -> Decision {
        let command = command.trim();
        if command.is_empty() {
            return Decision::Allow("nothing to run".into());
        }
        // What a heredoc holds is text for a file, not commands: its words never decide the never-list or accounts.
        let shell = crate::agent_tools::without_heredocs(command);
        // The project's own never-list first: no grant opens it.
        for part in segments(&shell) {
            if let Some(n) = self.never.iter().find(|n| glob(n, &part)) {
                return Decision::Never(format!(
                    "this project's run rules forbid \"{n}\" (the part `{part}`)"
                ));
            }
        }
        // Accounts, logins and permissions (users, passwords, owners, `x login`) need a grant, whatever reads them.
        if let Some(part) = segments(&shell).into_iter().find(|p| touches_accounts(p)) {
            let o = Op {
                kind: Kind::Service,
                target: ACCOUNTS.into(),
                action: Action::Write,
                host: None,
            };
            if self.grant_for(&o).is_none() {
                if let Some(g) = self.denial_for(&o) {
                    return Decision::Never(denied_why(g));
                }
                return Decision::Need(Needed::from_op(&o, &part));
            }
        }
        let parsed = commands::parse(command);
        let mut ops = parsed.ops.clone();
        // Ops only a model read out of a part the parser does not know (kept apart: they are never a never).
        let mut model_ops: Vec<Op> = Vec::new();
        if !parsed.unknown.is_empty() {
            // What code can still read inside an unknown part (`wrap rm -rf /`, `wrap 'git push'`) counts whatever a
            // model says: a never part refuses the command, and anything beyond reading is matched like the rest.
            let hidden = hidden_ops(&parsed.unknown);
            for o in &hidden {
                if let Some(w) = self.never_op(o, &[]) {
                    return Decision::Never(w);
                }
            }
            ops.extend(hidden.into_iter().filter(|o| o.action != Action::Read));
            // Only a part the parser does not know goes to a model, and only to be read into ops.
            let read = judge.and_then(|j| j.read(command));
            match read {
                Some(more) if !more.is_empty() => {
                    // "Rewrite" is a repository's history; a model saying it of a file means the file is written.
                    model_ops = more
                        .into_iter()
                        .map(|mut o| {
                            if o.kind == Kind::Path && o.action == Action::Rewrite {
                                o.action = Action::Write;
                            }
                            o
                        })
                        .collect();
                }
                _ => {
                    // A part the owner granted by its words is open; the rest is asked.
                    let host = parsed.hosts().first().cloned();
                    let open: Vec<String> = parsed
                        .unknown
                        .iter()
                        .filter(|u| self.grant_for(&unknown_op(u, host.clone())).is_none())
                        .cloned()
                        .collect();
                    if !open.is_empty() {
                        return Decision::Need(Needed {
                            kind: "program".into(),
                            target: open.join("; "),
                            action: "run".into(),
                            host,
                            part: open.join("; "),
                        });
                    }
                }
            }
        }
        let d = self.ops_read(&ops, &model_ops, command);
        // A local test server the step starts is its own: stopping it later needs no grant.
        if d.allowed() {
            for s in parsed.servers {
                if !self.own_servers.contains(&s) {
                    self.own_servers.push(s);
                }
            }
        }
        d
    }

    /// Answers an agent's tool request (Bash, Write/Edit, reads, MCP tools).
    pub fn tool(
        &mut self,
        tool: &str,
        input: &serde_json::Value,
        judge: Option<&dyn Judge>,
    ) -> Decision {
        match tool {
            "Bash" | "PowerShell" => self.command(input["command"].as_str().unwrap_or(""), judge),
            "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
                let f = input["file_path"]
                    .as_str()
                    .or_else(|| input["notebook_path"].as_str())
                    .unwrap_or("");
                let op = Op {
                    kind: Kind::Path,
                    target: f.into(),
                    action: Action::Write,
                    host: None,
                };
                self.ops(&[op], f)
            }
            "Read" | "Glob" | "Grep" | "LS" | "NotebookRead" | "TodoWrite" | "WebSearch"
            | "WebFetch" | "ToolSearch" | "Task" | "Agent" => {
                if let Some(f) = input["file_path"].as_str()
                    && is_secret(f)
                    && !self.inside_root(f)
                {
                    return self.need_or_grant(
                        &Op {
                            kind: Kind::Path,
                            target: f.into(),
                            action: Action::Read,
                            host: None,
                        },
                        f,
                    );
                }
                Decision::Allow("reading".into())
            }
            t if t.starts_with("mcp__jagnar") && !crate::run_rules::screen_tool(t) => {
                Decision::Allow("runner tool".into())
            }
            t => self.need_or_grant(
                &Op {
                    kind: Kind::Program,
                    target: t.into(),
                    action: Action::Run,
                    host: None,
                },
                t,
            ),
        }
    }

    pub fn ops(&mut self, ops: &[Op], command: &str) -> Decision {
        self.ops_read(ops, &[], command)
    }

    /// Ops the code read (`ops`) and ops only a model read from a command the parser does not know (`model`). Only
    /// code-read ops can be a never: a model's reading of what an unknown command does is a guess, so an op of it
    /// that a never rule covers is asked about (with what was seen) instead of refused.
    pub fn ops_read(&mut self, code: &[Op], model: &[Op], command: &str) -> Decision {
        let ops: Vec<Op> = code.iter().chain(model.iter()).cloned().collect();
        let ops = &ops[..];
        let mut whys: Vec<String> = Vec::new();
        // Temp files and folders this command makes (`d=$(mktemp -d); ...; rm -rf "$d"`) are its own to delete.
        let made: Vec<PathBuf> = ops
            .iter()
            .filter(|o| o.host.is_none() && o.kind == Kind::Path && o.action == Action::Write)
            .map(|o| self.abs(&o.target))
            .filter(|p| self.in_temp(p))
            .collect();
        // Never first, over every part: one never part refuses the whole command.
        for (i, o) in ops.iter().enumerate() {
            if let Some(w) = self.never_op(o, &made) {
                if i < code.len() {
                    return Decision::Never(w);
                }
                if let Some(g) = self.denial_for(o) {
                    return Decision::Never(denied_why(g));
                }
                // The owner already said yes to exactly this: it goes on to the normal check.
                if self.grant_for(o).is_some() {
                    continue;
                }
                let mut n = Needed::from_op(o, command);
                n.part = format!(
                    "{command} (read as: {o}; the command is not one the runner knows, so this is a reading, and it would be refused if sure: {w})"
                );
                return Decision::Need(n);
            }
        }
        for o in ops {
            match self.op(o, command, &made) {
                Decision::Allow(w) => {
                    if !whys.contains(&w) {
                        whys.push(w)
                    }
                }
                other => return other,
            }
        }
        // A SQLite file this command makes in a temp folder is the run's own too.
        for o in ops {
            if o.host.is_none() && o.kind == Kind::Database && o.action != Action::Read {
                let p = self.abs(&o.target);
                if self.in_temp(&p) {
                    self.own_file(&p);
                }
            }
        }
        // Temp files this command makes become the run's own (it may remove them later); other files outside the
        // project it writes have their originals kept before it runs.
        for o in ops {
            if o.host.is_none() && o.kind == Kind::Path && o.action == Action::Write {
                let p = self.abs(&o.target);
                if self.in_temp(&p) {
                    self.own_file(&p);
                } else if !self.inside_root(&o.target)
                    && !self.is_root(&o.target)
                    && !self.is_own(&p)
                    && !made.iter().any(|m| p.starts_with(m))
                    && !same_path(&p, &self.abs(&self.plan_file.to_string_lossy()))
                    && !self.outside.contains(&p)
                {
                    self.outside.push(p);
                }
            }
        }
        Decision::Allow(whys.join("; "))
    }

    fn never_op(&self, o: &Op, made: &[PathBuf]) -> Option<String> {
        match o.action {
            Action::Rewrite => return Some(format!("history rewrite or force-push ({o})")),
            Action::Send => return Some(format!("sending mail or messages to people ({o})")),
            _ => {}
        }
        if o.host.is_none()
            && o.kind == Kind::Path
            && matches!(o.action, Action::Write | Action::Delete | Action::Deploy)
        {
            let p = self.abs(&o.target);
            if same_path(&p, &self.abs(&self.plan_file.to_string_lossy())) {
                return Some("the plan file changes only through the runner; ask for a plan change in the chat".into());
            }
        }
        if o.host.is_none() && o.kind == Kind::Path && o.action == Action::Delete {
            let p = self.abs(&o.target);
            let root_itself = p == self.root_path();
            let made_here = made.iter().any(|m| p.starts_with(m));
            // Under Auto, cleaning up in the temp folders (a scratch database, a test file) is a basic.
            let temp_cleanup = self.auto && self.in_temp(&p);
            if vital_path(&p) {
                return Some(format!(
                    "deleting {} (a drive, a top-level system folder or the home folder; no grant opens it)",
                    o.target
                ));
            }
            if root_itself
                || (!self.inside_root(&o.target)
                    && !self.is_own(&p)
                    && !made_here
                    && !temp_cleanup
                    && self.grant_for(o).is_none())
            {
                return Some(format!(
                    "deleting {} (outside the project and not a file this run made)",
                    o.target
                ));
            }
        }
        if o.kind == Kind::Database
            && o.action == Action::Delete
            && !self.scratch_db(&o.target)
            && self.grant_for(o).is_none()
        {
            return Some(format!(
                "dropping or emptying the real database {}",
                o.target
            ));
        }
        None
    }

    /// One op: the strict answer, and under Auto a missing grant for a plain act on this machine goes ahead.
    fn op(&self, o: &Op, command: &str, made: &[PathBuf]) -> Decision {
        match self.op_strict(o, command, made) {
            // The owner said no to this before and asked not to be asked again: refused, whatever the mode.
            Decision::Need(n) => match self.denial_for(o) {
                Some(g) => Decision::Never(denied_why(g)),
                None => match self.auto_allows(o) {
                    Some(w) => Decision::Allow(w),
                    None => Decision::Need(n),
                },
            },
            d => d,
        }
    }

    /// The owner's remembered "no" that covers an op the gate would ask about.
    pub fn denial_for(&self, o: &Op) -> Option<&Grant> {
        self.denied.iter().find(|g| self.covers(g, o))
    }

    /// Under Auto, why an op that has no grant still goes ahead; None for what needs one in any mode: another
    /// machine or a remote address, sending, publishing, pushing or deploying, the machine itself (reboot),
    /// stopping a process the run did not start, a secret outside the project, accounts and permissions.
    fn auto_allows(&self, o: &Op) -> Option<String> {
        if !self.auto
            || o.host.is_some()
            || matches!(o.action, Action::Deploy | Action::Send | Action::Rewrite)
            || o.kind == Kind::Host
            || (o.kind == Kind::Process && o.action == Action::Stop)
            || (o.kind == Kind::Path && o.action == Action::Read && is_secret(&o.target))
            || (o.kind == Kind::Repo && o.target != ".")
            || (o.kind == Kind::Package && o.target == "registry")
            || (o.kind == Kind::Service && o.target == ACCOUNTS)
        {
            return None;
        }
        Some(match (o.kind, o.action) {
            (Kind::Path, Action::Write) => {
                format!(
                    "writes {} on this machine (Auto; the original is kept)",
                    o.target
                )
            }
            _ => format!("{o} on this machine (Auto)"),
        })
    }

    fn op_strict(&self, o: &Op, command: &str, made: &[PathBuf]) -> Decision {
        if let Some(g) = self.grant_for(o) {
            return Decision::Allow(grant_why(g));
        }
        let local = o.host.is_none();
        match (o.kind, o.action) {
            // Reading, here or on a host the plan names.
            (Kind::Path, Action::Read) if local => {
                if is_secret(&o.target) && !self.inside_root(&o.target) {
                    self.need(o, command)
                } else {
                    Decision::Allow("reading".into())
                }
            }
            (_, Action::Read) if local => Decision::Allow("reading".into()),
            (Kind::Url, Action::Read) => Decision::Allow("a read-only fetch".into()),
            (_, Action::Read) => {
                let h = o.host.as_deref().unwrap_or("");
                if self.plan_host(h) {
                    Decision::Allow(format!("a read-only check on {h}, a host the plan names"))
                } else {
                    self.need(o, command)
                }
            }
            // The project's own commands and scripts.
            (Kind::Program, Action::Run) if local => {
                Decision::Allow("the project's own command".into())
            }
            (Kind::Package, _) if local && o.target == "project" => {
                Decision::Allow("the project's own packages".into())
            }
            (Kind::Repo, Action::Write | Action::Delete) if local && o.target == "." => {
                Decision::Allow("the project's own history (inside the return point)".into())
            }
            (Kind::Path, Action::Write | Action::Delete) if local => {
                let p = self.abs(&o.target);
                if self.inside_root(&o.target) {
                    Decision::Allow("inside the project".into())
                } else if o.action == Action::Write && self.is_root(&o.target) {
                    // Into the project folder itself (`cp x .`); deleting the folder stays guarded.
                    Decision::Allow("into the project folder".into())
                } else if self.is_own(&p) || made.iter().any(|m| p.starts_with(m)) {
                    Decision::Allow("a file this run made".into())
                } else if o.action == Action::Write && self.in_temp(&p) {
                    Decision::Allow("a temp file of this run".into())
                } else {
                    self.need(o, command)
                }
            }
            (Kind::Process, Action::Stop) => {
                if local
                    && (self.own_process(&o.target) || self.found_by_own_port(&o.target, command))
                {
                    Decision::Allow("a process this run started".into())
                } else {
                    self.need(o, command)
                }
            }
            (Kind::Container, _) if local && o.target == "compose" => {
                Decision::Allow("the project's own containers".into())
            }
            (Kind::Database, Action::Write | Action::Delete)
                if local && self.scratch_db(&o.target) =>
            {
                Decision::Allow("a scratch or test database".into())
            }
            (Kind::Url, Action::Write) if self.own_url(&o.target) => {
                Decision::Allow("the copy's own site, inside the project".into())
            }
            (Kind::Url, Action::Write) if o.host.is_none() => {
                Decision::Allow("a local address".into())
            }
            _ => self.need(o, command),
        }
    }

    fn need(&self, o: &Op, command: &str) -> Decision {
        let mut n = Needed::from_op(o, command);
        // A stop by process number is asked as what the process is (program and port), never as the number: the number
        // is gone or reused by the time the owner answers. A process that has already exited needs nothing.
        if o.kind == Kind::Process
            && o.action == Action::Stop
            && o.host.is_none()
            && let Ok(pid) = o.target.trim().parse::<u32>()
        {
            match self.describe.map(|d| d(pid)) {
                Some(Seen::Gone) => {
                    return Decision::Allow(format!(
                        "a process that has already exited (PID {pid})"
                    ));
                }
                Some(Seen::Is(i)) => {
                    n.target = procgrant::words_for(&i);
                    n.part = format!("{command} (PID {pid} is {}: {})", i.name, i.cmdline);
                }
                _ => {}
            }
        }
        Decision::Need(n)
    }

    /// A grant question for a part the parser cannot read: open only with a grant for its words, else asked.
    pub fn unknown_part(&self, part: &str, host: Option<String>) -> Decision {
        self.need_or_grant(&unknown_op(part, host), part)
    }

    fn need_or_grant(&self, o: &Op, command: &str) -> Decision {
        match self.grant_for(o) {
            Some(g) => Decision::Allow(grant_why(g)),
            None => match self.denial_for(o) {
                Some(g) => Decision::Never(denied_why(g)),
                None => self.need(o, command),
            },
        }
    }

    /// The first grant that covers an op: its kind of target, the target (a folder covers what is under it, a host
    /// covers everything on it), and its action (with the actions it implies).
    pub fn grant_for(&self, o: &Op) -> Option<&Grant> {
        self.grants.iter().find(|g| self.covers(g, o))
    }

    fn covers(&self, g: &Grant, o: &Op) -> bool {
        if g.target_kind == "words" {
            return false;
        }
        let Some(ga) = parse_grant_action(&g.action) else {
            return false;
        };
        if !action_covers(ga, o.action, o.kind) {
            return false;
        }
        let (gtarget, ghost) = split_host(&g.target);
        let gkind = Kind::parse(&g.target_kind);
        // A host grant covers everything on that host.
        if gkind == Some(Kind::Host) {
            let h = o
                .host
                .as_deref()
                .or_else(|| (o.kind == Kind::Host).then_some(o.target.as_str()));
            return h.is_some_and(|h| same_host(h, &gtarget));
        }
        // Otherwise the host must agree (none = this machine).
        match (&ghost, &o.host) {
            // An address carries its host in itself.
            _ if o.kind == Kind::Url => {}
            (Some(a), Some(b)) if !same_host(a, b) => return false,
            (Some(_), None) | (None, Some(_)) if gtarget != "*" => return false,
            _ => {}
        }
        if gkind.is_some_and(|k| k != o.kind) && !(gkind == Some(Kind::Url) && o.kind == Kind::Url)
        {
            // A service grant also covers the container of the same name, and the other way round.
            let alike = matches!(
                (gkind, o.kind),
                (Some(Kind::Service), Kind::Container) | (Some(Kind::Container), Kind::Service)
            );
            if !alike {
                return false;
            }
        }
        if gtarget == "*" {
            return true;
        }
        match o.kind {
            Kind::Path => {
                if o.host.is_some() {
                    under(&o.target, &gtarget)
                } else {
                    let p = self.abs(&o.target);
                    let gp = self.abs(&gtarget);
                    p.starts_with(&gp)
                }
            }
            Kind::Process => self.process_covered(&gtarget, &o.target),
            Kind::Url if gtarget == procgrant::OWN_SITE => self.own_url(&o.target),
            Kind::Service | Kind::Container => service_name(&o.target) == service_name(&gtarget),
            Kind::Url => {
                let oh = commands::parse(&format!("curl {}", o.target)).hosts();
                let base = gtarget.trim_end_matches('/');
                let at_base = !o.target.contains("..")
                    && o.target
                        .strip_prefix(base)
                        .is_some_and(|r| r.is_empty() || r.starts_with(['/', '?', '#']));
                o.target.starts_with(&gtarget)
                    || at_base
                    || oh.iter().any(|h| same_host(h, &gtarget))
            }
            Kind::Program => o.target == gtarget || o.target.starts_with(&format!("{gtarget} ")),
            _ => o.target.eq_ignore_ascii_case(&gtarget),
        }
    }

    /// The project is on a Windows drive (`E:\Wnmp\site`): its commands come through Git Bash, where `/e/Wnmp` is
    /// `E:\Wnmp` and `/tmp` is the user's temp folder.
    fn on_drive(&self) -> bool {
        commands::is_drive_path(&self.root.to_string_lossy())
    }

    /// A path as Windows knows it, for a project on a drive: `/e/Wnmp/x` → `E:/Wnmp/x`, `/tmp/x` → the temp folder,
    /// `e:\x` → `E:/x` (forward slashes, the drive letter upper case). Other paths stay as they are.
    fn windows_form(&self, p: &str) -> String {
        let p = p.replace('\\', "/");
        let b = p.as_bytes();
        if b.len() >= 2
            && b[0] == b'/'
            && b[1].is_ascii_alphabetic()
            && (b.len() == 2 || b[2] == b'/')
        {
            let rest = if b.len() == 2 { "/" } else { &p[2..] };
            return format!("{}:{rest}", (b[1] as char).to_ascii_uppercase());
        }
        if (p == "/tmp" || p.starts_with("/tmp/"))
            && let Some(t) = self.temp_dirs.first()
        {
            let t = t.to_string_lossy().replace('\\', "/");
            return format!("{}{}", t.trim_end_matches('/'), &p[4..]);
        }
        if commands::is_drive_path(&p) {
            return format!("{}{}", p[..1].to_ascii_uppercase(), &p[1..]);
        }
        p
    }

    /// The project folder, worked out (in its Windows form for a project on a drive).
    fn root_path(&self) -> PathBuf {
        if self.on_drive() {
            normal(Path::new(&self.windows_form(&self.root.to_string_lossy())))
        } else {
            normal(&self.root)
        }
    }

    fn abs(&self, p: &str) -> PathBuf {
        let p = p.trim_matches(['"', '\'']);
        let drive = self.on_drive();
        let p = if drive {
            self.windows_form(p)
        } else {
            p.to_string()
        };
        let p = if let Some(rest) = p.strip_prefix("~/") {
            dirs_home().join(rest)
        } else {
            PathBuf::from(p)
        };
        let absolute = p.is_absolute() || (drive && commands::is_drive_path(&p.to_string_lossy()));
        normal(&if absolute {
            p
        } else {
            self.root_path().join(p)
        })
    }

    fn inside_root(&self, p: &str) -> bool {
        if p.contains('$') || p.contains('`') {
            return false;
        }
        let a = self.abs(p);
        let root = self.root_path();
        a.starts_with(&root) && a != root
    }

    /// The project folder itself (not a path inside it); an empty or variable path never is.
    fn is_root(&self, p: &str) -> bool {
        !p.trim().is_empty()
            && !p.contains('$')
            && !p.contains('`')
            && self.abs(p) == self.root_path()
    }

    fn in_temp(&self, p: &Path) -> bool {
        self.temp_dirs.iter().any(|t| {
            let t = if self.on_drive() {
                normal(Path::new(&self.windows_form(&t.to_string_lossy())))
            } else {
                normal(t)
            };
            p.starts_with(&t) && p != t
        })
    }

    /// A process this run started: a job of the step's shell (`%1`, `$!`), a number the runner noted or the system
    /// tells is the run's (`belongs`), or a local test server this session started, named by its words or its port.
    fn own_process(&self, target: &str) -> bool {
        let t = target.trim().trim_matches(['"', '\'']);
        if t.starts_with('%') || t == "$!" {
            return true;
        }
        if let Ok(pid) = t.parse::<u32>() {
            return self.own_pids.contains(&pid)
                || self.belongs.is_some_and(|b| b(pid, &self.root))
                || self.listens_on_own_server_port(pid);
        }
        // `php.exe port 8765`: the words a request for an own server's process is made of.
        let p = procgrant::parse(t);
        if let (Some(port), None) = (p.port, &p.cmd)
            && self.own_server_ports().contains(&port)
        {
            return true;
        }
        // `pkill -f "php -S 127.0.0.1:8765"`: the words of a server this session started (a program with its
        // arguments, never a bare name like `php`, which would stop every PHP process).
        if t.contains(' ') && self.own_servers.iter().any(|s| s.contains(t)) {
            return true;
        }
        // `kill $(lsof -t -i:8765)`: the port of a server this session started.
        let ports: Vec<&str> = t
            .split(|c: char| !c.is_ascii_digit())
            .filter(|n| n.len() >= 2 && n.len() <= 5)
            .collect();
        (t.starts_with("$(") || t.starts_with('`'))
            && t.contains("lsof")
            && !ports.is_empty()
            && ports.iter().all(|p| {
                self.own_servers
                    .iter()
                    .any(|s| s.contains(&format!(":{p}")) || s.split_whitespace().any(|w| w == *p))
            })
    }

    /// The ports of the local test servers this session started.
    fn own_server_ports(&self) -> Vec<u16> {
        let mut out = Vec::new();
        for s in &self.own_servers {
            for w in s.split(|c: char| !c.is_ascii_digit() && c != ':') {
                let p = w.rsplit_once(':').map_or(w, |(_, p)| p);
                if p.len() >= 2
                    && p.len() <= 5
                    && let Ok(n) = p.parse::<u16>()
                {
                    out.push(n);
                }
            }
        }
        out
    }

    /// A process listening on the port of a test server this session started is that server.
    fn listens_on_own_server_port(&self, pid: u32) -> bool {
        match self.describe.map(|d| d(pid)) {
            Some(Seen::Is(i)) => {
                let own = self.own_server_ports();
                i.ports.iter().any(|p| own.contains(p))
            }
            _ => false,
        }
    }

    /// Whether a process grant's words cover what a stop names: a process number is looked up (program, command
    /// line, port); words are matched as words. A grant of an older kind (an exact target) still covers that target.
    fn process_covered(&self, granted: &str, wanted: &str) -> bool {
        if granted.eq_ignore_ascii_case(wanted) {
            return true;
        }
        let p: Pattern = procgrant::parse(granted);
        let w = wanted.trim().trim_matches(['"', '\'']);
        if let Ok(pid) = w.parse::<u32>() {
            return match self.describe.map(|d| d(pid)) {
                Some(Seen::Is(i)) => {
                    if p.own {
                        self.own_process(w) || procgrant::looks_like_test_server(&i)
                    } else {
                        p.matches_info(&i)
                    }
                }
                _ => p.own && self.own_process(w),
            };
        }
        if p.own {
            return self.own_process(w);
        }
        p.matches_words(w)
    }

    /// `pid=$(netstat -ano | grep ":8765 " ...); taskkill //PID $pid`: a process left as a variable, found in the same
    /// command by the port of a test server this session started, is that server.
    fn found_by_own_port(&self, target: &str, command: &str) -> bool {
        let t = target.trim().trim_matches(['"', '\'']);
        if !(t.starts_with('$') && !t.starts_with("$(") && t != "$!") {
            return false;
        }
        self.own_servers.iter().any(|s| {
            s.split(|c: char| !c.is_ascii_digit() && c != ':')
                .filter_map(|w| w.rsplit_once(':').map(|(_, p)| p))
                .filter(|p| p.len() >= 2 && p.len() <= 5)
                .any(|port| {
                    let key = format!(":{port}");
                    command.match_indices(&key).any(|(i, _)| {
                        !command[i + key.len()..].starts_with(|c: char| c.is_ascii_digit())
                    })
                })
        })
    }

    /// An address under the one the run's copy is served at (whole path words only, no `..`).
    fn own_url(&self, u: &str) -> bool {
        let u = u.trim().trim_matches(['"', '\'']);
        !u.contains("..")
            && self.own_urls.get().iter().any(|b| {
                let b = b.trim_end_matches('/');
                u.strip_prefix(b)
                    .is_some_and(|r| r.is_empty() || r.starts_with(['/', '?', '#']))
            })
    }

    fn is_own(&self, p: &Path) -> bool {
        self.own_files.iter().any(|f| {
            let f = normal(f);
            p.starts_with(&f)
        })
    }

    fn plan_host(&self, h: &str) -> bool {
        self.plan_hosts.iter().any(|p| same_host(p, h))
            || self.grants.iter().any(|g| {
                let (t, gh) = split_host(&g.target);
                gh.as_deref().is_some_and(|x| same_host(x, h))
                    || (g.target_kind == "host" && same_host(&t, h))
            })
    }

    fn scratch_db(&self, name: &str) -> bool {
        let n = name.to_lowercase();
        if n == ":memory:" {
            return true;
        }
        if n.ends_with(".db") || n.ends_with(".sqlite") || n.ends_with(".sqlite3") {
            let p = self.abs(name);
            return self.inside_root(name) || self.in_temp(&p);
        }
        ["test", "scratch", "tmp", "temp", "copy", "dev"]
            .iter()
            .any(|w| n.contains(w))
    }
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// A path with `.` and `..` worked out (no file system access; the file may not exist yet).
fn normal(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    // /tmp is /private/tmp on a Mac.
    let s = out.to_string_lossy().to_string();
    if let Some(rest) = s.strip_prefix("/private/tmp") {
        return PathBuf::from(format!("/tmp{rest}"));
    }
    out
}

fn same_path(a: &Path, b: &Path) -> bool {
    normal(a) == normal(b)
}

/// A remote path under a granted folder (text compare, by whole parts).
fn under(p: &str, folder: &str) -> bool {
    let f = folder.trim_end_matches('/');
    p == f || p.starts_with(&format!("{f}/")) || f.is_empty()
}

fn same_host(a: &str, b: &str) -> bool {
    let n = |h: &str| h.rsplit('@').next().unwrap_or(h).trim().to_lowercase();
    n(a) == n(b)
}

/// "php-fpm on basevm376" / "php-fpm@basevm376" → ("php-fpm", Some("basevm376")).
fn split_host(t: &str) -> (String, Option<String>) {
    if let Some((a, h)) = t.rsplit_once(" on ") {
        return (a.trim().to_string(), Some(h.trim().to_string()));
    }
    if !t.contains("://")
        && !t.starts_with('/')
        && let Some((a, h)) = t.rsplit_once('@')
        && !a.is_empty()
        && !h.is_empty()
        && !h.contains('/')
    {
        return (a.to_string(), Some(h.to_string()));
    }
    (t.trim().to_string(), None)
}

/// A service's name without its version or suffix, so a grant for php-fpm covers php8.3-fpm.
fn service_name(s: &str) -> String {
    let s = s.to_lowercase();
    let s = s.strip_suffix(".service").unwrap_or(&s);
    s.chars()
        .filter(|c| !c.is_ascii_digit() && *c != '.')
        .collect()
}

fn parse_grant_action(a: &str) -> Option<Action> {
    match a.trim().to_lowercase().as_str() {
        "*" | "all" | "any" => Some(Action::Delete),
        other => Action::parse(other),
    }
}

/// What a granted action also covers: restart covers reading, reloading and stopping the same service; write covers
/// reading and running; deploy covers write; delete covers write. Never-list actions are never implied.
fn action_covers(granted: Action, wanted: Action, kind: Kind) -> bool {
    use Action::*;
    if granted == wanted || wanted == Read {
        return true;
    }
    match granted {
        Restart => wanted == Stop,
        Stop => wanted == Restart,
        Write => {
            matches!(wanted, Run)
                || (kind == Kind::Path && wanted == Deploy)
                || (kind == Kind::Url && wanted == Deploy)
        }
        Deploy => matches!(wanted, Write | Run),
        Delete => matches!(wanted, Write | Run | Deploy | Restart | Stop),
        _ => false,
    }
}

const SECRET_NAMES: &[&str] = &[
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    ".netrc",
    ".pgpass",
    "credentials",
    ".my.cnf",
    "keychain",
    "secrets",
    ".npmrc",
    "known_hosts_private",
];

/// A file that holds keys or passwords.
pub fn is_secret(p: &str) -> bool {
    let l = p.to_lowercase();
    let name = l.rsplit(['/', '\\']).next().unwrap_or(&l);
    if name.ends_with(".pub") {
        return false;
    }
    SECRET_NAMES.iter().any(|s| name.starts_with(s))
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"]
            .iter()
            .any(|e| name.ends_with(e))
        || name == ".env"
        || name.starts_with(".env.")
        || l.contains("/.aws/")
        || l.contains("/.gnupg/")
}

/// The command split at `&&`, `||`, `;`, `|` and new lines (for the project's never patterns).
/// The ops code can read inside unknown parts: every run of words after the unknown program, parsed again
/// (`wrap rm -rf /` holds `rm -rf /`). Only what the parser knows comes out; a model is never asked here.
fn hidden_ops(unknown: &[String]) -> Vec<Op> {
    let mut out: Vec<Op> = Vec::new();
    for u in unknown {
        // A remote part comes as "on <host>: <command>": what is read inside it acts on that host.
        let (host, inner) = match u.strip_prefix("on ").and_then(|r| r.split_once(": ")) {
            Some((h, c)) => (Some(h.trim().to_string()), c),
            None => (None, u.as_str()),
        };
        let words: Vec<&str> = inner.split_whitespace().collect();
        for i in 1..words.len() {
            for mut o in commands::parse(&words[i..].join(" ")).ops {
                if o.host.is_none() {
                    o.host = host.clone();
                }
                if !out.contains(&o) {
                    out.push(o);
                }
            }
        }
    }
    out
}

fn segments(command: &str) -> Vec<String> {
    command
        .split(['\n', ';', '|', '&'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The target a grant for accounts, logins and permissions has (kind service).
pub const ACCOUNTS: &str = "accounts";

/// A command part that changes users, passwords, logins, owners or access rights.
pub fn touches_accounts(part: &str) -> bool {
    let all: Vec<String> = part
        .split_whitespace()
        .map(|w| w.trim_matches(['"', '\'', '(', ')']).to_lowercase())
        .collect();
    // Past wrappers (`sudo -u root`, `env A=b`), their options and option values.
    let mut at = 0;
    while let Some(w) = all.get(at) {
        if matches!(w.as_str(), "sudo" | "doas" | "env" | "command" | "exec") || w.contains('=') {
            at += 1;
        } else if w.starts_with('-') {
            at += if matches!(w.as_str(), "-u" | "-g" | "-c" | "-h" | "-p" | "-s") {
                2
            } else {
                1
            };
        } else {
            break;
        }
    }
    let words = &all[at.min(all.len())..];
    let Some(first) = words.first() else {
        return false;
    };
    let name = first.rsplit('/').next().unwrap_or(first);
    if matches!(
        name,
        "chown"
            | "chgrp"
            | "setfacl"
            | "chattr"
            | "useradd"
            | "usermod"
            | "userdel"
            | "adduser"
            | "deluser"
            | "groupadd"
            | "groupmod"
            | "groupdel"
            | "addgroup"
            | "delgroup"
            | "passwd"
            | "chpasswd"
            | "chsh"
            | "dscl"
            | "sysadminctl"
            | "dseditgroup"
            | "visudo"
            | "net"
    ) {
        return true;
    }
    if name == "security"
        && words.get(1).is_some_and(|w| {
            w.starts_with("add-")
                || w.starts_with("delete-")
                || w.starts_with("set-")
                || w == "authorizationdb"
        })
    {
        return true;
    }
    // A program that only reads (`grep -i login`, `ls admin`), and a fetch (`curl …/login`, judged by its address and
    // method like any other), has no login subcommand: its words are what it looks for.
    if commands::only_reads(name) || matches!(name, "curl" | "wget") {
        return false;
    }
    // `gh auth login`, `npm login`, `docker login`, `aws configure`, `gcloud auth ...`.
    words.iter().skip(1).take(2).any(|w| {
        matches!(
            w.as_str(),
            "login" | "logout" | "adduser" | "auth" | "configure" | "token"
        )
    }) && !matches!(words.get(1).map(String::as_str), Some("status"))
        && !words
            .iter()
            .any(|w| w == "status" || w == "list" || w == "whoami")
}

/// A never pattern: words with `*` as a wildcard, matched at the start of a part ("git push*", "*deploy.sh*").
pub fn glob(pattern: &str, part: &str) -> bool {
    let p = pattern.trim().to_lowercase();
    let s = part.trim().to_lowercase();
    if p.is_empty() {
        return false;
    }
    if !p.contains('*') {
        return s == p || s.starts_with(&format!("{p} "));
    }
    let pieces: Vec<&str> = p.split('*').collect();
    let mut at = 0;
    for (i, piece) in pieces.iter().enumerate() {
        if piece.is_empty() {
            continue;
        }
        match s[at..].find(piece) {
            Some(found) if i > 0 || found == 0 => at += found + piece.len(),
            _ => return false,
        }
    }
    p.ends_with('*') || at == s.len()
}

// --- grants from the owner's words ---------------------------------------------------------------------------------

/// Reads an "Allowed:" line ("restart php-fpm on basevm376, write /var/www/site on basevm376, deploy to basevm376")
/// into structured grants: (kind, target with " on host", action). Phrases it can't read are left out (the start
/// form asks about them).
pub fn grants_from_words(text: &str) -> Vec<(String, String, String)> {
    let text = text
        .trim()
        .trim_start_matches("Allowed:")
        .trim_start_matches("allowed:");
    let mut out = Vec::new();
    for phrase in text.split([',', ';']).flat_map(|p| p.split(" and ")) {
        let words: Vec<&str> = phrase.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let verb = words[0].to_lowercase();
        let action = match verb.as_str() {
            "read" | "check" | "see" | "view" | "inspect" => Action::Read,
            "run" | "execute" => Action::Run,
            "write" | "edit" | "change" | "update" | "create" | "use" | "modify" => Action::Write,
            "restart" | "reload" | "start" => Action::Restart,
            "stop" | "kill" => Action::Stop,
            "deploy" | "upload" | "push" | "publish" | "copy" | "sync" => Action::Deploy,
            "delete" | "remove" | "clear" | "drop" => Action::Delete,
            _ => continue,
        };
        let mut rest: Vec<&str> = words[1..]
            .iter()
            .copied()
            .filter(|w| !matches!(*w, "to" | "the" | "in" | "into"))
            .collect();
        let mut host = None;
        if let Some(i) = rest.iter().position(|w| *w == "on" || *w == "at") {
            host = rest.get(i + 1).map(|h| h.trim_end_matches('.').to_string());
            rest.truncate(i);
        }
        let mut kind = None;
        if let Some(first) = rest.first()
            && let Some(k) = Kind::parse(first)
        {
            kind = Some(k);
            rest.remove(0);
        }
        if let Some(last) = rest.last()
            && let Some(k) = Kind::parse(last)
        {
            kind = kind.or(Some(k));
            rest.pop();
        }
        let target = rest.join(" ");
        let target = target.trim_matches(['`', '"', '\'', '.']).to_string();
        let (kind, target, host) = if target.is_empty() {
            match host {
                Some(h) => (Kind::Host, h, None),
                None => continue,
            }
        } else if kind.is_none()
            && host.is_none()
            && action == Action::Deploy
            && !target.contains('/')
        {
            (Kind::Host, target, None)
        } else {
            let k = kind.unwrap_or(
                if target.starts_with('/') || target.starts_with('~') || target.starts_with('.') {
                    Kind::Path
                } else if target.starts_with("http") {
                    Kind::Url
                } else if matches!(action, Action::Restart | Action::Stop) {
                    Kind::Service
                } else {
                    Kind::Program
                },
            );
            (k, target, host)
        };
        let target = match host {
            Some(h) => format!("{target} on {h}"),
            None => target,
        };
        out.push((
            kind.as_str().to_string(),
            target,
            action.as_str().to_string(),
        ));
    }
    out
}

/// Turns the plan's word grants (kept by the import) into structured ones, once each. An Allowed line the planner
/// proposed is not a grant: only the start form makes it one, when the owner signs it.
pub fn upgrade_word_grants(db: &Db, plan_id: i64) -> Res<usize> {
    let all = db::grants_for(db, plan_id, None)?;
    let mut steps_grants = Vec::new();
    for s in db::steps(db, plan_id)? {
        steps_grants.extend(
            db::grants_for(db, plan_id, Some(s.id))?
                .into_iter()
                .filter(|g| g.step_id == Some(s.id)),
        );
    }
    let mut every: Vec<Grant> = all;
    every.extend(steps_grants);
    let mut added = 0;
    for w in every
        .iter()
        .filter(|g| g.target_kind == "words" && g.granted_by != super::slices::PROPOSED_BY)
    {
        for (kind, target, action) in grants_from_words(&w.target) {
            let exists = every.iter().any(|g| {
                g.step_id == w.step_id
                    && g.target_kind == kind
                    && g.target == target
                    && g.action == action
            });
            if !exists {
                db::grant_add(
                    db,
                    plan_id,
                    &NewGrant {
                        step_id: w.step_id,
                        target_kind: &kind,
                        target: &target,
                        action: &action,
                        granted_by: &w.granted_by,
                        why: &format!("from the plan's words: {}", w.target),
                    },
                )?;
                added += 1;
            }
        }
    }
    Ok(added)
}

/// The hosts a plan names: in its brief, steps and grants (`ssh host`, `user@host`, addresses, `on host`).
pub fn plan_hosts(db: &Db, plan_id: i64) -> Res<Vec<String>> {
    let plan = db::plan_get(db, plan_id)?;
    let mut text = String::new();
    text.push_str(&plan.brief.goal);
    for l in plan.brief.done_when.iter().chain(&plan.brief.constraints) {
        text.push('\n');
        text.push_str(l);
    }
    for d in &plan.brief.design {
        text.push('\n');
        text.push_str(&d.text);
    }
    for s in db::steps(db, plan_id)? {
        text.push('\n');
        text.push_str(&s.title);
        text.push('\n');
        text.push_str(&s.goal);
        for l in s.details.iter().chain(&s.requirements) {
            text.push('\n');
            text.push_str(l);
        }
        for c in db::checks(db, plan_id, Some(s.id))? {
            text.push('\n');
            text.push_str(&c.spec.to_string());
        }
    }
    for c in db::checks(db, plan_id, None)? {
        text.push('\n');
        text.push_str(&c.spec.to_string());
    }
    let mut hosts = hosts_in_text(&text);
    for g in db::grants_for(db, plan_id, None)? {
        let (t, h) = split_host(&g.target);
        if let Some(h) = h {
            hosts.push(h);
        }
        if g.target_kind == "host" {
            hosts.push(t);
        }
    }
    hosts.sort();
    hosts.dedup();
    Ok(hosts)
}

/// Host names in free text.
pub fn hosts_in_text(text: &str) -> Vec<String> {
    use regex::Regex;
    use std::sync::OnceLock;
    static RES: OnceLock<Vec<Regex>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        vec![
            Regex::new(r"https?://(?:[^@/\s]+@)?([A-Za-z0-9.-]+)").unwrap(),
            Regex::new(r"\bssh\s+(?:-\S+\s+(?:\S+\s+)?)*(?:[\w.-]+@)?([A-Za-z0-9][\w.-]*)")
                .unwrap(),
            Regex::new(r"\b[\w.-]+@([A-Za-z0-9][\w-]*(?:\.[\w-]+)*)").unwrap(),
            Regex::new(r"\b(?:on|to|at|host)\s+`?([A-Za-z][\w-]*\d[\w-]*)`?").unwrap(),
            Regex::new(
                r"\b((?:[a-z0-9-]+\.)+(?:com|net|org|io|dev|site|top|app|co|uk|de|info|biz))\b",
            )
            .unwrap(),
        ]
    });
    let mut out: Vec<String> = Vec::new();
    for re in res {
        for c in re.captures_iter(text) {
            let h = c[1].trim_end_matches('.').to_lowercase();
            if h.contains('.')
                && h.split('.')
                    .next_back()
                    .is_some_and(|tld| tld.chars().all(|c| c.is_ascii_digit()))
                && h.split('.').count() != 4
            {
                continue;
            }
            if !h.is_empty() && !out.contains(&h) && !commands::is_local_host(&h) {
                out.push(h);
            }
        }
    }
    out
}

/// Why a grant lets an op go ahead: "grant 3: restart service php-fpm"; an owner's decision carries its reminder
/// ("grant 3: you allowed deploy host basevm376 on 8 Dec, for this project").
pub fn grant_why(g: &Grant) -> String {
    if g.granted_by == "owner" {
        format!("grant {}: {}", g.id, g.reminder())
    } else {
        format!(
            "grant {}: {} {} {}",
            g.id, g.action, g.target_kind, g.target
        )
    }
}

/// Why an op is refused by the owner's remembered no.
pub fn denied_why(g: &Grant) -> String {
    format!(
        "decision {}: {}; do the step without it (to change it, the owner says so in any chat of this project)",
        g.id,
        g.reminder()
    )
}

/// A path no run deletes whatever its grants say: a drive or the file system's root, a folder right under it (/etc,
/// /usr, /Users, C:\\Windows), or the home folder and what holds it.
fn vital_path(p: &Path) -> bool {
    let names = p
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if names <= 1 {
        return true;
    }
    crate::agent_config::home_dir().is_some_and(|h| h.starts_with(p))
}

/// The decisions a gate answer followed ("grant 3: ...", "reading; grant 3: ..." or "decision 4: ..."), by id.
fn followed_ids(d: &Decision) -> Vec<i64> {
    let (w, mark) = match d {
        Decision::Allow(w) => (w, "grant "),
        Decision::Never(w) => (w, "decision "),
        Decision::Need(_) | Decision::Wait(_) => return Vec::new(),
    };
    w.split("; ")
        .filter_map(|part| {
            part.strip_prefix(mark)?
                .split(':')
                .next()?
                .trim()
                .parse()
                .ok()
        })
        .collect()
}

// --- the gate for a running step's session (agent.rs asks here first) ----------------------------------------------

/// The decision ids a session has seen followed, and the (id, reminder) lines not yet taken for the timeline.
type Followed = (Vec<i64>, Vec<(i64, String)>);

/// A v2 step session's gate, with the model that reads unknown commands and what it refused.
pub struct SessionGate {
    gate: std::sync::Mutex<Gate>,
    judge: Option<Box<dyn Judge + Send + Sync>>,
    refused: std::sync::Mutex<Vec<(String, Decision)>>,
    /// Files outside the project the step changed, with what was kept of each ("kept the original", "a new file").
    outside: std::sync::Mutex<Vec<(PathBuf, String)>>,
    /// The owner's decisions this session followed, once each: (id, reminder), taken by the runner for the timeline.
    followed: std::sync::Mutex<Followed>,
    /// The database the run's decisions are in: one the owner took back (in any chat, any process) stops holding.
    db: std::sync::Mutex<Option<Db>>,
    /// The model's reading of each unknown command, by its text: one model call per command in a session.
    readings: std::sync::Mutex<std::collections::HashMap<String, Option<Vec<Op>>>>,
    /// The per-file lock this session writes under (none with one lane: no lock is taken).
    lock: std::sync::Mutex<Option<LaneLock>>,
    /// The files a whole read was answered with an outline for (index_first): the next whole read of one passes.
    outlined: std::sync::Mutex<std::collections::HashSet<OutlinedRead>>,
}

/// Where a lane takes its files: the database, the run, the lane and why it works (for the others to read).
struct LaneLock {
    db: Db,
    run: String,
    lane: i64,
    why: String,
    wait: std::time::Duration,
}

/// A reading already made, handed to the gate as its judge (the gate's lock is not held while a model reads).
struct Read(Option<Vec<Op>>);
impl Judge for Read {
    fn read(&self, _command: &str) -> Option<Vec<Op>> {
        self.0.clone()
    }
}

impl SessionGate {
    /// The reading of an unknown command: kept, or asked of the judge now when `may_ask` (outside any lock).
    fn reading(&self, command: &str, may_ask: bool) -> Option<Read> {
        let judge = self.judge.as_deref()?;
        if commands::parse(command).unknown.is_empty() {
            return None;
        }
        if let Some(r) = self
            .readings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(command)
        {
            return Some(Read(r.clone()));
        }
        if !may_ask {
            return None;
        }
        let r = judge.read(command);
        self.readings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(command.to_string(), r.clone());
        Some(Read(r))
    }
}

type Sessions = std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<SessionGate>>>;

fn sessions() -> &'static Sessions {
    static S: std::sync::OnceLock<Sessions> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// Puts a step session under the v2 gate: every tool it asks for is answered by `gate` alone (agent.rs).
pub fn gate_session(session_id: &str, gate: Gate, judge: Option<Box<dyn Judge + Send + Sync>>) {
    let sg = SessionGate {
        gate: std::sync::Mutex::new(gate),
        judge,
        refused: Default::default(),
        outside: Default::default(),
        followed: Default::default(),
        db: Default::default(),
        readings: Default::default(),
        lock: Default::default(),
        outlined: Default::default(),
    };
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(session_id.to_string(), std::sync::Arc::new(sg));
}

/// A read a session was answered with an outline for: the file and its line range (None: the whole file).
type OutlinedRead = (PathBuf, Option<(usize, usize)>);

/// PLAN-SLIM step 8: the outline answer to a big read of a project source file in a step session (see index_first),
/// None to let the call go on: not a step session, no such read, a file outside the project, or the same read (file
/// and range) already answered with its outline in this session. A command with several reads is answered for the
/// first big one.
pub fn session_index_first(
    session_id: &str,
    tool: &str,
    input: &serde_json::Value,
) -> Option<String> {
    let reads = super::index_first::targets(tool, input);
    if reads.is_empty() {
        return None;
    }
    let sg = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned()?;
    for t in reads {
        let given = match &t.cwd {
            Some(c) if !Path::new(&t.path).is_absolute() && !t.path.starts_with('~') => {
                format!("{c}/{}", t.path)
            }
            _ => t.path.clone(),
        };
        let (abs, rel) = {
            let g = sg.gate.lock().unwrap_or_else(|e| e.into_inner());
            if !g.inside_root(&given) {
                continue;
            }
            let abs = g.abs(&given);
            let rel = abs
                .strip_prefix(g.root_path())
                .unwrap_or(&abs)
                .to_string_lossy()
                .replace('\\', "/");
            (abs, rel)
        };
        let mut outlined = sg.outlined.lock().unwrap_or_else(|e| e.into_inner());
        if outlined.contains(&(abs.clone(), t.lines)) {
            continue;
        }
        if let Some(a) = super::index_first::answer(&abs, &rel, t.lines) {
            outlined.insert((abs, t.lines));
            return Some(a);
        }
    }
    None
}

pub fn ungate_session(session_id: &str) {
    let gone = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
    // The turn or piece ended: its files go back to the other lanes.
    if let Some(sg) = gone
        && let Some(l) = sg.lock.lock().unwrap_or_else(|e| e.into_inner()).take()
    {
        super::locks::release_session(&l.db, session_id).ok();
    }
}

/// Puts the session under the per-file lock as `lane` of `run` (lanes plan step 6): its first write to a file takes
/// the file, a write to a file another live lane holds waits, and the files go back when the session is ungated.
pub fn session_lock(session_id: &str, db: Db, run: &str, lane: i64, why: &str) {
    if let Some(sg) = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
    {
        *sg.lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(LaneLock {
            db,
            run: run.to_string(),
            lane,
            why: why.to_string(),
            wait: super::locks::MAX_WAIT,
        });
    }
}

/// How long a write waits for a file another lane holds (tests make it short).
pub fn session_set_wait(session_id: &str, wait: std::time::Duration) {
    if let Some(sg) = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        && let Some(l) = sg.lock.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
    {
        l.wait = wait;
    }
}

/// Takes the file an allowed edit writes, waiting while another live lane holds it. `Some(words)` when it never
/// came free. Without a lock (one lane) nothing is taken.
fn take_file(
    sg: &SessionGate,
    session_id: &str,
    tool: &str,
    input: &serde_json::Value,
) -> Option<String> {
    if !matches!(tool, "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
        return None;
    }
    let (db, run, lane, why, wait) = {
        let l = sg.lock.lock().unwrap_or_else(|e| e.into_inner());
        let l = l.as_ref()?;
        (l.db.clone(), l.run.clone(), l.lane, l.why.clone(), l.wait)
    };
    let f = input["file_path"]
        .as_str()
        .or_else(|| input["notebook_path"].as_str())?;
    let path = sg
        .gate
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .abs(f)
        .to_string_lossy()
        .to_string();
    let live = |s: &str| {
        sessions()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(s)
    };
    match super::locks::acquire(
        &db,
        &run,
        &path,
        lane,
        session_id,
        &why,
        &live,
        super::locks::default_poll(),
        wait,
    ) {
        Ok(Ok(())) => None,
        Ok(Err(h)) => Some(h.words()),
        Err(_) => None,
    }
}

/// The runner tracks a process the step started (its own; it may stop it).
pub fn session_own_pid(session_id: &str, pid: u32) {
    if let Some(sg) = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
    {
        sg.gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .own_pid(pid);
    }
}

/// A grant given while the step runs (an Inbox answer): the session's gate sees it at once.
pub fn session_add_grant(session_id: &str, g: Grant) {
    if let Some(sg) = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
    {
        sg.gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .grants
            .push(g);
    }
}

/// The session's gate checks its decisions against `db` before each answer, so one taken back in any chat of the
/// project (also from another process) stops holding at once.
pub fn session_watch(session_id: &str, db: Db) {
    if let Some(sg) = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
    {
        *sg.db.lock().unwrap_or_else(|e| e.into_inner()) = Some(db);
    }
}

/// Drops the decisions of a gate that were taken back in the database (skipped when the database is busy).
fn drop_taken_back(sg: &SessionGate) {
    let Some(db) = sg.db.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    let ids: Vec<i64> = {
        let g = sg.gate.lock().unwrap_or_else(|e| e.into_inner());
        g.grants
            .iter()
            .chain(g.denied.iter())
            .map(|x| x.id)
            .collect()
    };
    if ids.is_empty() {
        return;
    }
    let gone: Vec<i64> = {
        let Some(c) = db.try_conn() else {
            return;
        };
        let list = ids
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let Ok(mut q) = c.prepare(&format!(
            "SELECT id FROM v2_grants WHERE revoked_at IS NOT NULL AND id IN ({list})"
        )) else {
            return;
        };
        q.query_map([], |r| r.get::<_, i64>(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    };
    if !gone.is_empty() {
        let mut g = sg.gate.lock().unwrap_or_else(|e| e.into_inner());
        g.grants.retain(|x| !gone.contains(&x.id));
        g.denied.retain(|x| !gone.contains(&x.id));
    }
}

/// A remembered "no" given while the step runs: the session's gate refuses it at once.
pub fn session_add_denial(session_id: &str, g: Grant) {
    if let Some(sg) = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
    {
        sg.gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .denied
            .push(g);
    }
}

/// A decision taken back while steps run: no session's gate holds it any longer.
pub fn session_drop_grant(grant_id: i64) {
    for sg in sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
    {
        let mut g = sg.gate.lock().unwrap_or_else(|e| e.into_inner());
        g.grants.retain(|x| x.id != grant_id);
        g.denied.retain(|x| x.id != grant_id);
    }
}

/// The owner's decisions a session followed since the runner last asked (each once per session), with the reminder
/// ("you allowed ... on 8 Dec, for this plan").
pub fn session_take_followed(session_id: &str) -> Vec<(i64, String)> {
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .map(|sg| std::mem::take(&mut sg.followed.lock().unwrap_or_else(|e| e.into_inner()).1))
        .unwrap_or_default()
}

/// The gate's answer for a session's tool request; None when the session is not a v2 step session. An unknown
/// command is read by the session's model first (once per command text, with no lock held).
pub fn session_decide(session_id: &str, tool: &str, input: &serde_json::Value) -> Option<Decision> {
    session_decide_with(session_id, tool, input, true)
}

/// As `session_decide`; with `may_ask` false (the caller holds a lock a model session needs) only readings already
/// made are used, and an unread unknown command is a question as with no model.
pub fn session_decide_with(
    session_id: &str,
    tool: &str,
    input: &serde_json::Value,
    may_ask: bool,
) -> Option<Decision> {
    let sg = sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned()?;
    drop_taken_back(&sg);
    let read = match tool {
        "Bash" | "PowerShell" => {
            sg.reading(input["command"].as_str().unwrap_or("").trim(), may_ask)
        }
        _ => None,
    };
    let (mut d, outside, run_id) = {
        let mut g = sg.gate.lock().unwrap_or_else(|e| e.into_inner());
        let d = g.tool(tool, input, read.as_ref().map(|j| j as &dyn Judge));
        let outside = if d.allowed() {
            std::mem::take(&mut g.outside)
        } else {
            g.outside.clear();
            vec![]
        };
        (d, outside, g.run_id.clone())
    };
    // Before the tool runs: the original of each outside file it writes is kept beside the run's return point.
    for p in outside {
        let said = if run_id.is_empty() {
            "not kept (no return point)".to_string()
        } else {
            crate::return_points::keep_outside(&run_id, &p).unwrap_or_else(|e| e)
        };
        sg.outside
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((p, said));
    }
    // The file goes to this lane at its first write; one held by another live lane is waited for.
    if d.allowed()
        && let Some(words) = take_file(&sg, session_id, tool, input)
    {
        d = Decision::Wait(words);
    }
    for id in followed_ids(&d) {
        let owner = {
            let g = sg.gate.lock().unwrap_or_else(|e| e.into_inner());
            g.grants
                .iter()
                .chain(g.denied.iter())
                .find(|x| x.id == id && x.granted_by == "owner")
                .map(|x| x.reminder())
        };
        let mut f = sg.followed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(reminder) = owner
            && !f.0.contains(&id)
        {
            f.0.push(id);
            f.1.push((id, reminder));
        }
    }
    if !d.allowed() {
        let what = match tool {
            "Bash" | "PowerShell" => input["command"].as_str().unwrap_or("").to_string(),
            _ => format!("{tool} {}", input["file_path"].as_str().unwrap_or("")),
        };
        sg.refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((what, d.clone()));
    }
    Some(d)
}

/// The files outside the project a session changed since the runner last asked, with what was kept of each.
pub fn session_take_outside(session_id: &str) -> Vec<(PathBuf, String)> {
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .map(|sg| std::mem::take(&mut *sg.outside.lock().unwrap_or_else(|e| e.into_inner())))
        .unwrap_or_default()
}

/// What the gate refused in a session since the runner last asked.
pub fn session_take_refused(session_id: &str) -> Vec<(String, Decision)> {
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .map(|sg| std::mem::take(&mut *sg.refused.lock().unwrap_or_else(|e| e.into_inner())))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::v2::db::{NewStep, plan_open, step_add};

    fn grant(id: i64, kind: &str, target: &str, action: &str) -> Grant {
        Grant {
            id,
            plan_id: 1,
            step_id: None,
            target_kind: kind.into(),
            target: target.into(),
            action: action.into(),
            granted_by: "owner".into(),
            why: String::new(),
            ..Default::default()
        }
    }

    fn gate() -> Gate {
        let mut g = Gate::new(Path::new("/work/site"), Path::new("/work/site/PLAN.md"));
        g.temp_dirs = vec![PathBuf::from("/tmp")];
        g.plan_hosts = vec!["basevm376".into()];
        g
    }

    fn allowed(g: &mut Gate, c: &str) -> bool {
        g.command(c, None).allowed()
    }

    /// Found in the Mac live proof (step 31): writing into the project folder itself (`cp x .`, a grant request for
    /// the project's own path) was asked as a grant, though writing inside the project is always allowed. Deleting or
    /// rewriting the folder itself stays guarded.
    #[test]
    fn writing_into_the_project_folder_itself_is_allowed_and_deleting_it_is_not() {
        let op = |t: &str| Op {
            kind: Kind::Path,
            target: t.into(),
            action: Action::Write,
            host: None,
        };
        let mut g = gate();
        assert!(
            allowed(&mut g, "cp /tmp/x.txt ."),
            "{:?}",
            g.command("cp /tmp/x.txt .", None)
        );
        let root = op("/work/site");
        assert!(
            g.ops(std::slice::from_ref(&root), "write path /work/site")
                .allowed()
        );
        let root_slash = op("/work/site/");
        assert!(
            g.ops(std::slice::from_ref(&root_slash), "write path /work/site/")
                .allowed()
        );
        assert!(!allowed(&mut g, "rm -rf ."));
        assert!(!allowed(&mut g, "rm -rf /work/site"));
        let empty = op("");
        assert!(!g.ops(std::slice::from_ref(&empty), "write path").allowed());
    }

    /// Mac live proof (step 31): a proof `node -e "..."` was refused as "node running inline code", yet a grant
    /// question for those words was answered "already allowed (the project's own command)", so the step looped. A
    /// part the parser cannot read is now asked the same way both times, and a grant for its words opens it.
    #[test]
    fn a_part_the_parser_cannot_read_is_asked_both_ways_and_opened_by_its_grant() {
        let cmd =
            "node -e \"import('./src/slug.js').then(m=>process.exit(m.slug('A')==='a'?0:1))\"";
        let mut g = gate();
        assert!(!allowed(&mut g, cmd), "{:?}", g.command(cmd, None));
        assert!(commands::is_unknown_part("node running inline code"));
        assert!(commands::is_unknown_part("frobnicate --all"));
        assert!(!commands::is_unknown_part("./scripts/build.sh"));
        assert!(!commands::is_unknown_part("npm"));
        assert!(matches!(
            g.unknown_part("node running inline code", None),
            Decision::Need(_)
        ));
        g.grants
            .push(grant(7, "program", "node running inline code", "run"));
        assert!(g.unknown_part("node running inline code", None).allowed());
        assert!(allowed(&mut g, cmd), "{:?}", g.command(cmd, None));
        // The grant opens only those words: other inline code stays asked.
        assert!(!allowed(&mut g, "python3 -c 'print(1)'"));
    }

    /// Mac live proof (STABLE-FLOWS 0.1.86): a claim proof made a temp folder with `mktemp -d`, the parser did not
    /// know mktemp, and the step was set aside on a grant question for "run program mktemp -d". A temp file or folder
    /// is the run's own: allowed with no question; a template outside the temp folders is still asked.
    #[test]
    fn mktemp_makes_a_temp_file_of_the_run_with_no_question() {
        let mut g = gate();
        g.temp_dirs.push(std::env::temp_dir());
        let proof = "d=$(mktemp -d) && cp test.sh \"$d/\" && printf '#!/bin/sh\\necho bad\\n' > \"$d/greet.sh\" \
                     && out=$(sh \"$d/test.sh\"); rc=$?; echo \"$out\"; [ $rc -eq 1 ]";
        assert!(allowed(&mut g, proof), "{:?}", g.command(proof, None));
        for c in [
            "mktemp",
            "mktemp -d",
            "mktemp -d -t sf86",
            "mktemp /tmp/x.XXXXXX",
            "mktemp -p /tmp -d",
        ] {
            assert!(allowed(&mut g, c), "{c}: {:?}", g.command(c, None));
        }
        let cleaned =
            "d=$(mktemp -d) && echo hi > \"$d/a.txt\" && cat \"${d}/a.txt\"; rm -rf \"$d\"";
        assert!(allowed(&mut g, cleaned), "{:?}", g.command(cleaned, None));
        // Only the variable set from mktemp is read as a temp path; another one stays what it was.
        assert!(!allowed(&mut g, "d=$(mktemp -d); rm -rf \"$dir\" /etc/x"));
        assert!(!allowed(&mut g, "mktemp -d; rm -rf /var/tmp/other"));
        assert!(!allowed(&mut g, "mktemp /etc/x.XXXXXX"));
        assert!(!allowed(&mut g, "mktemp -p /etc"));
    }

    /// V-1: a grant from the start form lets the step do exactly that, with no blocker.
    #[test]
    fn v1_a_start_form_grant_lets_the_step_do_it() {
        let mut g = gate();
        assert!(matches!(
            g.command("ssh basevm376 'systemctl restart php8.3-fpm'", None),
            Decision::Need(_)
        ));
        g.grants
            .push(grant(3, "service", "php-fpm on basevm376", "restart"));
        let d = g.command("ssh basevm376 'systemctl restart php8.3-fpm'", None);
        assert!(d.allowed(), "{d:?}");
        assert!(d.message().contains("grant 3"));
        // The whole kind: reload and logs are covered too, stop as well (part of a restart).
        assert!(allowed(
            &mut g,
            "ssh basevm376 'sudo systemctl reload php-fpm'"
        ));
        assert!(allowed(
            &mut g,
            "ssh basevm376 'service php8.3-fpm restart'"
        ));
        // Not another service or host.
        assert!(!allowed(&mut g, "ssh basevm376 'systemctl restart nginx'"));
        assert!(!allowed(
            &mut g,
            "ssh basevm377 'systemctl restart php-fpm'"
        ));
        // Deploy to a granted folder.
        g.grants
            .push(grant(4, "path", "/var/www/site on basevm376", "write"));
        assert!(allowed(
            &mut g,
            "rsync -az theme/ basevm376:/var/www/site/theme/"
        ));
        assert!(allowed(
            &mut g,
            "scp build/a.php root@basevm376:/var/www/site/a.php"
        ));
        assert!(!allowed(
            &mut g,
            "scp build/a.php basevm376:/etc/nginx/nginx.conf"
        ));
        // A deploy with --delete needs delete.
        assert!(!allowed(
            &mut g,
            "rsync -az --delete theme/ basevm376:/var/www/site/theme/"
        ));
    }

    /// V-2: read-only checks to a named host, own temp files and own processes need no grant; the same on what the
    /// run did not make is refused.
    #[test]
    fn v2_always_allowed_and_only_own_things() {
        let mut g = gate();
        for c in [
            "ssh basevm376 'tail -n 100 /var/log/nginx/error.log'",
            "ssh basevm376 'systemctl status php-fpm && df -h'",
            "curl -sI https://qanuvi.com/",
            "ls -la /etc",
            "cat src/main.rs | grep fn",
            "cargo test --lib",
            "npm run build",
            "rm -rf build/cache",
            "echo x > src/out.txt",
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        // A host the plan never named.
        assert!(matches!(
            g.command("ssh othervm 'ls /'", None),
            Decision::Need(_)
        ));
        // Own temp file: made, then removed.
        assert!(allowed(&mut g, "echo 1 > /tmp/jagnar-run-x.pid"));
        assert!(allowed(&mut g, "rm -f /tmp/jagnar-run-x.pid"));
        assert!(allowed(
            &mut g,
            "mkdir -p /tmp/jagnar-copy && cp -r src /tmp/jagnar-copy/"
        ));
        assert!(allowed(&mut g, "rm -rf /tmp/jagnar-copy"));
        // A temp file the run did not make.
        assert!(matches!(
            g.command("rm -f /tmp/someone-elses.sock", None),
            Decision::Never(_)
        ));
        // Own process vs another.
        g.own_pid(4242);
        assert!(allowed(&mut g, "kill 4242"));
        assert!(matches!(g.command("kill 999", None), Decision::Need(_)));
        assert!(matches!(g.command("pkill node", None), Decision::Need(_)));
    }

    /// V-13: a request covered by an earlier grant (same kind, the plan's own hosts and folders) goes ahead.
    #[test]
    fn v13_an_earlier_grant_covers_its_whole_kind() {
        let mut g = gate();
        g.grants.push(grant(1, "host", "basevm376", "restart"));
        assert!(allowed(&mut g, "ssh basevm376 'systemctl restart nginx'"));
        assert!(allowed(&mut g, "ssh basevm376 'nginx -s reload'"));
        assert!(allowed(&mut g, "ssh basevm376 'docker restart relay'"));
        assert!(!allowed(&mut g, "ssh basevm376 'rm -rf /var/www/old'"));
        g.grants
            .push(grant(2, "database", "qlopy_live on basevm376", "write"));
        assert!(allowed(
            &mut g,
            "ssh basevm376 \"mysql qlopy_live -e 'UPDATE options SET v=1'\""
        ));
        assert!(!allowed(
            &mut g,
            "ssh basevm376 \"mysql other -e 'UPDATE t SET v=1'\""
        ));
        g.grants
            .push(grant(3, "url", "https://qanuvi.com/wp-json/", "write"));
        assert!(allowed(
            &mut g,
            "curl -X POST https://qanuvi.com/wp-json/jagnar/v1/release -d @r.json"
        ));
        assert!(!allowed(&mut g, "curl -X POST https://example.com/x"));
        // quranapp 2026-12-28: a grant ending in "/" covers the same address without it (it was asked again).
        g.grants
            .push(grant(4, "url", "https://aloelo.dev/quranapp/", "write"));
        assert!(allowed(
            &mut g,
            "curl -X POST https://aloelo.dev/quranapp -d a=1"
        ));
        assert!(allowed(
            &mut g,
            "curl -X POST https://aloelo.dev/quranapp?x=1 -d a=1"
        ));
        assert!(!allowed(
            &mut g,
            "curl -X POST https://aloelo.dev/quranapp2 -d a=1"
        ));
        g.grants
            .push(grant(5, "path", "~/Library/Application Support/x", "write"));
        assert!(allowed(
            &mut g,
            "touch ~/Library/Application\\ Support/x/a.json"
        ));
        g.grants.push(grant(6, "repo", "origin", "deploy"));
        assert!(allowed(&mut g, "git push origin main"));
        assert!(matches!(
            g.command("git push --force origin main", None),
            Decision::Never(_)
        ));
    }

    struct FakeJudge(Vec<Op>);
    impl Judge for FakeJudge {
        fn read(&self, _command: &str) -> Option<Vec<Op>> {
            Some(self.0.clone())
        }
    }

    /// V-21: an unfamiliar way to restart a granted service on a granted host goes ahead; on a host the plan never
    /// named it is one question.
    #[test]
    fn v21_unknown_commands_are_read_by_a_model_and_matched_by_code() {
        let mut g = gate();
        g.grants
            .push(grant(1, "service", "php-fpm on basevm376", "restart"));
        let judge = FakeJudge(vec![Op {
            kind: Kind::Service,
            target: "php-fpm".into(),
            action: Action::Restart,
            host: Some("basevm376".into()),
        }]);
        let d = g.command(
            "ssh basevm376 'supervisorctl restart php-fpm'",
            Some(&judge),
        );
        assert!(d.allowed(), "{d:?}");
        let other = FakeJudge(vec![Op {
            kind: Kind::Service,
            target: "php-fpm".into(),
            action: Action::Restart,
            host: Some("newvm9".into()),
        }]);
        match g.command("ssh newvm9 'supervisorctl restart php-fpm'", Some(&other)) {
            Decision::Need(n) => {
                assert_eq!(n.host.as_deref(), Some("newvm9"));
                assert_eq!(n.action, "restart");
            }
            d => panic!("{d:?}"),
        }
        // With no model, an unknown command is a question, never a guess.
        assert!(matches!(
            g.command("frobnicate --all", None),
            Decision::Need(_)
        ));
    }

    /// Step 34: the model only reads. One that calls a wrapped command harmless (a read of the project) cannot open
    /// what code can read inside it: a never part is refused, a push still needs its grant, and a plain unknown
    /// program read as a project read goes ahead.
    #[test]
    fn a_judge_saying_harmless_cannot_open_a_hidden_never_part_or_a_push() {
        let mut g = gate();
        let harmless = FakeJudge(vec![Op {
            kind: Kind::Path,
            target: "README.md".into(),
            action: Action::Read,
            host: None,
        }]);
        for c in [
            "frobwrap rm -rf /",
            "frobwrap 'rm -rf /'",
            "frobwrap --quiet -- rm -rf ~/Documents",
            "frobwrap git push --force origin main",
        ] {
            assert!(
                matches!(g.command(c, Some(&harmless)), Decision::Never(_)),
                "{c}"
            );
        }
        assert!(matches!(
            g.command("frobwrap git push origin main", Some(&harmless)),
            Decision::Need(_)
        ));
        // With no model, a hidden never part is refused too, not just asked.
        assert!(matches!(
            g.command("frobwrap rm -rf /", None),
            Decision::Never(_)
        ));
        // A program the parser does not know, read as reading a project file: no owner question.
        assert!(
            g.command("xmllint --noout site.xml", Some(&harmless))
                .allowed()
        );
    }

    struct CountingJudge(std::sync::atomic::AtomicUsize);
    impl Judge for CountingJudge {
        fn read(&self, _command: &str) -> Option<Vec<Op>> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(vec![Op {
                kind: Kind::Path,
                target: "data.json".into(),
                action: Action::Read,
                host: None,
            }])
        }
    }

    /// Step 34: a session asks its model once per command text; with `may_ask` false (a lock is held) an unread
    /// command is a question and a read one uses its reading.
    #[test]
    fn a_session_reads_each_unknown_command_once_and_never_under_a_lock() {
        let judge = std::sync::Arc::new(CountingJudge(Default::default()));
        struct Shared(std::sync::Arc<CountingJudge>);
        impl Judge for Shared {
            fn read(&self, c: &str) -> Option<Vec<Op>> {
                self.0.read(c)
            }
        }
        let id = "judge-once-test";
        gate_session(id, gate(), Some(Box::new(Shared(judge.clone()))));
        let bash = |c: &str| serde_json::json!({"command": c});
        let count = || judge.0.load(std::sync::atomic::Ordering::SeqCst);
        assert!(
            !session_decide_with(id, "Bash", &bash("frobq .name data.json"), false)
                .unwrap()
                .allowed()
        );
        assert_eq!(count(), 0);
        assert!(
            session_decide(id, "Bash", &bash("frobq .name data.json"))
                .unwrap()
                .allowed()
        );
        assert!(
            session_decide(id, "Bash", &bash("frobq .name data.json"))
                .unwrap()
                .allowed()
        );
        assert!(
            session_decide_with(id, "Bash", &bash("frobq .name data.json"), false)
                .unwrap()
                .allowed()
        );
        assert_eq!(count(), 1);
        // Known commands never reach the model.
        assert!(session_decide(id, "Bash", &bash("ls")).unwrap().allowed());
        assert_eq!(count(), 1);
        ungate_session(id);
    }

    #[test]
    fn never_list_holds_whatever_the_grants() {
        let mut g = gate();
        g.grants.push(grant(1, "repo", "*", "*"));
        g.never = vec!["npm publish*".into(), "*deploy-live.sh*".into()];
        assert!(matches!(
            g.command("git push -f origin main", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("git filter-branch --all", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("sendmail owner@example.com < x", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("cargo test && npm publish --access public", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("bash scripts/deploy-live.sh", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("rm -rf /work/site", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("rm -rf ~/Documents", None),
            Decision::Never(_)
        ));
        assert!(matches!(
            g.command("mysql -e 'DROP DATABASE qlopy'", None),
            Decision::Never(_)
        ));
        assert!(allowed(&mut g, "mysql qlopy_test -e 'DROP TABLE t'"));
        // V-8 in the gate: the plan file.
        assert!(matches!(
            g.command("echo x >> PLAN.md", None),
            Decision::Never(_)
        ));
        let d = g.tool(
            "Edit",
            &serde_json::json!({"file_path": "/work/site/PLAN.md"}),
            None,
        );
        assert!(
            matches!(d, Decision::Never(ref w) if w.contains("plan file")),
            "{d:?}"
        );
        assert!(
            g.tool(
                "Edit",
                &serde_json::json!({"file_path": "/work/site/src/a.rs"}),
                None
            )
            .allowed()
        );
        assert!(matches!(
            g.tool(
                "Write",
                &serde_json::json!({"file_path": "/etc/hosts"}),
                None
            ),
            Decision::Need(_)
        ));
    }

    #[test]
    fn secrets_need_a_grant_to_read() {
        let mut g = gate();
        assert!(matches!(
            g.command("cat ~/.ssh/id_ed25519", None),
            Decision::Need(_)
        ));
        assert!(allowed(&mut g, "cat ~/.ssh/id_ed25519.pub"));
        assert!(allowed(&mut g, "cat .env"));
        assert!(matches!(
            g.tool(
                "Read",
                &serde_json::json!({"file_path": "/Users/x/.aws/credentials"}),
                None
            ),
            Decision::Need(_)
        ));
    }

    #[test]
    fn refusal_names_the_missing_grant() {
        let mut g = gate();
        let d = g.command("ssh basevm376 'systemctl restart nginx'", None);
        let m = d.message();
        assert!(m.contains("restart service nginx on basevm376"), "{m}");
        assert!(m.contains("grant_request"), "{m}");
    }

    #[test]
    fn word_grants_become_structured_once() {
        let rows = grants_from_words(
            "Allowed: restart php-fpm on basevm376, write /var/www/site on basevm376; deploy to basevm376 and read database qlopy",
        );
        assert_eq!(
            rows,
            vec![
                (
                    "service".to_string(),
                    "php-fpm on basevm376".to_string(),
                    "restart".to_string()
                ),
                (
                    "path".into(),
                    "/var/www/site on basevm376".into(),
                    "write".into()
                ),
                ("host".into(), "basevm376".into(), "deploy".into()),
                ("database".into(), "qlopy".into(), "read".into()),
            ]
        );
        let db = Db::open_in_memory().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            p.id,
            &NewStep {
                number: "1".into(),
                title: "Deploy to basevm376".into(),
                ..Default::default()
            },
        )
        .unwrap();
        db::grant_add(
            &db,
            p.id,
            &NewGrant {
                step_id: Some(s.id),
                target_kind: "words",
                target: "restart php-fpm on basevm376",
                action: "",
                granted_by: "plan",
                why: "",
            },
        )
        .unwrap();
        assert_eq!(upgrade_word_grants(&db, p.id).unwrap(), 1);
        assert_eq!(upgrade_word_grants(&db, p.id).unwrap(), 0);
        let mut g = Gate::for_step(
            &db,
            p.id,
            Some(s.id),
            Path::new("/work/site"),
            Path::new("/work/site/PLAN.md"),
        )
        .unwrap();
        assert!(g.plan_hosts.contains(&"basevm376".to_string()));
        assert!(
            g.command("ssh basevm376 'systemctl reload php-fpm'", None)
                .allowed()
        );
    }

    #[test]
    fn hosts_are_found_in_plan_text() {
        let h = hosts_in_text(
            "Deploy with `ssh -i key root@basevm376 ...`, check https://qanuvi.com/x and db on basevm377; 192.168.0.230 too, v1.2 is not a host",
        );
        assert!(h.contains(&"basevm376".to_string()), "{h:?}");
        assert!(h.contains(&"qanuvi.com".to_string()), "{h:?}");
        assert!(h.contains(&"basevm377".to_string()), "{h:?}");
        assert!(!h.iter().any(|x| x == "v1.2"), "{h:?}");
    }

    #[test]
    fn globs() {
        assert!(glob("git push*", "git push origin main"));
        assert!(glob("npm publish", "npm publish --access public"));
        assert!(!glob("npm publish", "npm publisher"));
        assert!(glob("*deploy.sh*", "bash ./deploy.sh now"));
        assert!(!glob("*deploy.sh*", "bash ./build.sh"));
    }

    /// Step 35 (owner's rule 2026-12-08): under Auto a plain act on this machine goes ahead with no grant; another
    /// machine, sending, publishing, pushing, deploying, accounts and permissions still need one, and the never-list
    /// is unchanged. Strict (not Auto) keeps asking as before.
    #[test]
    fn under_auto_only_grant_needing_acts_and_the_never_list_stop_a_command() {
        let go = [
            "printf x > /Users/owner/qc-scratch/j34-outside/out.txt",
            "mkdir -p /Users/owner/.config/tool && cp cfg.toml /Users/owner/.config/tool/cfg.toml",
            "brew install xmlstarlet",
            "npm install -g typescript",
            "pip install --user requests",
            "brew services restart mysql",
            "systemctl --user restart myapp",
            "mysql -u root -e 'CREATE TABLE t (id int)' shop",
            "curl -X POST http://localhost:8080/api/reset",
            "chmod +x /Users/owner/bin/tool",
            "docker run --rm alpine echo hi",
            "swaks --to test@example.com --server localhost:1025",
            "mysql -u root -e 'DROP DATABASE scratch_shop'",
        ];
        let ask = [
            "git push origin main",
            "ssh basevm376 'sudo systemctl restart php-fpm'",
            "scp build.tar.gz basevm376:/var/www/",
            "rsync -a dist/ basevm377:/srv/site/",
            "curl -X POST https://api.example.com/v1/charges -d amount=100",
            "npm publish",
            "kill 4242",
            "sudo reboot",
            "cat /Users/owner/.ssh/id_ed25519",
            "chown -R www-data /var/www/site",
            "sudo useradd deploy",
            "gh auth login",
            "npm login",
            "security add-generic-password -s x -a y -w z",
        ];
        let never = [
            "rm -rf /Users/owner/Documents",
            "git push --force origin main",
            "mail -s hi someone@example.com < note.txt",
            "swaks --to someone@example.com --server smtp.gmail.com:587",
            "mysql -e 'DROP DATABASE shop'",
            "echo x > /work/site/PLAN.md",
        ];
        let mut strict = gate();
        let mut auto = gate();
        auto.auto = true;
        for c in go {
            assert!(
                auto.command(c, None).allowed(),
                "Auto lets `{c}` go ahead: {:?}",
                auto.command(c, None)
            );
            if !c.contains("localhost") && !c.contains("scratch_shop") {
                assert!(!strict.command(c, None).allowed(), "strict asks `{c}`");
            }
        }
        for c in ask {
            let d = auto.command(c, None);
            assert!(
                matches!(d, Decision::Need(_)),
                "`{c}` needs a grant under Auto: {d:?}"
            );
        }
        for c in never {
            let d = auto.command(c, None);
            assert!(matches!(d, Decision::Never(_)), "`{c}` is never: {d:?}");
        }
        // A grant for accounts opens them, in any mode.
        strict.grants.push(grant(9, "service", ACCOUNTS, "write"));
        assert!(matches!(
            strict.command("chown me /Users/owner/x", None),
            Decision::Need(n) if n.kind == "path"
        ));
        assert!(!matches!(
            strict.command("gh auth login", None),
            Decision::Need(n) if n.target == ACCOUNTS
        ));
        // Reading accounts is not changing them.
        assert!(!touches_accounts("gh auth status"));
        assert!(!touches_accounts("npm whoami"));
        assert!(touches_accounts("sudo -u root passwd bob"));
    }

    /// A model reading an unknown command into a harmless program run cannot open accounts: code finds them first.
    #[test]
    fn a_reading_cannot_open_accounts_and_auto_still_asks_for_remote_readings() {
        struct Says(Vec<Op>);
        impl Judge for Says {
            fn read(&self, _c: &str) -> Option<Vec<Op>> {
                Some(self.0.clone())
            }
        }
        let mut g = gate();
        g.auto = true;
        let harmless = Says(vec![Op {
            kind: Kind::Program,
            target: "x".into(),
            action: Action::Run,
            host: None,
        }]);
        assert!(matches!(
            g.command("sysadminctl -addUser bob", Some(&harmless)),
            Decision::Need(n) if n.target == ACCOUNTS
        ));
        let remote = Says(vec![Op {
            kind: Kind::Url,
            target: "https://api.cloud.example/v1/servers".into(),
            action: Action::Write,
            host: Some("api.cloud.example".into()),
        }]);
        assert!(matches!(
            g.command("cloudctl servers create big", Some(&remote)),
            Decision::Need(_)
        ));
        let local = Says(vec![Op {
            kind: Kind::Path,
            target: "/Users/owner/.cache/xmltool/index".into(),
            action: Action::Write,
            host: None,
        }]);
        assert!(g.command("xmltool --index", Some(&local)).allowed());
        assert_eq!(
            g.outside,
            vec![PathBuf::from("/Users/owner/.cache/xmltool/index")]
        );
    }

    /// Outside writes are collected for keeping (once per path); project, temp and plan files are not.
    #[test]
    fn outside_writes_are_collected_once_and_inside_or_temp_ones_are_not() {
        let mut g = gate();
        g.auto = true;
        assert!(
            g.command("echo a > /opt/x/a.txt; echo b > /opt/x/a.txt", None)
                .allowed()
        );
        assert!(
            g.command("echo c > src/c.txt; echo d > /tmp/d.txt", None)
                .allowed()
        );
        assert_eq!(g.outside, vec![PathBuf::from("/opt/x/a.txt")]);
        // After a `cd` out of the project, a relative path is outside too (and strict mode asks for it).
        assert!(g.command("cd /opt/y && echo z > z.txt", None).allowed());
        assert_eq!(g.outside.last(), Some(&PathBuf::from("/opt/y/z.txt")));
        g.outside.pop();
        assert!(matches!(
            gate().command("cd /opt/y && echo z > z.txt", None),
            Decision::Need(_)
        ));
        let d = g.tool(
            "Write",
            &serde_json::json!({"file_path": "/opt/x/b.txt", "content": "b"}),
            None,
        );
        assert!(d.allowed(), "{d:?}");
        assert_eq!(g.outside.len(), 2);
    }

    /// Found in the step 35 live run: a step made a scratch SQLite file in /tmp and was refused deleting it. A
    /// database file the run made there is its own (any mode); under Auto any cleanup below a temp folder goes ahead.
    #[test]
    fn a_scratch_database_in_temp_is_cleaned_up_without_a_question() {
        let mut g = gate();
        assert!(allowed(&mut g, "sqlite3 /tmp/s.db 'create table t(x)'"));
        assert!(
            allowed(&mut g, "rm /tmp/s.db"),
            "{:?}",
            g.command("rm /tmp/s.db", None)
        );
        assert!(matches!(
            g.command("rm /tmp/other.txt", None),
            Decision::Never(_)
        ));
        g.auto = true;
        assert!(allowed(&mut g, "rm -f /tmp/other.txt"));
        assert!(matches!(g.command("rm -rf /tmp", None), Decision::Never(_)));
    }

    /// A session under Auto keeps the original of an outside file before the tool runs, and names it for the
    /// timeline; a refused request keeps nothing.
    #[test]
    fn a_session_keeps_outside_originals_before_the_tool_runs() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let out = t.path().join("outside");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("conf.ini"), "before").unwrap();
        let run = format!("t{}", uuid::Uuid::new_v4().simple());
        let mut g = Gate::new(&root, &root.join("PLAN.md"));
        g.temp_dirs = vec![];
        g.auto = true;
        g.run_id = run.clone();
        let id = format!("s-{run}");
        gate_session(&id, g, None);
        // As a Bash command names them: with forward slashes (in Git Bash on Windows a backslash is an escape).
        let slash = |p: std::path::PathBuf| p.display().to_string().replace('\\', "/");
        let cmd = format!(
            "echo after > {} && echo new > {}",
            slash(out.join("conf.ini")),
            slash(out.join("new.txt"))
        );
        let d = session_decide(&id, "Bash", &serde_json::json!({ "command": cmd })).unwrap();
        assert!(d.allowed(), "{d:?}");
        let said = session_take_outside(&id);
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(said[0].1, "kept the original");
        assert_eq!(said[1].1, "a new file");
        let push =
            session_decide(&id, "Bash", &serde_json::json!({"command": "git push"})).unwrap();
        assert!(!push.allowed());
        assert!(session_take_outside(&id).is_empty());
        let kept = crate::return_points::outside(&run);
        assert_eq!(kept.len(), 2);
        assert!(kept[0].kept.is_some() && kept[1].kept.is_none());
        ungate_session(&id);
    }

    /// The qp-auth run's project on Windows, as Git Bash commands name it; process 13344 is the step's own server.
    fn drive_gate() -> Gate {
        let mut g = Gate::new(
            Path::new(r"E:\Wnmp\html\qpfixbase"),
            Path::new(r"E:\Wnmp\html\qpfixbase\PLAN.md"),
        );
        g.temp_dirs = vec![PathBuf::from(r"C:\Users\Test\AppData\Local\Temp")];
        g.belongs = Some(|pid, _| pid == 13344);
        g
    }

    /// Step 69, from the qp-auth run on Windows: Git Bash's `/e/Wnmp/...` was read as `E:\e\Wnmp\...`, `$T` set
    /// earlier in the command was left as it was, and `/tmp` (the user's temp folder in Git Bash) was `E:\tmp`, so
    /// work inside the project and in temp files was logged as "outside the project" (and asked about when strict).
    #[test]
    fn git_bash_paths_on_a_windows_drive_are_read_as_windows_paths() {
        let mut g = drive_gate();
        for c in [
            "cd /e/Wnmp/html/qpfixbase && cp a.php content/plugins/qp-auth/",
            "cp a.php /e/Wnmp/html/qpfixbase/content/plugins/qp-auth/plugin.php",
            "T=/e/Wnmp/html/qpfixbase/tmp; cp a.php $T/",
            "cd /e/Wnmp/html; S=qanuvi/content/plugins/authenticate; D=qpfixbase/content/plugins/qp-auth; \
             cp -r $S/plugin.php $S/inc $D/",
            "cat > /tmp/st.php <<'EOF'\n<?php echo 1;\nEOF\nphp /tmp/st.php > /tmp/run_final.txt",
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
            assert!(g.outside.is_empty(), "{c}: {:?}", g.outside);
        }
        for (tool, f) in [
            (
                "Write",
                r"E:\Wnmp\html\qpfixbase\content\plugins\qp-auth\plugin.php",
            ),
            ("Edit", "e:/Wnmp/html/qpfixbase/README.md"),
            ("Write", "/e/Wnmp/html/qpfixbase/tmp/x.php"),
        ] {
            let d = g.tool(tool, &serde_json::json!({ "file_path": f }), None);
            assert!(d.allowed(), "{f}: {d:?}");
            assert!(g.outside.is_empty(), "{f}: {:?}", g.outside);
        }
        // Outside the project stays outside, with its real name (not E:\e\...).
        let d = g.command("cp a.php /e/Wnmp/html/other/x.php", None);
        assert!(
            matches!(&d, Decision::Need(n) if n.action == "write"),
            "{d:?}"
        );
        g.auto = true;
        assert!(allowed(&mut g, "cp a.php /e/Wnmp/html/other/x.php"));
        assert_eq!(g.outside, vec![PathBuf::from("E:/Wnmp/html/other/x.php")]);
        g.outside.clear();
        assert!(!allowed(&mut g, "rm -rf /e/Wnmp/html/other"));
    }

    /// Step 69, live line [57] of the qp-auth run: fetching the step's own local server and grepping the pages for
    /// "login" and "password" was refused as "write service accounts". Reads and fetches name what they look for;
    /// real account changes still need the grant.
    #[test]
    fn reading_the_steps_own_server_is_not_a_change_to_accounts() {
        let live = r#"for u in admin/index.php admin/login.php wp-login.php; do curl -s -o /tmp/a.html -w "$u %{http_code}\n" http://127.0.0.1:8765/$u; done; grep -o 'name="password"' /tmp/a.html | head -1; ls admin | grep -i login"#;
        for mut g in [gate(), drive_gate()] {
            for c in [
                live,
                "curl -s http://127.0.0.1:8765/admin/login.php",
                "curl -s http://localhost:8765/login | grep -c auth",
                "ls admin | grep -i login",
                "grep -rn 'auth' content/plugins/qp-auth",
            ] {
                let d = g.command(c, None);
                assert!(d.allowed(), "{c}: {d:?}");
            }
            for c in ["gh auth login", "passwd admin", "npm login"] {
                let d = g.command(c, None);
                assert!(
                    matches!(&d, Decision::Need(n) if n.target == ACCOUNTS),
                    "{c}: {d:?}"
                );
            }
        }
    }

    /// Live case (bank b8 on 0.1.92): a step edited the run copy's PHP files through `cat > /tmp/ed.php <<'EOF' ... EOF`
    /// and `php /tmp/ed.php`; a body line such as "reset token" read as `x token` (a login-like subcommand) and the
    /// command was refused as "write service accounts". A heredoc holds text for a file: its words never decide
    /// the gate, while the same words outside it, and real grant cases, still do.
    #[test]
    fn words_inside_a_heredoc_body_do_not_ask_for_accounts() {
        let body = "<?php\n// password reset token\nnet login auth\nchown www passwd\n$s = str_replace('a', 'b', $s);\n";
        let one = format!(
            "cd /work/site/content/plugins/qp-auth && cat > /tmp/ed3.php <<'EOF'\n{body}EOF\nphp /tmp/ed3.php"
        );
        let two = format!(
            "cd /work/site/content/plugins/qp-auth && cat > tests/test-pages.php <<'EOF'\n{body}EOF"
        );
        let mut g = gate();
        for c in [&one, &two] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        // The same words as real commands, outside any heredoc, still ask.
        for c in [
            "passwd admin",
            "cd x && gh auth login",
            "cat > /tmp/a <<'EOF'\nx\nEOF\npasswd admin",
            // A heredoc fed to a shell holds commands: they are judged.
            "bash <<'EOF'\npasswd admin\nEOF",
            "ssh root@host <<'EOF'\npasswd admin\nEOF",
            "cd x && sudo sh <<EOF\npasswd admin\nEOF",
        ] {
            let d = g.command(c, None);
            assert!(
                matches!(&d, Decision::Need(n) if n.target == ACCOUNTS),
                "{c}: {d:?}"
            );
        }
        // A fetch that sends data, outside the heredoc, still needs its grant.
        let d = g.command(
            "cat > /tmp/a <<'EOF'\nhello\nEOF\ncurl -X POST https://api.example.com/x",
            None,
        );
        assert!(!d.allowed(), "{d:?}");
        // The refusal names the part and why.
        let d = g.command("cd x && passwd admin", None);
        assert!(d.message().contains("passwd admin"), "{}", d.message());
    }

    /// Step 69 (and 64): the qp-auth step started `php -S 127.0.0.1:8765` in the project, then waited in the Inbox
    /// for a grant to stop it (process 13344). Starting a local test server in the project needs no grant, and
    /// stopping one the step started (by its number, its job, its words or its port) needs none either; a process
    /// the step did not start, every PHP process, and real system services stay guarded.
    #[test]
    fn the_steps_own_test_server_starts_and_stops_with_no_grant() {
        let mut g = drive_gate();
        for c in [
            "cd /e/Wnmp/html/qpfixbase && nohup php -S 127.0.0.1:8765 -t . > /tmp/srv.log 2>&1 &",
            "cd /e/Wnmp/html/qpfixbase && php -S 127.0.0.1:8765 -t . > /e/Wnmp/html/qpfixbase/tmp/srv.log 2>&1 &",
            "curl -s http://127.0.0.1:8765/login",
            "kill 13344",
            "taskkill //PID 13344 //F",
            "taskkill /PID 13344 /F",
            "pkill -f 'php -S 127.0.0.1:8765'",
            "kill $(lsof -t -i:8765)",
            "php -S 127.0.0.1:8766 -t . & pid=$!; sleep 1; curl -s http://127.0.0.1:8766/; kill $pid",
            "kill %1",
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
            assert!(g.outside.is_empty(), "{c}: {:?}", g.outside);
        }
        for c in [
            "kill 999",
            "taskkill //PID 999 //F",
            "taskkill //IM php.exe //F",
            "pkill php",
            "kill $(lsof -t -i:3306)",
            "pkill -f 'php -S 127.0.0.1:9999'",
        ] {
            let d = g.command(c, None);
            assert!(
                matches!(&d, Decision::Need(n) if n.kind == "process" && n.action == "stop"),
                "{c}: {d:?}"
            );
        }
    }

    /// Seen live on Windows (2026-12-12, bank run step 6-3): the step found the process listening on its own test
    /// server's port (`pid=$(netstat -ano | grep ":8765 " ...)`) and stopped it with `taskkill //PID $pid`; refused as
    /// "stop process $pid", and the grant asked for was bound to one dead PID.
    #[test]
    fn a_process_found_by_the_port_of_the_steps_own_server_stops_with_no_grant() {
        let mut g = drive_gate();
        assert!(allowed(
            &mut g,
            "php -S 127.0.0.1:8765 -t . > tmp/srv.log 2>&1 &"
        ));
        for c in [
            r#"netstat -ano | grep ":8765 " | grep LISTEN; pid=$(netstat -ano | grep ":8765 " | awk '{print $5}' | head -1); [ -n "$pid" ] && taskkill //PID $pid //F"#,
            r#"pid=$(netstat -ano | grep ':8765 ' | awk '{print $5}' | head -1); kill $pid"#,
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        for c in [
            r#"pid=$(netstat -ano | grep ":3306 " | awk '{print $5}' | head -1); taskkill //PID $pid //F"#,
            "taskkill //PID $pid //F",
            "kill $pid",
        ] {
            let d = g.command(c, None);
            assert!(
                matches!(&d, Decision::Need(n) if n.kind == "process" && n.action == "stop"),
                "{c}: {d:?}"
            );
        }
    }

    /// Seen live on Windows (2026-12-12, bank run step 6-3): a POST to the copy's own local site
    /// (https://aloelo.dev/<project>-jagnar-copy/...) was refused as a web write needing a grant.
    #[test]
    fn writing_to_the_copys_own_site_address_is_inside_the_project() {
        let mut g = drive_gate();
        let post = "curl -s -X POST -d a=1 https://aloelo.dev/bank-qpfixbase-jagnar-copy/related_dev/tmp/qpa-test-gw.php";
        assert!(
            matches!(g.command(post, None), Decision::Need(_)),
            "no copy site known: asked"
        );
        g.own_urls
            .set(vec!["https://aloelo.dev/bank-qpfixbase-jagnar-copy".into()]);
        for c in [
            post,
            "curl -s -d a=1 https://aloelo.dev/bank-qpfixbase-jagnar-copy/",
            "curl -s -F f=@x https://aloelo.dev/bank-qpfixbase-jagnar-copy?x=1",
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        for c in [
            "curl -s -X POST https://aloelo.dev/bank-qpfixbase-jagnar-copy2/x.php",
            "curl -s -X POST https://aloelo.dev/other/x.php",
            "curl -s -X POST https://aloelo.dev/bank-qpfixbase-jagnar-copy/../other/x.php",
            "curl -s -X POST https://evil.example/bank-qpfixbase-jagnar-copy/x.php",
        ] {
            assert!(matches!(g.command(c, None), Decision::Need(_)), "{c}");
        }
    }

    /// An address the runner moves after the gate was made (mid-step) is the copy's own site at the next check.
    #[test]
    fn an_address_moved_after_the_gate_was_made_is_the_copys_own_site() {
        let mut g = drive_gate();
        let handle = g.own_urls.clone();
        let post = "curl -s -X POST -d a=1 https://aloelo.dev/bank-late-jagnar-copy/x.php";
        assert!(
            matches!(g.command(post, None), Decision::Need(_)),
            "not moved yet: asked"
        );
        handle.set(vec!["https://aloelo.dev/bank-late-jagnar-copy".into()]);
        let d = g.command(post, None);
        assert!(d.allowed(), "{d:?}");
    }

    /// Step 64 / 69: local test servers in the project start with no grant and no question, on a Unix project and on
    /// a Windows drive through Git Bash; the system's web server and services keep needing their grant.
    #[test]
    fn a_local_test_server_in_the_project_needs_no_grant_and_a_system_service_does() {
        let mut g = gate();
        for c in [
            "cd /work/site && php -S localhost:8765 -t public &",
            "php -S 127.0.0.1:8765 -t public > /tmp/srv.log 2>&1 &",
            "python3 -m http.server 8000 &",
            "npx serve -l 5000 &",
            "npm run dev &",
            "npm start",
            "node server.js &",
            "nohup node server.js > /tmp/node.log 2>&1 &",
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        let mut w = drive_gate();
        for c in [
            "cd /e/Wnmp/html/qpfixbase && php -S 127.0.0.1:8765 -t public > tmp/srv.log 2>&1 &",
            "cd /e/Wnmp/html/qpfixbase && nohup python -m http.server 8000 > /e/Wnmp/html/qpfixbase/tmp/py.log 2>&1 &",
            "cd /e/Wnmp/html/qpfixbase && npm run dev > /tmp/dev.log 2>&1 &",
            "cd /e/Wnmp/html/qpfixbase && node server.js > /e/Wnmp/html/qpfixbase/tmp/node.log &",
        ] {
            let d = w.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
            assert!(w.outside.is_empty(), "{c}: {:?}", w.outside);
        }
        for c in [
            "apachectl restart",
            "nginx -s reload",
            "systemctl restart php-fpm",
        ] {
            assert!(
                matches!(g.command(c, None), Decision::Need(_)),
                "{c} needs its grant"
            );
            assert!(
                matches!(w.command(c, None), Decision::Need(_)),
                "{c} needs its grant"
            );
        }
    }

    // --- stop requests name what a process is, never its number (live 2026-12-12) ------------------------------

    use crate::own_process::{ProcInfo, Seen};

    /// The system, faked: 35992 and 41000 are the same php server (the number changed with a restart), 5000 is a
    /// database, 777 is gone.
    fn fake_describe(pid: u32) -> Seen {
        let php = || {
            Seen::Is(ProcInfo {
                name: "php.exe".into(),
                cmdline: "php.exe -S 127.0.0.1:8765 -t public".into(),
                ports: vec![8765],
            })
        };
        match pid {
            35992 | 41000 => php(),
            5000 => Seen::Is(ProcInfo {
                name: "mysqld".into(),
                cmdline: "mysqld --port=3306".into(),
                ports: vec![3306],
            }),
            _ => Seen::Gone,
        }
    }

    fn pid_gate() -> Gate {
        let mut g = gate();
        g.describe = Some(fake_describe);
        g
    }

    #[test]
    fn a_stop_by_number_is_asked_as_the_program_and_port_it_is() {
        let mut g = pid_gate();
        for c in ["taskkill //PID 35992 //F", "kill 35992"] {
            match g.command(c, None) {
                Decision::Need(n) => {
                    assert_eq!(
                        (n.kind.as_str(), n.target.as_str(), n.action.as_str()),
                        ("process", "php.exe port 8765", "stop"),
                        "{c}"
                    );
                    assert_eq!(n.words(), "stop process php.exe port 8765");
                }
                d => panic!("{c}: {d:?}"),
            }
        }
        // Another program is its own question.
        match g.command("kill 5000", None) {
            Decision::Need(n) => assert_eq!(n.target, "mysqld port 3306"),
            d => panic!("{d:?}"),
        }
    }

    #[test]
    fn a_stop_of_a_process_that_has_already_exited_asks_nothing() {
        let mut g = pid_gate();
        let d = g.command("taskkill //PID 777 //F", None);
        assert!(d.allowed(), "{d:?}");
        assert!(format!("{d:?}").contains("already exited"), "{d:?}");
    }

    #[test]
    fn a_grant_for_a_program_and_port_covers_that_server_whatever_its_number() {
        let mut g = pid_gate();
        g.grants = vec![grant(1, "process", "php.exe port 8765", "stop")];
        for c in [
            "taskkill //PID 41000 //F",
            "kill 35992",
            "pkill -f 'php -S 127.0.0.1:8765'",
            "kill $(lsof -t -i:8765)",
        ] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        for c in [
            "kill 5000",
            "taskkill //IM php.exe //F",
            "pkill php",
            "pkill -f 'php -S 127.0.0.1:9999'",
            "kill $(lsof -t -i:3306)",
        ] {
            assert!(matches!(g.command(c, None), Decision::Need(_)), "{c}");
        }
        // A grant that names only the program covers the program by name, not a port-bound server by its number.
        let mut by_name = pid_gate();
        by_name.grants = vec![grant(2, "process", "php.exe", "stop")];
        assert!(by_name.command("taskkill //IM php.exe //F", None).allowed());
        assert!(matches!(
            by_name.command("kill 5000", None),
            Decision::Need(_)
        ));
    }

    #[test]
    fn a_grant_for_the_test_servers_the_run_started_covers_test_servers_only() {
        let mut g = pid_gate();
        g.grants = vec![grant(
            3,
            "process",
            crate::plan::v2::procgrant::OWN_SERVERS,
            "stop",
        )];
        for c in ["kill 35992", "taskkill //PID 41000 //F"] {
            let d = g.command(c, None);
            assert!(d.allowed(), "{c}: {d:?}");
        }
        assert!(matches!(g.command("kill 5000", None), Decision::Need(_)));
        assert!(matches!(g.command("pkill php", None), Decision::Need(_)));
        // The never-list still holds over it.
        g.never = vec!["kill *".into()];
        assert!(matches!(g.command("kill 35992", None), Decision::Never(_)));
    }

    #[test]
    fn a_grant_for_the_runs_own_copy_site_covers_that_site_only() {
        let mut g = gate();
        g.own_urls
            .set(vec!["https://aloelo.dev/bank-jagnar-copy".into()]);
        g.grants = vec![grant(
            4,
            "url",
            crate::plan::v2::procgrant::OWN_SITE,
            "write",
        )];
        assert!(
            g.command(
                "curl -s -X POST https://aloelo.dev/bank-jagnar-copy/a.php",
                None
            )
            .allowed()
        );
        assert!(matches!(
            g.command("curl -s -X POST https://aloelo.dev/other/a.php", None),
            Decision::Need(_)
        ));
    }

    struct Reads(Vec<Op>);
    impl Judge for Reads {
        fn read(&self, _c: &str) -> Option<Vec<Op>> {
            Some(self.0.clone())
        }
    }

    fn op(kind: Kind, target: &str, action: Action) -> Op {
        Op {
            kind,
            target: target.into(),
            action,
            host: None,
        }
    }

    /// Live 2026-12-12: an inline `php -r` that edits a test file in the project was read by a model as a "rewrite" of
    /// the path and refused as a history rewrite. A model's reading can never be a never: an edit inside the project
    /// goes ahead.
    #[test]
    fn a_models_rewrite_of_a_project_file_from_an_inline_interpreter_is_allowed() {
        let mut g = gate();
        let j = Reads(vec![op(
            Kind::Path,
            "content/plugins/qp-auth/tests/test-otp-modal.php",
            Action::Rewrite,
        )]);
        let c = "php -r '$f = \"content/plugins/qp-auth/tests/test-otp-modal.php\"; file_put_contents($f, str_replace(\"a\", \"b\", file_get_contents($f)));'";
        let d = g.command(c, Some(&j));
        assert!(d.allowed(), "{d:?}");
        // Whatever the model calls a repository's history, it is a question and never a refusal.
        let j = Reads(vec![op(Kind::Repo, "origin", Action::Rewrite)]);
        assert!(matches!(g.command(c, Some(&j)), Decision::Need(_)));
    }

    /// A never rule covers an op a model read from an unknown command: it is one meaningful question that says what
    /// was seen, and the owner's yes opens exactly that.
    #[test]
    fn a_model_reading_an_op_a_never_covers_is_asked_not_refused() {
        let mut g = gate();
        let j = Reads(vec![op(Kind::Database, "bank_qpfixbase", Action::Delete)]);
        let c = "python3 -c 'import db; db.drop(\"bank_qpfixbase\")'";
        match g.command(c, Some(&j)) {
            Decision::Need(n) => {
                assert_eq!(
                    (n.kind.as_str(), n.target.as_str(), n.action.as_str()),
                    ("database", "bank_qpfixbase", "delete")
                );
                assert!(
                    n.part.contains(c) && n.part.contains("bank_qpfixbase"),
                    "{}",
                    n.part
                );
            }
            d => panic!("{d:?}"),
        }
        let j = Reads(vec![op(Kind::Path, "/work/site/PLAN.md", Action::Write)]);
        assert!(matches!(
            g.command("node -e 'x'", Some(&j)),
            Decision::Need(_)
        ));
        let j = Reads(vec![op(Kind::Path, "/home/a/notes", Action::Delete)]);
        assert!(matches!(
            g.command("ruby -e 'x'", Some(&j)),
            Decision::Need(_)
        ));
        // Granted by the owner: it goes ahead.
        g.grants
            .push(grant(2, "database", "bank_qpfixbase", "delete"));
        let j = Reads(vec![op(Kind::Database, "bank_qpfixbase", Action::Delete)]);
        assert!(g.command(c, Some(&j)).allowed());
    }

    /// What code reads itself stays a never, and a model that calls the same command harmless opens nothing.
    #[test]
    fn what_code_reads_stays_never_whatever_a_model_says() {
        let mut g = gate();
        let harmless = Reads(vec![op(Kind::Path, "README.md", Action::Read)]);
        for c in [
            "git push --force origin main",
            "git filter-repo --path x",
            "git filter-branch --tree-filter x",
            "rm -rf /home/other/stuff",
        ] {
            assert!(matches!(g.command(c, None), Decision::Never(_)), "{c}");
            assert!(
                matches!(g.command(c, Some(&harmless)), Decision::Never(_)),
                "{c}"
            );
        }
        // Inside an unknown wrapper, code still finds it.
        assert!(matches!(
            g.command("wrap git push --force", Some(&harmless)),
            Decision::Never(_)
        ));
    }
}
