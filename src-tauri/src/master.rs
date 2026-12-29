//! Jagnar without a window (Milestone 16): a master on a Linux server or VPS that the desktop app controls over SSH.
//!
//! `jagnar-master serve` runs in the background and keeps the work going (agent sessions continue when the desktop
//! disconnects; their output is stored). It listens only on 127.0.0.1, behind a token kept in a file only its user can
//! read. `jagnar-master --stdio` is what the desktop app starts through SSH: it starts the service when needed and
//! passes messages between SSH and the service. So there is no open port, and SSH's own sign-in protects the way in.
//!
//! Messages are JSON, one per line. The desktop sends `{"id": 1, "cmd": "git_status", "args": {"projectId": …}}` with
//! the same command names and arguments as the window's own calls; the master answers `{"id": 1, "ok": …}` or
//! `{"id": 1, "err": "…"}`, and sends `{"stream": "s1", "event": …}` for a running terminal or agent session.

use crate::agent::{self, Agents};
use crate::sink::Sink;
use crate::store::Db;
use crate::terminal::Terminals;
use crate::{checks, files, git, index, paths, projects, runs, terminal};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "master_agent_job.rs"]
mod agent_job;
#[path = "master_cli.rs"]
mod cli;
#[path = "master_cli_inbox.rs"]
mod cli_inbox;
#[path = "master_cli_on.rs"]
mod cli_on;
#[path = "master_cli_plan.rs"]
mod cli_plan;
#[path = "master_cli_skills.rs"]
mod cli_skills;
#[path = "master_cli_status.rs"]
mod cli_status;
#[path = "master_cli_tasks.rs"]
mod cli_tasks;
#[path = "master_inbox.rs"]
mod inbox_cmds;
#[path = "master_quit.rs"]
mod quit_question;
pub use quit_question::QUESTION_FLAG;
#[path = "master_runs.rs"]
mod plan_runs;
#[path = "master_servers.rs"]
mod server_cmds;
#[path = "master_service.rs"]
pub mod service;
#[path = "master_skills.rs"]
mod skill_cmds;
#[path = "master_tasks.rs"]
mod task_cmds;
#[path = "master_v2_answer.rs"]
mod v2_answer;
#[path = "master_voice_self.rs"]
mod voice_self_cmds;
#[path = "master_watch.rs"]
pub mod watch;
#[path = "master_window_state.rs"]
mod window_state_cmds;
pub use cli::{call as service_call, guard_cli, pair_cli, servers_cli};
pub use cli_inbox::inbox_cli;
pub use cli_on::{PHONES_CANNOT, on_cli, reach as machine_reach, run_on as machine_run_on};
pub use cli_plan::plan_cli;
pub use cli_skills::skills_cli;
pub use cli_status::{projects_cli, see_cli, status_cli, update_cli, update_notice};
pub use cli_tasks::{
    list_lines as task_list_lines, new_task as task_from_flags, tasks_cli,
    when_text as task_when_text,
};
pub use watch::Watch;

/// What a running master shares with its connections.
pub struct Master {
    /// Its data folder (the one it was opened on; paths keeps the first one a process sets).
    dir: PathBuf,
    /// Its lasting id (kept in its data folder), answered in hello so a window knows the same machine again.
    machine_id: String,
    /// Opened on the desktop app's own data folder (remote access, Milestone 20): it is This PC, so it keeps This
    /// PC's key names and leaves the start-up list, watches, syncs and backups to the desktop core (24z3 D6).
    app_data: bool,
    db: Db,
    terminals: Terminals,
    /// Program pipes and port links lent to viewers (migration M1); each ends with its connection.
    pipes: crate::pipes::Pipes,
    agents: Agents,
    indexes: index::Indexes,
    /// Start-up commands this master started (24z3 D4: its own list, from its own settings).
    startup: crate::startup::Startup,
    /// Plan runs on this master, and the connections that follow them.
    runs: Arc<crate::plan::live::Runs>,
    watchers: Arc<plan_runs::Watchers>,
    /// The connections that follow this master's Inbox (24z R2d part 3).
    inbox_watchers: Arc<inbox_cmds::InboxWatchers>,
    /// Tasks running now (T1: each in its own slot, never twice at once), and the connections that follow the list.
    task_slots: Mutex<HashSet<String>>,
    /// Running tasks the owner asked to stop (T4): their current job ends and the rest do not run.
    task_stops: Mutex<HashSet<String>>,
    /// Agent jobs to carry on with the owner's Inbox answer, by task: taken by the task's next run.
    agent_resumes: Mutex<std::collections::HashMap<String, agent_job::Resume>>,
    task_watchers: inbox_cmds::InboxWatchers,
    /// The connections that follow what plans keep between runs (migration M5a: every window of This PC sees a
    /// change made in another, or by a run).
    plan_data_watchers: Arc<inbox_cmds::InboxWatchers>,
    /// The windows that follow this master's settings (F56): each save reaches them.
    settings_watchers: Arc<inbox_cmds::InboxWatchers>,
    /// Its Jagnar account (migration M2), kept in its own store.
    accounts: crate::account::Accounts,
    /// The servers this master connects to itself (migration M3b), the followers of their comings and goings, and
    /// why each away one is away.
    remotes: crate::remote::Remotes,
    remote_watchers: inbox_cmds::InboxWatchers,
    /// Windows following this master's project list: told when a project is added, removed or changed by anyone
    /// (its own terminal, another window), so an open window's list follows.
    projects_watchers: inbox_cmds::InboxWatchers,
    /// s3: the project folders windows follow for changes made outside Jagnar.
    file_watches: crate::file_watch::FileWatches,
    /// The desktop app's links to This PC's master (migration M4c): the tray's Open and Quit reach the app on them.
    app_links: inbox_cmds::InboxWatchers,
    /// Step 78: the windows that answer for their own state as text, and the questions waiting.
    window_asks: window_state_cmds::WindowAsks,
    /// Windows connected right now (their hello says "from": "window"): the chat tidy-up's vacuum waits for none.
    windows: std::sync::atomic::AtomicUsize,
    /// The tray's Quit question while it is up (t1): asked in Jagnar's own dialog, answered on `app_quit_answer`.
    quit_question: quit_question::QuitQuestion,
    remote_errors: Mutex<std::collections::HashMap<String, String>>,
    /// PLAN-ACCOUNT-DEVICES 5: the account's devices that are yours (account_list.rs), as the last trust check saw them.
    account_list: Mutex<crate::account_list::Kept>,
    /// PLAN-ACCOUNT-DEVICES 9: held while pairings with your devices move over (one look at a time does it).
    moving: Mutex<()>,
    /// PLAN-ACCOUNT-DEVICES 13: when the account's list was last looked at (asked of the site), so a device's link is
    /// let in only after a look at most ACCOUNT_LINK_CHECK_EVERY old.
    account_looked: Mutex<Option<Instant>>,
    /// Servers disconnected on purpose (finding z2): not connected again every minute until a connect asks for them
    /// (their "connect by itself" setting stays as it is; the next start of the master tries them again).
    held_off: Mutex<std::collections::HashSet<String>>,
    /// Servers whose connection ended by itself and are being tried again quickly (nb3), one series each.
    retrying: Mutex<std::collections::HashSet<String>>,
    /// PLAN-ACCOUNT-DEVICES 17: asks the account's devices for the authenticator code (off by default).
    pub guard: crate::guard::Guard,
    /// Remote access through a relay (Milestone 20).
    pub relay: Arc<crate::relay_client::RelayMaster>,
    /// This master itself, for the relay link (set once it is shared).
    me: std::sync::OnceLock<std::sync::Weak<Master>>,
    /// M5b: the plan runs the last master left going (their projects), and why it ended; resumed on their own
    /// after a computer restart when Jagnar starts with Windows.
    cut_off: Mutex<(String, Vec<String>)>,
    /// M8a: what its own look on the update channel found.
    updates: Arc<crate::master_update::Updates>,
    /// LM1: the Preview's live pictures of agents' test browsers being watched.
    lives: Arc<crate::live::Lives>,
    /// O1 (f): whether this machine was signed in when last looked at, and when (the credential store is read again
    /// after a few seconds, and at once after a sign-in or sign-out here).
    signed: Mutex<Option<(Instant, bool)>>,
    /// O4: This PC's voice (the jagnar-voice helper and the windows that follow it). Never on a server.
    voice: Arc<crate::voice::Voice>,
    /// PLAN-SEARCH 6: the researches under way, and the last ended ones.
    research: crate::web_research::Jobs,
    /// Step 56 on Linux: the chat's speaker through the system's speech.
    reader: crate::read_aloud::Reader,
}

type Out = Arc<Mutex<Box<dyn Write + Send>>>;

fn send_line(out: &Out, v: &Value) -> bool {
    // sl1: the line is made first and written once. Written straight into the connection, JSON goes out piece by
    // piece (each escaped newline or quote its own write): a 4,000-line file took ~190 ms on every road.
    let mut line = v.to_string();
    line.push('\n');
    let mut w = out.lock().unwrap_or_else(|e| e.into_inner());
    w.write_all(line.as_bytes()).and_then(|_| w.flush()).is_ok()
}

fn s(args: &Value, k: &str) -> String {
    args[k].as_str().unwrap_or("").to_string()
}

fn config_home() -> Result<PathBuf, String> {
    crate::agent_config::home_dir()
        .ok_or_else(|| "This machine's home folder could not be found.".to_string())
}

fn opt(args: &Value, k: &str) -> Option<String> {
    args[k].as_str().map(String::from)
}

fn list(args: &Value, k: &str) -> Vec<String> {
    args[k]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn b(args: &Value, k: &str) -> bool {
    args[k].as_bool().unwrap_or(false)
}

fn n(args: &Value, k: &str) -> u64 {
    args[k].as_u64().unwrap_or(0)
}

/// A model provider from the window's `endpoint` argument (its key is added here, never sent).
fn endpoint_arg(args: &Value) -> Result<crate::llm::Endpoint, String> {
    let mut ep: crate::llm::Endpoint =
        serde_json::from_value(args["endpoint"].clone()).map_err(|e| e.to_string())?;
    ep.key = None;
    Ok(ep)
}

fn to<T: serde::Serialize>(r: Result<T, String>) -> Result<Value, String> {
    r.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
}

/// A line for master.log, with the time (UTC) in front.
fn log(text: &str) {
    eprintln!("{}Z {text}", crate::backups::stamp(crate::backups::now()));
}

/// Makes the sink for a stream name (terminal output, agent events).
type Streams<'a> = &'a dyn Fn(&str) -> Sink<Value>;

impl Master {
    pub fn open(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        paths::set_data_dir(dir.to_path_buf());
        let app_data = on_app_data(dir);
        if !app_data {
            crate::model_keys::use_master_names();
        }
        // A restore booked in Settings, Backups (24z3 D3): applied now, before the database opens. On the app's own
        // data the app applies it at its own start (M4: the app stops this master before it restarts for it).
        if !app_data
            && let Some(note) =
                crate::backups::apply_pending(dir, dir, None, Some(&backups_default()))
        {
            eprintln!("{note}");
        }
        let db = Db::open(&dir.join("jagnar.db")).map_err(|e| e.to_string())?;
        let machine_id = crate::machine::lasting_id(dir);
        // Sessions and plan runs left running by a master that ended (M5a: This PC's too, they are all here now). The
        // runs say why when the last master said (an update, Quit, a restart).
        agent::mark_interrupted(&db);
        let _ = crate::plan::v2::db::close_cut_off(&db);
        let why = std::fs::read_to_string(stop_note_file(dir)).ok();
        let _ = std::fs::remove_file(stop_note_file(dir));
        // M5b: a master that left no note ended by a shutdown (the computer started again after its last state
        // note) or some other way; one that ended cleanly removed its state note.
        let state_at = std::fs::read_to_string(watch::state_file(dir))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["at"].as_u64());
        let _ = std::fs::remove_file(watch::state_file(dir));
        let why = why
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .or_else(|| watch::unclean_why(state_at, watch::boot_time()).map(String::from));
        // Runs that only waited for the owner when an update went in: they wait on, and go on once answered.
        if let Some(waiting) = std::fs::read_to_string(waiting_runs_file(dir))
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        {
            runs::mark_waiting_for_answers(&db, &waiting);
        }
        let _ = std::fs::remove_file(waiting_runs_file(dir));
        let cut_off = runs::mark_interrupted_because(&db, why.as_deref());
        // The watcher's crash report goes into the Inbox (the window shows it, and tells it).
        if let Ok(t) = std::fs::read_to_string(watch::report_file(dir)) {
            let _ = std::fs::remove_file(watch::report_file(dir));
            if let Ok(r) = serde_json::from_str::<Value>(&t) {
                let _ = crate::inbox::add(
                    &db,
                    &crate::inbox::NewItem {
                        kind_of: "problem".into(),
                        kind: "master-crash".into(),
                        title: r["title"]
                            .as_str()
                            .unwrap_or("Jagnar's background part crashed")
                            .into(),
                        text: r["text"]
                            .as_str()
                            .unwrap_or("")
                            .chars()
                            .take(6000)
                            .collect(),
                        key: None,
                        open: None,
                        form: None,
                        source: None,
                    },
                );
            }
        }
        let accounts = accounts_for(dir, &machine_id, app_data);
        let remotes = crate::remote::Remotes::default();
        remotes.set_me(&machine_id);
        // Step 59: the master runs each chat's handover: it looks at the chat when a turn ends, and one a restart cut
        // short goes on from its stage.
        let agents = Agents::default();
        {
            let (hub, hdb) = (agents.clone(), db.clone());
            agents.on_turn_end(move |id, line| match line {
                None => {
                    crate::project_index::turn_ended(&hdb, id);
                    crate::chat_limit_wait::turn_ended(&hub, &hdb, id, crate::store::now() * 1000);
                    crate::chat_handover::turn_ended(&hub, &hdb, id)
                }
                Some(l) => crate::chat_handover::grew(&hub, &hdb, id, l),
            });
            let (hub, hdb) = (agents.clone(), db.clone());
            crate::chat_limit_wait::start(&hub, &hdb);
            std::thread::spawn(move || crate::chat_handover::resume_all(&hub, &hdb));
        }
        // Every settings save on this master's database reaches the windows that follow the settings: `settings_set`
        // and the master's own code (notify, memory, set-up copy) alike.
        let settings_watchers: Arc<inbox_cmds::InboxWatchers> = Arc::default();
        {
            let w = settings_watchers.clone();
            crate::settings::on_change(&db, move |values| w.send(&json!({"values": values})));
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            guard: crate::guard::Guard::new(dir),
            accounts,
            machine_id,
            app_data,
            db,
            terminals: Terminals::default(),
            pipes: crate::pipes::Pipes::default(),
            agents,
            indexes: index::Indexes::default(),
            startup: crate::startup::Startup::default(),
            runs: Arc::default(),
            watchers: Arc::default(),
            inbox_watchers: Arc::default(),
            task_slots: Mutex::default(),
            task_stops: Mutex::default(),
            agent_resumes: Mutex::default(),
            task_watchers: inbox_cmds::InboxWatchers::default(),
            plan_data_watchers: Arc::default(),
            settings_watchers,
            remotes,
            remote_watchers: inbox_cmds::InboxWatchers::default(),
            projects_watchers: inbox_cmds::InboxWatchers::default(),
            file_watches: crate::file_watch::FileWatches::default(),
            app_links: inbox_cmds::InboxWatchers::default(),
            window_asks: Default::default(),
            windows: Default::default(),
            quit_question: Default::default(),
            remote_errors: Mutex::default(),
            account_list: Mutex::default(),
            moving: Mutex::default(),
            account_looked: Mutex::default(),
            held_off: Mutex::default(),
            retrying: Mutex::default(),
            relay: {
                // 24rl R3: what is learned about each relay's own port is kept with this master's data.
                crate::relay_client::keep_roads_in(dir);
                crate::relay_client::RelayMaster::open(dir)
            },
            me: std::sync::OnceLock::new(),
            cut_off: Mutex::new((why.unwrap_or_default(), cut_off)),
            updates: Arc::default(),
            lives: Arc::default(),
            signed: Mutex::default(),
            voice: Arc::default(),
            research: Default::default(),
            reader: Default::default(),
        })
    }

    /// Shares the master and starts its relay link (when remote access is on).
    pub fn shared(self) -> Arc<Self> {
        let me = Arc::new(self);
        let _ = me.me.set(Arc::downgrade(&me));
        // PLAN-SELF 1: chats started here get the live "About this Jagnar" text from this master.
        let weak = Arc::downgrade(&me);
        crate::self_brief::set_live(move || weak.upgrade().map(|m| m.self_brief()));
        me.relay.start(me.clone());
        me
    }

    /// PLAN-MULTI-RELAY 3: the relays this machine may use (Jagnar's own first, then the kept knowledge's list).
    pub fn relay_list(&self) -> Vec<crate::relay_list::RelayEntry> {
        crate::relay_list::relays(&self.db)
    }

    /// O1 (f): this machine has a kept sign-in to its Jagnar account (the site is not asked: a site that cannot be
    /// reached never locks anyone out; a sign-out the site tells is forgotten here, and that ends it).
    pub fn signed_in(&self) -> bool {
        let mut seen = self.signed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, yes)) = *seen
            && at.elapsed() < Duration::from_secs(10)
        {
            return yes;
        }
        let yes = !self.accounts.kept_via(&crate::account::home().0).is_empty();
        *seen = Some((Instant::now(), yes));
        yes
    }

    fn signed_changed(&self) {
        *self.signed.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// O1 (f): a call from the window or the command line, refused when it goes beyond the editor and this machine is
    /// not signed in.
    pub fn gate(&self, cmd: &str, args: &Value) -> Result<(), String> {
        match crate::gate::feature_of(cmd, args) {
            Some(f) if !self.signed_in() => Err(crate::gate::refusal(f)),
            _ => Ok(()),
        }
    }

    /// The project of an agent session (PLAN-ACCOUNT-DEVICES 10: a limited pairing reaches its projects' only).
    fn session_project(&self, session: &str) -> Option<String> {
        self.db
            .conn()
            .query_row(
                "SELECT project_id FROM sessions WHERE id = ?1",
                [session],
                |r| r.get(0),
            )
            .ok()
    }

    fn root(&self, args: &Value) -> Result<PathBuf, String> {
        Ok(PathBuf::from(
            projects::get(&self.db, &s(args, "projectId"))?.path,
        ))
    }

    /// The project a call names, when it names one (agent config files of a project or of the home folder only).
    fn optional_root(&self, args: &Value) -> Result<Option<PathBuf>, String> {
        if s(args, "projectId").is_empty() {
            Ok(None)
        } else {
            self.root(args).map(Some)
        }
    }

    /// Runs one command. `stream` makes a sink for commands that stream events (terminals, agent sessions);
    /// `opened_terminals` collects the terminals and pipes this connection opened, to close them when it ends.
    pub fn dispatch(
        &self,
        cmd: &str,
        args: &Value,
        stream: Streams,
        opened_terminals: &Mutex<HashSet<String>>,
    ) -> Result<Value, String> {
        let db = &self.db;
        match cmd {
            "hello" => Ok(json!({
                "name": "Jagnar master",
                "version": env!("CARGO_PKG_VERSION"),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "host": hostname(),
                "dataDir": paths::data_dir().to_string_lossy(),
                "machineId": self.machine_id,
                // It passes calls on along a path to its own servers (migration M3c).
                "forwards": true,
            })),
            // Migration M4c: the desktop app follows This PC's master, so the tray's Open and Quit reach its windows.
            "app_follow" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.app_links.add(stream(&name));
                }
                Ok(json!({"tray": self.app_data}))
            }
            // t1: the tray's Quit question, read by the app's question window and answered by the app's dialog.
            "app_quit_question" => Ok(self.quit_question_now()),
            // PLAN-ACCOUNT-DEVICES 17: this machine's own guard (its window, its command line, SSH): no code needed.
            "guard_status" => Ok(self.guard.setting().to_json()),
            "guard_set" => self.guard.with_site(
                || self.guard_site(),
                |s| self.guard.set(crate::guard::Who::Here, args, s),
            ),
            "guard_code" => Ok(json!({"open": true})),
            "app_quit_answer" => Ok(self.quit_question_answer(args)),
            // "Start Jagnar when Windows starts" (M4c, renamed in M5b): only This PC's master starts at sign-in.
            "sign_in_start" => to(if self.app_data {
                crate::sign_in_start::is_on()
            } else {
                Ok(false)
            }),
            "sign_in_start_set" => {
                if !self.app_data {
                    return Err("Only This PC's Jagnar starts when you sign in.".into());
                }
                to(crate::sign_in_start::set(b(args, "on")))
            }
            // Remote access through a relay (Milestone 20), managed from this computer's own window.
            "relay_status" => to(Ok(self.relay.status())),
            "relay_activity" => to(Ok(self.relay.activity())),
            // 24rl F1/F2: the free relay list (signed, from the update channel), each one tested from this machine.
            "free_relays" => to(Ok(crate::free_relays::list_tested(&paths::data_dir()))),
            "relay_configure" => {
                let me = self
                    .me
                    .get()
                    .and_then(|w| w.upgrade())
                    .ok_or("The master is not ready.")?;
                to(self.relay.configure(
                    &s(args, "relay"),
                    &s(args, "name"),
                    b(args, "enabled"),
                    me,
                ))
            }
            "relay_pair_start" => to(self.relay.pair_start()),
            "relay_device_remove" => {
                self.relay.remove_device(&s(args, "pairing"));
                Ok(Value::Null)
            }
            // PLAN-ACCOUNT-DEVICES 10: a paired computer (someone else's) limited to chosen projects, or to all again.
            "relay_device_limit" => self
                .relay
                .limit_device(
                    &s(args, "pairing"),
                    crate::pair_limits::read_limit(&args["projects"])?,
                )
                .map(|_| Value::Null),
            "relay_device_rename" => self
                .relay
                .rename_device(&s(args, "pairing"), &s(args, "name"))
                .map(|_| Value::Null),
            "relay_stop" => {
                self.relay.stop_sessions();
                Ok(Value::Null)
            }
            // Projects (folders on this master).
            "projects_list" => to(projects::list(db)),
            // The list, and a note on the stream whenever it changes (a project added from this master's terminal
            // reaches an open window).
            "projects_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.projects_watchers.add(stream(&name));
                }
                to(projects::list(db))
            }
            "projects_add" => {
                let added = projects::add(db, &s(args, "path"));
                if added.is_ok() {
                    self.projects_watchers.send(&json!({"change": "add"}));
                }
                to(added)
            }
            // The window's folder picker for this machine (there is no system picker for a server's folders).
            "dirs_list" => to(projects::list_folders(&s(args, "path"))),
            "projects_remove" => {
                let id = s(args, "id");
                self.terminals.kill_project(&id);
                self.agents.stop_project(&id);
                let _ = crate::drafts::drop_project(db, &id);
                let gone = projects::remove(db, &id);
                if gone.is_ok() {
                    self.projects_watchers.send(&json!({"change": "remove"}));
                }
                to(gone)
            }
            "projects_update" => {
                let settings: projects::ProjectSettings =
                    serde_json::from_value(args["settings"].clone()).map_err(|e| e.to_string())?;
                let updated = projects::update(db, &s(args, "id"), &s(args, "name"), &settings);
                if updated.is_ok() {
                    self.projects_watchers.send(&json!({"change": "update"}));
                }
                to(updated)
            }
            "projects_touch" => to(projects::touch(db, &s(args, "id"))),
            // An error the window did not catch, kept in master.log (F51: a release window has no console).
            "window_error" => {
                let text: String = s(args, "text").chars().take(2000).collect();
                eprintln!("Window error: {text}");
                Ok(Value::Null)
            }
            "projects_redetect" => {
                let found = projects::redetect(db, &s(args, "id"));
                if found.is_ok() {
                    self.projects_watchers.send(&json!({"change": "update"}));
                }
                to(found)
            }
            // g2: a project whose folder was moved or renamed points at its new place.
            "projects_move" => {
                let moved = projects::move_to(db, &s(args, "id"), &s(args, "path"));
                if moved.is_ok() {
                    self.projects_watchers.send(&json!({"change": "update"}));
                }
                to(moved)
            }
            // Files.
            "files_list_dir" => to(files::list_dir(&self.root(args)?, &s(args, "path"))),
            "files_list_all" => {
                let (list, truncated) = files::list_files(&self.root(args)?)?;
                Ok(json!({"files": list, "truncated": truncated}))
            }
            "files_read" => {
                let content = files::read_file(&self.root(args)?, &s(args, "path"))?;
                // PLAN-LIVE-VIEW step 5: a reader that has this version already gets no text back again.
                match opt(args, "unlessHash") {
                    Some(h) if h == content.hash => Ok(json!({"hash": h, "same": true})),
                    _ => to(Ok(content)),
                }
            }
            // s3: changes in the project folder made outside Jagnar, on the stream as they happen.
            "files_watch" => {
                let root = self.root(args)?;
                self.file_watches
                    .follow(&root, stream(&s(args, "onEvent")))?;
                Ok(Value::Null)
            }
            "files_read_part" => to(files::read_part(
                &self.root(args)?,
                &s(args, "path"),
                args["offset"].as_u64().unwrap_or(0),
            )),
            "snapshots_take" => to(crate::snapshots::take(
                &self.root(args)?,
                &list(args, "also"),
            )),
            "snapshots_changes" => {
                let skip = s(args, "skip");
                to(crate::snapshots::changes(
                    &self.root(args)?,
                    &s(args, "before"),
                    &list(args, "also"),
                    b(args, "git"),
                    &|p| !skip.is_empty() && p == skip,
                ))
            }
            "files_create" => to(files::create(
                &self.root(args)?,
                &s(args, "path"),
                b(args, "folder"),
            )),
            "files_rename" => to(files::rename(
                &self.root(args)?,
                &s(args, "from"),
                &s(args, "to"),
            )),
            "files_trash" => to(files::trash(&self.root(args)?, &s(args, "path"))),
            "files_write" => to(files::write_file(
                &self.root(args)?,
                &s(args, "path"),
                &s(args, "text"),
                opt(args, "expectedHash").as_deref(),
            )),
            // The window's search options (whole words, files to include and leave out) when it sends them.
            "files_search" => {
                let o = match args.get("options").filter(|o| o.is_object()) {
                    Some(o) => serde_json::from_value(o.clone()).map_err(|e| e.to_string())?,
                    None => files::SearchOptions {
                        regex: b(args, "regex"),
                        case_sensitive: b(args, "caseSensitive"),
                        ..Default::default()
                    },
                };
                to(files::search_with(
                    &self.root(args)?,
                    &s(args, "query"),
                    &o,
                    5000,
                ))
            }
            "files_replace" => {
                let o: files::SearchOptions =
                    serde_json::from_value(args["options"].clone()).map_err(|e| e.to_string())?;
                let paths = args["paths"].is_array().then(|| list(args, "paths"));
                to(files::replace_with(
                    &self.root(args)?,
                    &s(args, "query"),
                    &o,
                    &s(args, "replacement"),
                    paths.as_deref(),
                ))
            }
            // The Plan view: the task lists, files changed during a step, and the step logs.
            "files_markdown" => to(files::markdown_files(&self.root(args)?)),
            "files_plans" => to(files::plan_files(&self.root(args)?)),
            "files_changed_since" => {
                let since =
                    std::time::UNIX_EPOCH + std::time::Duration::from_millis(n(args, "sinceMs"));
                to(files::changed_since(&self.root(args)?, since, 200))
            }
            "files_log_append" => to(files::log_append(
                &self.root(args)?,
                &s(args, "path"),
                &s(args, "text"),
            )),
            // A project's secrets (24z3 A3): names only, never values. A server build reads them from its
            // environment (JAGNAR_SECRET_<NAME>) and says where to set them; a desktop master uses its credential store.
            // The machine's own Jagnar account (migration M2): a browser sign-in begins and finishes here; the window
            // in between only opens the page and passes the one-time code on.
            "account_begin" => {
                let (site, client) = crate::account::home();
                to(self.accounts.begin(&site, &client))
            }
            // O1 (f): whether this machine is signed in, for the window's gates (no call to the site).
            "gate_state" => Ok(json!({"signedIn": self.signed_in()})),
            "account_finish" => {
                let who = self.accounts.finish(&s(args, "state"), &s(args, "code"));
                self.signed_changed();
                if who.is_ok() {
                    // O1-D: on the account's devices list at once, not only at the next hourly report.
                    let _ = self.report_device();
                    // PLAN-ACCOUNT-DEVICES 4: a new sign-in may be another account; its approval looked at now.
                    crate::device_trust::forget_account(&self.dir);
                    if let Some(me) = self.me.get().and_then(|w| w.upgrade()) {
                        std::thread::spawn(move || {
                            let _ = me.check_account_devices();
                        });
                    }
                }
                to(who)
            }
            // O1-D: the account's devices; rename one; sign another out.
            "account_devices" => {
                let (site, client) = crate::account::home();
                to(self.accounts.devices(&site, &client))
            }
            // PLAN-ACCOUNT-DEVICES 5: your devices for the machine list (This PC first), and opening one of them.
            "account_list" => to(Ok(self.account_list())),
            // PLAN-SELF 2: the chats' machines_list (names, kinds, states; no addresses).
            "machines_linked" => Ok(self.machines_linked()),
            "account_device_open" => {
                Ok(json!({"server": self.open_account_device(&s(args, "id"))?}))
            }
            "account_device_rename" => {
                let (site, client) = crate::account::home();
                to(self
                    .accounts
                    .device_rename(&site, &client, &s(args, "id"), &s(args, "name")))
            }
            "account_device_sign_out" => {
                let (site, client) = crate::account::home();
                let out = self
                    .accounts
                    .device_sign_out(&site, &client, &s(args, "id"));
                // PLAN-ACCOUNT-DEVICES 11: the device signed out from here is cut off here at once.
                if out.is_ok()
                    && let Some(me) = self.me.get().and_then(|w| w.upgrade())
                {
                    std::thread::spawn(move || {
                        let _ = me.check_account_devices();
                    });
                }
                to(out)
            }
            "account_me" => {
                let (site, client) = crate::account::home();
                to(self.accounts.me_at(&site, &client))
            }
            // PLAN-ACCOUNT-DEVICES 12: whether two-step sign-in is on for the account, and the site's page for it.
            "account_two_step" => {
                let (site, client) = crate::account::home();
                to(self.accounts.two_step(&site, &client))
            }
            "account_sign_out" => {
                let (site, client) = crate::account::home();
                let out = self.accounts.sign_out(&site, &client);
                self.signed_changed();
                // PLAN-ACCOUNT-DEVICES 5: signed out, no devices are yours here.
                self.keep_account_list(Vec::new());
                // PLAN-ACCOUNT-DEVICES 11: and no link with them stays open; signing in again needs a new approval.
                crate::device_trust::forget_account(&self.dir);
                self.cut_account_links(false);
                to(out)
            }
            "secrets_store" => Ok(json!(crate::secrets::kind())),
            // mk1: where this machine keeps them, when that needs saying (a Mac: its secrets file; FileVault off).
            "secrets_note" => Ok(json!(crate::secrets::where_kept_note())),
            "secrets_names" => {
                let id = s(args, "projectId");
                projects::get(db, &id)?;
                to(Ok(crate::secrets::names(&id)))
            }
            "secrets_set" => {
                let id = s(args, "projectId");
                projects::get(db, &id)?;
                crate::secrets::set(&id, &s(args, "name"), &s(args, "value"))?;
                Ok(Value::Null)
            }
            "secrets_copy" => {
                let id = s(args, "projectId");
                let from = s(args, "fromProjectId");
                projects::get(db, &id)?;
                projects::get(db, &from)?;
                crate::secrets::copy(&id, &s(args, "name"), &from, &s(args, "fromName"))?;
                Ok(Value::Null)
            }
            "secrets_remove" => {
                let id = s(args, "projectId");
                projects::get(db, &id)?;
                crate::secrets::remove(&id, &s(args, "name"))?;
                Ok(Value::Null)
            }
            // Models (24z3 D1): this master's own providers, keys and local servers; a key never goes to the window.
            "model_key_store" => Ok(json!(crate::model_keys::kind())),
            "model_key_has" => Ok(json!(crate::model_keys::has(&s(args, "endpoint")))),
            // O2-B: OpenRouter's sign-in gives this machine a key (begun and finished here, the browser in between).
            "openrouter_begin" => crate::openrouter_auth::begin(),
            "openrouter_finish" => {
                crate::openrouter_auth::finish(&s(args, "state"), &s(args, "code"))?;
                Ok(Value::Null)
            }
            // PLAN-ASSISTANT 2: several keys a provider: "slot" 1 (default) to 5, or "new" for the first free one.
            "model_keys_list" => Ok(json!(crate::model_keys::list(&s(args, "endpoint")))),
            "model_key_note" => {
                let slot = args["slot"].as_u64().unwrap_or(1) as usize;
                crate::model_keys::set_note(&s(args, "endpoint"), slot, &s(args, "note"))?;
                Ok(Value::Null)
            }
            "model_key_set" => {
                let endpoint = s(args, "endpoint");
                let slot = match &args["slot"] {
                    Value::String(n) if n == "new" => crate::model_keys::free_slot(&endpoint)
                        .ok_or_else(|| {
                            format!(
                                "{endpoint} keeps at most {} keys: forget one first.",
                                crate::model_keys::MAX_KEYS
                            )
                        })?,
                    v => v.as_u64().unwrap_or(1) as usize,
                };
                crate::model_keys::set_slot(&endpoint, slot, &s(args, "key"))?;
                if args["note"].is_string() && !s(args, "key").is_empty() {
                    crate::model_keys::set_note(&endpoint, slot, &s(args, "note"))?;
                }
                // An online listener's key goes to a running voice at once.
                if matches!(s(args, "endpoint").as_str(), "deepgram" | "groq")
                    && self.voice.running()
                {
                    self.voice.send_keys();
                }
                Ok(Value::Null)
            }
            "models_list" => to(crate::llm::list_models(
                &crate::model_keys::with_key(endpoint_arg(args)?),
                b(args, "all"),
            )),
            "model_probe" => to(crate::model_test::real_call(
                crate::model_keys::with_key(endpoint_arg(args)?),
                s(args, "model"),
            )),
            "model_key_check" => to(crate::llm::check_key(
                &crate::model_keys::with_key(endpoint_arg(args)?),
                opt(args, "model").as_deref(),
            )),
            "local_server_status" => to(Ok(crate::local_servers::status(
                &endpoint_arg(args)?,
                opt(args, "start").as_deref(),
            ))),
            "local_server_start" => {
                crate::local_servers::start(
                    &crate::model_keys::with_key(endpoint_arg(args)?),
                    opt(args, "start").as_deref(),
                )?;
                Ok(Value::Null)
            }
            // The OmniRoute switch in Models and providers: is its server running, and stopping it.
            // A step's one command that needs administrator rights, run through the system's own Yes/No prompt (the
            // owner's click there decides); in the project's folder, or the copy a run works on.
            "run_as_admin" => {
                let project = projects::get(db, &s(args, "projectId"))?;
                let mut dir = std::path::PathBuf::from(&project.path);
                if let Some(id) = opt(args, "inCopy").filter(|i| !i.is_empty())
                    && let Some(st) = crate::copy_first::unfinished(&id, &dir)
                {
                    dir = std::path::PathBuf::from(st.copy);
                }
                to(crate::as_admin::run(&s(args, "command"), &dir))
            }
            "local_server_running" => to(Ok(crate::local_servers::answers(&endpoint_arg(args)?))),
            "local_server_stop" => {
                let ep = endpoint_arg(args)?;
                if crate::local_servers::program_for(&ep) != Some("omniroute") {
                    return Err(
                        "Jagnar stops only OmniRoute from here; stop this server where it was started.".into(),
                    );
                }
                crate::omniroute::stop(&ep)?;
                Ok(Value::Null)
            }
            "ollama_pull" => {
                let sink = stream(&s(args, "onEvent"));
                let mut last = Instant::now() - Duration::from_secs(1);
                crate::llm::ollama_pull(
                    &endpoint_arg(args)?,
                    &s(args, "model"),
                    |status, done, total| {
                        // A few updates a second are enough.
                        if last.elapsed().as_millis() >= 250 || status == "success" {
                            last = Instant::now();
                            let _ =
                                sink.send(json!({"status": status, "done": done, "total": total}));
                        }
                    },
                )?;
                Ok(Value::Null)
            }
            "brain_records" => to(Ok(crate::brain::Records::load(&paths::data_dir()))),
            // This machine's settings (24z3 A3): the window's Settings page while this master is shown.
            "settings_get" => to(crate::settings::get_all(db)),
            "settings_set" => {
                let values = crate::settings::values_arg(&args["values"])?;
                crate::settings::set_many(db, values)?;
                // The save streams the change to the windows that watch (`settings::on_change`, set in `open`).
                Ok(Value::Null)
            }
            // The settings, and every change after them on the stream: `{"values": {key: value or null}}`.
            "settings_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.settings_watchers.add(stream(&name));
                }
                to(crate::settings::get_all(db))
            }
            // What a plan keeps between runs, in this master's database, where its runner reads it.
            "plan_data_list" => to(crate::plan_data::list(db)),
            // The list, and every change after it on the stream (M5a): another window's writes, a run's.
            "plan_data_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.plan_data_watchers.add(stream(&name));
                }
                to(crate::plan_data::list(db))
            }
            "plan_data_set" => {
                let id = s(args, "projectId");
                projects::get(db, &id)?;
                let kind: crate::plan_data::Kind =
                    serde_json::from_value(args["kind"].clone()).map_err(|e| e.to_string())?;
                let file = s(args, "file");
                let kept = crate::plan_data::set(db, &id, &file, kind, &args["value"])?;
                let value = kept.map(|e| e.value).unwrap_or(Value::Null);
                self.plan_data_watchers
                    .send(&json!({"project_id": id, "file": file, "kind": kind, "value": value}));
                Ok(Value::Null)
            }
            // A window's old copies (kept in its own storage before 24z R2a), moved in once.
            "plan_data_import" => {
                let entries: Vec<crate::plan_data::Entry> =
                    serde_json::from_value(args["entries"].clone()).map_err(|e| e.to_string())?;
                to(crate::plan_data::import(db, &entries))
            }
            // Unsaved text of this master's files while the window shows another machine (24z3 Part B2).
            "drafts_put" => {
                let draft: crate::drafts::Draft =
                    serde_json::from_value(args["draft"].clone()).map_err(|e| e.to_string())?;
                if !draft.project_id.is_empty() {
                    projects::get(db, &draft.project_id)?;
                }
                crate::drafts::put(db, &draft)?;
                Ok(Value::Null)
            }
            "drafts_list" => to(crate::drafts::list(db, &s(args, "projectId"))),
            "drafts_drop" => {
                crate::drafts::drop(db, &s(args, "projectId"), &s(args, "path"))?;
                Ok(Value::Null)
            }
            // Private details given during a plan's run, in this master's credential store (a server build has
            // none and says so).
            "plan_private" => to(Ok(crate::secrets::plan_private(
                &s(args, "projectId"),
                &s(args, "file"),
            ))),
            "plan_private_add" => to(crate::secrets::plan_private_add(
                &s(args, "projectId"),
                &s(args, "file"),
                &s(args, "text"),
            )),
            "plan_private_clear" => to(crate::secrets::plan_private_clear(
                &s(args, "projectId"),
                &s(args, "file"),
            )),
            "index_find" => {
                let root = self.root(args)?;
                self.indexes.with(&root, |idx| {
                    Value::Array(
                        idx.find(&s(args, "query"), None, 80)
                            .into_iter()
                            .map(|f| {
                                json!({"path": f.path, "name": f.symbol.name, "kind": f.symbol.kind,
                                       "line": f.symbol.line, "container": f.symbol.container})
                            })
                            .collect(),
                    )
                })
            }
            "index_outline" => {
                let root = self.root(args)?;
                let path = s(args, "path");
                to(self.indexes.with(&root, |idx| {
                    idx.outline(&path).map(|s| s.to_vec()).unwrap_or_default()
                }))
            }
            "checks_run" => {
                let timeout = Duration::from_secs(n(args, "timeoutSecs").clamp(5, 1800));
                to(checks::run(&self.root(args)?, &s(args, "command"), timeout))
            }
            // Terminals: kept for TERM_GRACE when the connection that opened them ends (c2), then closed.
            "term_shells" => to(Ok(terminal::shells())),
            "term_spawn" => {
                let root = self.root(args)?;
                let sink = stream(&s(args, "onEvent"));
                let term = Sink::new(move |e: terminal::TermEvent| {
                    sink.send(serde_json::to_value(e).unwrap_or(Value::Null))
                        .is_ok()
                });
                let cwd = files::folder_in(&root, opt(args, "dir").as_deref())?;
                let id = self.terminals.spawn(
                    &s(args, "projectId"),
                    &cwd,
                    &s(args, "shell"),
                    n(args, "cols").max(10) as u16,
                    n(args, "rows").max(4) as u16,
                    term,
                )?;
                opened_terminals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone());
                self.terminals.hold(&id, holder_of(opened_terminals));
                Ok(json!(id))
            }
            "term_write" => to(self.terminals.write(&s(args, "id"), &s(args, "data"))),
            "term_resize" => to(self.terminals.resize(
                &s(args, "id"),
                n(args, "cols") as u16,
                n(args, "rows") as u16,
            )),
            // The window's switcher hid this master (24z3 Part B2): output is kept, then given back on return.
            "term_detach" => {
                self.terminals.detach(&s(args, "id"));
                Ok(Value::Null)
            }
            "term_attach" => {
                let sink = stream(&s(args, "onEvent"));
                let term = Sink::new(move |e: terminal::TermEvent| {
                    sink.send(serde_json::to_value(e).unwrap_or(Value::Null))
                        .is_ok()
                });
                self.terminals.attach(&s(args, "id"), term)?;
                // c2: it is this connection's now, kept again for a while if this one ends too.
                opened_terminals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(s(args, "id"));
                self.terminals
                    .hold(&s(args, "id"), holder_of(opened_terminals));
                Ok(Value::Null)
            }
            "term_kill" => {
                self.terminals.kill(&s(args, "id"));
                Ok(Value::Null)
            }
            // The two pipes lent to a viewer (migration M1): run a program here with its input and output carried
            // over the connection, or reach a port on this machine's localhost. Both end with the connection.
            "pipe_start" => {
                let root = self.optional_root(args)?;
                let cwd = match root {
                    Some(r) => files::folder_in(&r, opt(args, "dir").as_deref())?,
                    None => config_home()?,
                };
                let id = self.pipes.start(
                    &s(args, "program"),
                    &list(args, "args"),
                    &cwd,
                    stream(&s(args, "onEvent")),
                )?;
                opened_terminals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone());
                Ok(json!(id))
            }
            "port_open" => {
                let port = u16::try_from(n(args, "port")).map_err(|_| "That is not a port.")?;
                let id = self.pipes.open_port(port, stream(&s(args, "onEvent")))?;
                opened_terminals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone());
                Ok(json!(id))
            }
            // Generic questions about this machine, for a viewer's coding tools (M1); no tool is known here.
            "host_info" => Ok(crate::pipes::host::info()),
            "host_find" => Ok(json!(crate::pipes::host::find(&s(args, "program")))),
            "host_exists" => Ok(json!(Path::new(&s(args, "path")).exists())),
            "host_run" => {
                let cwd = opt(args, "cwd")
                    .filter(|c| !c.is_empty())
                    .map(PathBuf::from);
                let timeout = Duration::from_secs(n(args, "timeoutSecs").clamp(5, 1800));
                // Output lines as they come, when the caller listens (an install the user waits for).
                let live = opt(args, "onEvent")
                    .filter(|e| !e.is_empty())
                    .map(|e| stream(&e));
                crate::pipes::host::run(
                    &s(args, "program"),
                    &list(args, "args"),
                    cwd.as_deref(),
                    timeout,
                    live,
                )
            }
            "host_write_new" => {
                crate::pipes::host::write_new(&s(args, "path"), &s(args, "text"))?;
                Ok(Value::Null)
            }
            "host_read" => Ok(json!(crate::pipes::host::read_small(&s(args, "path"))?)),
            "host_fetch" => {
                crate::pipes::host::fetch(
                    &s(args, "url"),
                    &s(args, "archive"),
                    &s(args, "into"),
                    &s(args, "expect"),
                    &s(args, "version"),
                )?;
                Ok(Value::Null)
            }
            "pipe_send" | "port_send" => {
                self.pipes
                    .send(&s(args, "id"), n(args, "seq"), &s(args, "data"))?;
                Ok(Value::Null)
            }
            "pipe_stop" | "port_close" => {
                self.pipes.stop(&s(args, "id"));
                Ok(Value::Null)
            }
            // Backups and the data folder (24z3 D3): the master's own, on by default like the desktop app's (in
            // backups::master_default_dir: Documents on Windows/macOS, ~/jagnar-backups on Linux); its pointer file is in its own data folder; the data folder itself is
            // set where it starts (--data or JAGNAR_MASTER_DATA), so Settings only shows it.
            // ba1: on the app's own data these are This PC's backups, in the app's folder with its window storage,
            // where the daily job puts them (backup_place); the master's own folder showed other backups.
            "backups_info" => {
                let d = &self.dir;
                let (_, default) = backup_place(d, self.app_data);
                to(Ok(crate::backups::info(d, d, Some(&default))))
            }
            "backups_set" => to(crate::backups::set(
                &self.dir,
                &s(args, "folder"),
                args["off"].as_bool().unwrap_or(false),
            )),
            "backups_now" => {
                let (web, default) = backup_place(&self.dir, self.app_data);
                to(crate::backups::now_backup(
                    &self.dir,
                    web.as_deref(),
                    Some(&default),
                ))
            }
            "backups_restore" => {
                let d = &self.dir;
                let (_, default) = backup_place(d, self.app_data);
                to(crate::backups::book_restore(
                    d,
                    d,
                    Some(&default),
                    Path::new(&s(args, "path")),
                ))
            }
            "backups_cancel_restore" => to(crate::backups::cancel_restore(&self.dir)),
            "backups_dismiss_note" => to(crate::backups::dismiss_note(&self.dir)),
            "backups_remove" => to(crate::backups::remove_one(
                &self.dir,
                Some(&backup_place(&self.dir, self.app_data).1),
                Path::new(&s(args, "path")),
            )),
            "data_location_info" => {
                let d = &self.dir;
                let loc = crate::data_location::read(d);
                Ok(json!({
                    "current": d.to_string_lossy(),
                    "defaultDir": paths::default_master_dir().to_string_lossy(),
                    "pending": null,
                    "old": null,
                    "note": loc.note,
                    "fixed": true,
                }))
            }
            // What a restart stops (the window says so before asking), and the restart itself.
            "master_busy" => Ok(json!({
                "agents": self.agents.open_count(),
                "runs": self.runs.active().len(),
            })),
            // M8a: what this master's own look on the update channel found, and a look now.
            "update_status" => to(Ok(self.updates.state())),
            "update_check" => {
                // O1-K: "Check for updates" also looks for newer knowledge (in the background).
                let (db, tell) = (self.db.clone(), self.inbox_teller());
                std::thread::spawn(move || {
                    crate::knowledge_pack::check(&db, &*tell);
                });
                to(Ok(self.updates.check(self.app_data)))
            }
            // O1-K: this machine's knowledge release, and a look for a newer one now.
            "knowledge_state" => Ok(crate::knowledge_pack::state(&self.db)),
            "knowledge_check" => Ok(crate::knowledge_pack::check(
                &self.db,
                &*self.inbox_teller(),
            )),
            // M8b: put the update in (download, signature, start test, wait for work, swap, restart from it). M8c: the
            // window's "Update to x" holds once it is checked ("Restart to update" asks again without hold).
            "update_install" => to(self.update_install(args["hold"].as_bool().unwrap_or(false))),
            // How many agents work here now (the window's machine switcher shows it, 24z3 step 4).
            "agents_working" => Ok(json!(crate::agent::working_count(&self.db))),
            "master_restart" => {
                self.restart(&self.dir)?;
                Ok(Value::Null)
            }
            // This machine and its setup (24z3 D2): the guide, the setup wizard and the status bar while it is shown.
            "machine_info" => to(Ok(crate::machine::detect())),
            // The Mac's Screen Recording and Accessibility allows (Settings, Mac permissions); a look also settles
            // the Inbox item about them.
            "mac_permissions" => Ok(self.check_mac_permissions()),
            "mac_permissions_open" => {
                crate::mac_permissions::open_page(&s(args, "which")).map(|()| Value::Null)
            }
            "mac_permissions_reveal" => crate::mac_permissions::reveal().map(|()| Value::Null),
            // The "Agents at a time" suggestion: free memory and the usage-limit history (lanes plan step 7).
            "plan_lanes_suggestion" => to(Ok(crate::plan::v2::lanes::suggestion_now(db))),
            "machine_room" => to(Ok(
                crate::machine::room().map(|r| (r.free_ram_gb, r.free_vram_gb))
            )),
            "setup_tools" => to(Ok(crate::local_servers::tools())),
            "setup_install_plan" => to(crate::local_servers::install_plan(&s(args, "tool"))),
            // c1: Claude Code on this machine, installed and signed in from the window.
            "setup_claude" => to(Ok(crate::local_servers::claude_status())),
            "setup_install_start" => {
                let sink = stream(&s(args, "onEvent"));
                let term = Sink::new(move |e: terminal::TermEvent| {
                    sink.send(serde_json::to_value(e).unwrap_or(Value::Null))
                        .is_ok()
                });
                let id = crate::local_servers::install_start(
                    &self.terminals,
                    &s(args, "tool"),
                    n(args, "cols").max(10) as u16,
                    n(args, "rows").max(4) as u16,
                    term,
                )?;
                opened_terminals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone());
                Ok(json!(id))
            }
            "jagnar_usage" => to(Ok(crate::usage::usage(watch::watched()))),
            // Start-up and Claude Code updates (24z3 D4): this master's own list, started with the master.
            "startup_start" => {
                let items: Vec<crate::startup::Item> =
                    serde_json::from_value(args["items"].clone()).map_err(|e| e.to_string())?;
                self.startup.start_all(&items);
                to(Ok(self.startup.statuses()))
            }
            "startup_status" => to(Ok(self.startup.statuses())),
            "startup_restart" => {
                let item: crate::startup::Item =
                    serde_json::from_value(args["item"].clone()).map_err(|e| e.to_string())?;
                self.startup.restart(&item);
                to(Ok(self.startup.statuses()))
            }
            "startup_stop" => {
                self.startup.stop(&s(args, "id"));
                to(Ok(self.startup.statuses()))
            }
            "startup_headroom" => to(Ok(crate::startup::headroom_path())),
            "claude_settings_base_url" => to(Ok(crate::claude_update::settings_base_url())),
            "claude_versions" => to(crate::claude_update::versions()),
            // The models the installed Claude Code offers (kept answer at once; `fresh`: asked again first when its
            // version changed). No tokens are spent: Claude Code answers from its own list.
            "claude_models" => to(Ok(crate::claude_models::answer(b(args, "fresh")))),
            "claude_update" => to(crate::claude_update::update()),
            // Memory entries (24z3 D7): this master's own memory, as the desktop answers them for This PC.
            "memory_list" => to(crate::memory::list(
                db,
                opt(args, "project").as_deref(),
                b(args, "suggested"),
            )),
            "memory_save" => {
                let entry: crate::memory::Entry =
                    serde_json::from_value(args["entry"].clone()).map_err(|e| e.to_string())?;
                to(crate::memory::save(db, &entry))
            }
            "memory_delete" => {
                crate::memory::delete(db, &s(args, "id"))?;
                Ok(Value::Null)
            }
            // PM a: the owner's answer about the project, kept in This project at once (one entry per title).
            "memory_keep" => to(crate::memory::keep_owner_fact(
                db,
                &s(args, "project"),
                &s(args, "title"),
                &s(args, "body"),
            )),
            // PM c: what the memory knows that applies to a project, one line per entry (for the check).
            "memory_lines" => to(Ok(crate::memory::project_lines(
                db,
                &s(args, "project"),
                3000,
            ))),
            "memory_slice" => to(crate::memory::slice(
                db,
                opt(args, "project").as_deref(),
                &s(args, "query"),
                (n(args, "budget") as usize).clamp(200, 20000),
                b(args, "count"),
            )),
            "memory_search" => to(crate::memory::search(
                db,
                opt(args, "project").as_deref(),
                &s(args, "query"),
                50,
            )),
            // The memory disk (24z3 D6): this master's own disk (from its settings), passphrase and sync.
            "memory_disk_device" => to(Ok(crate::memory_disk::device(&self.dir))),
            "memory_disk_status" => to(Ok(crate::memory_disk::status(db))),
            "memory_disk_passphrase_saved" => Ok(json!(crate::memory_disk::passphrase().is_ok())),
            "memory_disk_passphrase_set" => {
                crate::memory_disk::passphrase_set(&s(args, "passphrase"))?;
                Ok(Value::Null)
            }
            "memory_disk_passphrase_forget" => {
                crate::memory_disk::passphrase_forget()?;
                Ok(Value::Null)
            }
            // O1-M: with the account chosen, Sync now, versions and restore go to the account.
            "memory_disk_sync" if self.memory_on_account() => {
                to(self.with_memory_account(crate::memory_account::sync))
            }
            "memory_disk_versions" if self.memory_on_account() => {
                to(self.with_memory_account(crate::memory_account::versions))
            }
            "memory_disk_restore" if self.memory_on_account() => {
                let name = s(args, "name");
                to(self.with_memory_account(|c| crate::memory_account::restore(c, &name)))
            }
            "memory_disk_sync" => to(crate::memory_disk::sync_here(db, &self.dir)),
            "memory_disk_versions" => to(crate::memory_disk::versions_here(db, &self.dir)),
            "memory_disk_restore" => to(crate::memory_disk::restore_here(
                db,
                &self.dir,
                &s(args, "name"),
            )),
            // O1-M: synced memory through the Jagnar account.
            "memory_account_status" => to(Ok(crate::memory_account::status(db))),
            "memory_account_on" => {
                // ma1: the memory disk is the account from now on (the window set it before asking; a call from
                // elsewhere left it off, and the machine asked for a key it then never used).
                let mut disk = crate::settings::get_all(db)?
                    .get("memoryDisk")
                    .cloned()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                disk["mode"] = json!("account");
                disk["auto"] = json!(true);
                crate::settings::set_many(db, json!({ "memoryDisk": disk }).as_object().unwrap())?;
                crate::memory_account::mark_on(db);
                to(self.with_memory_account(|c| {
                    crate::memory_account::turn_on(c).inspect_err(|_| {
                        let _ = crate::memory_account::look(c);
                    })
                }))
            }
            "memory_account_check" => to(Ok(self.with_memory_account(crate::memory_account::look))),
            "memory_account_ask_again" => {
                to(self.with_memory_account(crate::memory_account::ask_again))
            }
            "memory_account_recovery_code" => {
                to(self.with_memory_account(crate::memory_account::recovery_code))
            }
            "memory_account_use_code" => {
                let code = s(args, "code");
                to(
                    self.with_memory_account(|c| {
                        crate::memory_account::use_recovery_code(c, &code)
                    }),
                )
            }
            // O1-S: set up like my other device: the account's other set-up copies, what one would bring, copy it once.
            "setup_copies" => to(self.with_memory_account(crate::setup_copy::list)),
            "setup_preview" => {
                let file = s(args, "file");
                to(self.with_memory_account(|c| crate::setup_copy::preview(c, &file)))
            }
            "setup_apply" => {
                let file = s(args, "file");
                let (with_settings, with_keys) = (
                    args["settings"].as_bool().unwrap_or(false),
                    args["keys"].as_bool().unwrap_or(false),
                );
                to(self.with_memory_account(|c| {
                    crate::setup_copy::apply(c, &file, with_settings, with_keys)
                }))
            }
            "memory_account_start_over" => {
                to(self.with_memory_account(crate::memory_account::start_over))
            }
            // Agent setup (24z3 D6): the agents' own config files in this machine's home folder and its projects, a
            // running session's model or mode, and the chat clean-up of this machine's chats.
            "agent_config_list" => to(crate::agent_config::list(
                &s(args, "provider"),
                &config_home()?,
                self.optional_root(args)?.as_deref(),
            )),
            "agent_config_read" => to(crate::agent_config::read(
                &s(args, "provider"),
                &s(args, "id"),
                &config_home()?,
                self.optional_root(args)?.as_deref(),
            )),
            "agent_config_write" => to(crate::agent_config::write(
                &s(args, "provider"),
                &s(args, "id"),
                &config_home()?,
                self.optional_root(args)?.as_deref(),
                &s(args, "text"),
                opt(args, "expectedHash").as_deref(),
            )),
            "agent_configure" => {
                self.agents.configure(
                    db,
                    &s(args, "sessionId"),
                    opt(args, "model").as_deref(),
                    opt(args, "mode").as_deref(),
                )?;
                Ok(Value::Null)
            }
            "agent_clean_up" => {
                let keep: Vec<String> =
                    serde_json::from_value(args["keep"].clone()).unwrap_or_default();
                let removed = agent::clean_up_chats(
                    db,
                    args["days"].as_i64().unwrap_or(0),
                    &keep,
                    crate::store::now(),
                );
                // Images only the removed chats showed go with them (24n). None removed (every window start, most
                // days): no image lost its chat, so the whole-database scan is skipped.
                if removed.as_ref().is_ok_and(|n| *n > 0) {
                    let _ = agent::remove_unused_images(
                        db,
                        &self.dir.join("attachments"),
                        agent::UNUSED_IMAGE_AGE,
                    );
                }
                to(removed)
            }
            // OmniRoute (24z3 D5): the one on this master's machine, with this master's keys.
            "omniroute_connect" => {
                crate::omniroute::connect(&endpoint_arg(args)?)?;
                Ok(Value::Null)
            }
            "omniroute_connections" => to(crate::omniroute::connections(&endpoint_arg(args)?)),
            "omniroute_catalog" => to(crate::omniroute::catalog(&endpoint_arg(args)?)),
            "omniroute_add_key" => {
                crate::omniroute::add_key_with(
                    &endpoint_arg(args)?,
                    &s(args, "provider"),
                    opt(args, "key"),
                    opt(args, "saved"),
                )?;
                Ok(Value::Null)
            }
            "omniroute_test" => {
                crate::omniroute::test(&endpoint_arg(args)?, &s(args, "id"))?;
                Ok(Value::Null)
            }
            "omniroute_remove" => {
                crate::omniroute::remove(&endpoint_arg(args)?, &s(args, "id"))?;
                Ok(Value::Null)
            }
            "omniroute_sign_in" => {
                crate::omniroute::sign_in(&endpoint_arg(args)?, &s(args, "provider"))?;
                Ok(Value::Null)
            }
            "omniroute_make_combo" => {
                let models: Vec<String> =
                    serde_json::from_value(args["models"].clone()).map_err(|e| e.to_string())?;
                crate::omniroute::make_combo(&endpoint_arg(args)?, &s(args, "name"), &models)?;
                Ok(Value::Null)
            }
            "omniroute_look" => to(Ok(self.omniroute_look())),
            // Git.
            "git_status" => to(git::status(&self.root(args)?)),
            "git_diff" => to(git::diff(&self.root(args)?, &s(args, "path"))),
            "git_stage" => to(git::stage(&self.root(args)?, &s(args, "path"))),
            "git_revert" => to(git::revert(&self.root(args)?, &s(args, "path"))),
            "git_versions" => to(git::versions(&self.root(args)?, &s(args, "path"))),
            "git_set_index" => to(git::set_index(
                &self.root(args)?,
                &s(args, "path"),
                &s(args, "text"),
            )),
            "git_unstage" => to(git::unstage(&self.root(args)?, &s(args, "path"))),
            "git_stage_all" => to(git::stage_all(&self.root(args)?)),
            "git_commit" => to(git::commit(
                &self.root(args)?,
                &s(args, "message"),
                b(args, "amend"),
                b(args, "all"),
            )),
            "git_sync" => to(git::sync(&self.root(args)?, &s(args, "action"))),
            "git_branches" => to(git::branches(&self.root(args)?)),
            "git_switch" => to(git::switch(
                &self.root(args)?,
                &s(args, "name"),
                b(args, "create"),
            )),
            "git_stashes" => to(git::stashes(&self.root(args)?)),
            "git_stash" => to(git::stash(
                &self.root(args)?,
                &s(args, "action"),
                n(args, "index") as u32,
                &s(args, "message"),
            )),
            "git_log" => to(git::log(
                &self.root(args)?,
                opt(args, "path").as_deref(),
                n(args, "max").max(1) as u32,
            )),
            "git_show" => to(git::show(
                &self.root(args)?,
                &s(args, "sha"),
                opt(args, "path").as_deref(),
            )),
            "git_blame" => to(git::blame(
                &self.root(args)?,
                &s(args, "path"),
                n(args, "line") as u32,
            )),
            // Agent sessions: they keep running when the connection ends; their output is stored.
            "agent_info" => to(Ok(agent::info())),
            "agent_sessions" => to(agent::list_sessions(db, &s(args, "projectId"))),
            "agent_file_history" => to(agent::file_history(
                db,
                &s(args, "projectId"),
                &s(args, "path"),
            )),
            "agent_session_events" => to(agent::session_events(db, &s(args, "sessionId"))),
            "agent_session_times" => to(agent::session_event_times(db, &s(args, "sessionId"))),
            "agent_session_page" => to(agent::session_page(
                db,
                &s(args, "sessionId"),
                args["before"].as_u64().map(|n| n as usize),
                args["limit"].as_u64().map(|n| n as usize),
                args["from"].as_u64().map(|n| n as usize),
            )),
            // PLAN-MOBILE step 9: the pictures tools gave in a session, listed, then one at a time.
            "agent_session_pictures" => to(agent::session_pictures(db, &s(args, "sessionId"))),
            "agent_session_picture" => to(agent::session_picture(
                db,
                &s(args, "sessionId"),
                args["n"].as_u64().unwrap_or(0) as usize,
            )),
            // PLAN-MOBILE step 10: a chat followed live from another device beside the window that runs it; the
            // session and its stored lines first.
            // Step 59: the chat handover, run here. Hand over now (the owner's yes, or a starred chat reopened for its
            // note), "Not now" (no offer until the chat has grown more), and a reopened chat's kept note taken on
            // with the owner's message (or dropped).
            "agent_handover" => to(crate::chat_handover::begin(
                &self.agents,
                db,
                &s(args, "sessionId"),
                b(args, "noteOnly"),
            )),
            "agent_handover_not_now" => {
                let id = s(args, "sessionId");
                crate::chat_handover::not_now(
                    db,
                    &id,
                    crate::chat_handover::context(db, &id).max(1),
                );
                Ok(Value::Null)
            }
            "agent_handover_note" => to(agent::with_via(&s(args, "via"), || {
                crate::chat_handover::take_note(
                    &self.agents,
                    db,
                    &s(args, "sessionId"),
                    opt(args, "note").as_deref(),
                    &s(args, "message"),
                )
            })),
            "agent_watch" => {
                let sink = stream(&s(args, "onEvent"));
                let events = Sink::new(move |e: agent::AgentEvent| {
                    sink.send(serde_json::to_value(e).unwrap_or(Value::Null))
                        .is_ok()
                });
                let id = s(args, "sessionId");
                // Step 58: a chat handed over while this app was away goes on in a newer session; the app is told at
                // once (`continuedBy`, that session's record) and moves there, whatever it missed while away.
                let newest = agent::newest(db, &id);
                let continued_by = (newest != id)
                    .then(|| agent::get(db, &newest).ok())
                    .flatten()
                    .and_then(|s| serde_json::to_value(s).ok());
                // PLAN-LIVE-VIEW step 3: the window names its watch (to stop it) and reads a part of the chat, as
                // agent_session_page does; the phone's watch reads the whole chat.
                let watched = match opt(args, "watchId").filter(|n| !n.is_empty()) {
                    None => self
                        .agents
                        .watch(db, &id, events)
                        .map(|(session, lines)| json!({"session": session, "lines": lines})),
                    Some(name) => self
                        .agents
                        .follow(db, &id, &name, events)
                        .and_then(|session| {
                            let mut page = agent::session_page(
                                db,
                                &id,
                                None,
                                args["limit"].as_u64().map(|n| n as usize),
                                args["from"].as_u64().map(|n| n as usize),
                            )?;
                            page["session"] =
                                serde_json::to_value(session).map_err(|e| e.to_string())?;
                            Ok(page)
                        }),
                };
                // Step 59: a handover under way (or a kept note) is told to an app as soon as it watches.
                let handover = crate::chat_handover::state(&self.agents, db, &id);
                watched.map(|mut v| {
                    if let Some(c) = continued_by {
                        v["continuedBy"] = c;
                    }
                    if let Some(h) = handover {
                        v["handover"] = h;
                    }
                    v
                })
            }
            "agent_unwatch" => {
                self.agents
                    .unfollow(&s(args, "sessionId"), &s(args, "watchId"));
                Ok(Value::Null)
            }
            "agent_start" => {
                let mut project = projects::get(db, &s(args, "projectId"))?;
                // The check before a run that goes on in its copy reads the copy (found 2026-12-03: it read the
                // project and asked about steps already done on the copy). Only that project's unfinished copy.
                if let Some(id) = opt(args, "inCopy").filter(|i| !i.is_empty()) {
                    let st =
                        crate::copy_first::unfinished(&id, std::path::Path::new(&project.path))
                            .ok_or("That copy of the project is not there any more.")?;
                    project.path = st.copy;
                }
                // No stream named (a phone that follows the chat with agent_watch): the events keep going to
                // whoever listens now.
                let events = opt(args, "onEvent").filter(|n| !n.is_empty()).map(|name| {
                    let sink = stream(&name);
                    Sink::new(move |e: agent::AgentEvent| {
                        sink.send(serde_json::to_value(e).unwrap_or(Value::Null))
                            .is_ok()
                    })
                });
                // Step 58: the app that sent the prompt (window, phone, cli) is kept with it in the chat.
                let via = s(args, "via");
                to(agent::with_via(&via, || {
                    self.agents.start(
                        db,
                        &project,
                        opt(args, "sessionId").as_deref(),
                        &s(args, "prompt"),
                        &s(args, "model"),
                        &s(args, "mode"),
                        opt(args, "baseUrl").as_deref(),
                        opt(args, "effort").as_deref(),
                        b(args, "lean"),
                        b(args, "indexTools"),
                        b(args, "browserTools"),
                        opt(args, "context").as_deref(),
                        &args
                            .get("files")
                            .filter(|v| !v.is_null())
                            .map(|v| serde_json::from_value::<Vec<agent::Attachment>>(v.clone()))
                            .transpose()
                            .map_err(|e| e.to_string())?
                            .unwrap_or_default(),
                        opt(args, "agent").as_deref().unwrap_or("claude-code"),
                        args.get("setup")
                            .filter(|v| !v.is_null())
                            .map(|v| {
                                crate::brain::with_keys(&v.to_string(), crate::model_keys::get)
                            })
                            .transpose()?
                            .as_deref(),
                        None,
                        events,
                        // The window's watch of this chat (PLAN-LIVE-VIEW step 3) does not get its own message back.
                        opt(args, "watchId").as_deref(),
                    )
                }))
            }
            // A question card's answers (the agent's question tool), else Approve or Decline. A card whose agent
            // ended starts the agent again with the answer.
            "agent_respond" if args["answers"].is_object() => {
                let (id, rid) = (s(args, "sessionId"), s(args, "requestId"));
                let via = opt(args, "via").unwrap_or_else(|| "window".into());
                let r = self
                    .agents
                    .answer_or_resume(db, &id, &rid, &args["answers"], |prompt| {
                        self.agents.resume(db, &id, prompt, &via)
                    });
                if r.is_ok() {
                    self.question_answered(&rid);
                }
                to(r)
            }
            "agent_respond" => {
                let rid = s(args, "requestId");
                let r = self.agents.respond(
                    db,
                    &s(args, "sessionId"),
                    &rid,
                    b(args, "allow"),
                    &s(args, "remember"),
                );
                if r.is_ok() {
                    self.question_answered(&rid);
                }
                to(r)
            }
            // A chat's screen tool checks the user's Allow for an asked act (send, delete, close ...).
            "screen_approval_take" => Ok(json!(
                self.agents
                    .take_screen_approval(&s(args, "approved"), &args["acts"])
            )),
            "agent_grants" => to(Ok::<_, String>(self.agents.grants(&s(args, "sessionId")))),
            "agent_forget_grants" => {
                self.agents.forget_grants(&s(args, "sessionId"));
                to(Ok::<_, String>(()))
            }
            "agent_stop" => {
                agent::mark_stopped(db, &s(args, "sessionId"));
                self.agents.stop(&s(args, "sessionId"));
                Ok(Value::Null)
            }
            "agent_interrupt" => to(self.agents.interrupt(db, &s(args, "sessionId"))),
            "agent_cancel_wait" => to(Ok::<_, String>(crate::chat_limit_wait::cancel(
                &self.agents,
                db,
                &s(args, "sessionId"),
                "cancelled",
            ))),
            "agent_rename" => to(agent::rename(db, &s(args, "sessionId"), &s(args, "title"))),
            "agent_link" => to(self
                .agents
                .link(db, &s(args, "sessionId"), &s(args, "from"))),
            "agent_handover_off" => to(agent::set_handover_off(
                db,
                &s(args, "sessionId"),
                b(args, "off"),
            )),
            "agent_saved" => to(agent::set_saved(
                db,
                &s(args, "sessionId"),
                b(args, "saved"),
            )),
            "agent_delete" => {
                self.agents.stop(&s(args, "sessionId"));
                let done = agent::delete(db, &s(args, "sessionId"));
                // Its images go too when no other message shows them (24n).
                let _ = agent::remove_unused_images(
                    db,
                    &self.dir.join("attachments"),
                    agent::UNUSED_IMAGE_AGE,
                );
                to(done)
            }
            "agent_usage_since" => to(agent::usage_since(db, args["since"].as_i64().unwrap_or(0))),
            // What the chat attaches: a web page, an image kept with a message (migration M5a).
            "attachment_page" => to(crate::attachments::read_page(&s(args, "url"))),
            "attachment_image" => to(crate::attachments::stored_image(
                &self.dir.join("attachments"),
                &s(args, "file"),
            )),
            // The brain's one-off decision with this machine's keys, and the shared knowledge it reads (M5a).
            "core_decide" => {
                let setup = crate::brain::with_keys(&s(args, "setup"), crate::model_keys::get)?;
                let setup: crate::brain::Setup =
                    serde_json::from_str(&setup).map_err(|e| e.to_string())?;
                to(crate::brain::decide(
                    &setup,
                    &s(args, "system"),
                    &s(args, "prompt"),
                ))
            }
            "knowledge_fetch" => {
                let url = s(args, "url");
                to(if url.trim().is_empty() {
                    crate::knowledge::fetch_default()
                } else {
                    crate::knowledge::fetch(&url, crate::knowledge::PUBLIC_KEY)
                })
            }
            "browser_agent_view" => to(Ok(crate::preview::agent_view(&agent::browser_state_file(
                &s(args, "sessionId"),
            )?))),
            "browser_agent_shot" => to(crate::preview::agent_shot(&agent::browser_state_file(
                &s(args, "sessionId"),
            )?)),
            // LM1: a live picture of the session's test browser, for the Preview while it is watched.
            "browser_live_start" => {
                let sink = stream(&s(args, "onEvent"));
                to(self
                    .lives
                    .start(&agent::browser_state_file(&s(args, "sessionId"))?, sink))
            }
            "browser_live_ack" => to(self.lives.ack(&s(args, "id"))),
            "browser_live_stop" => {
                self.lives.stop(&s(args, "id"));
                Ok(Value::Null)
            }
            // Plan runs.
            "runs_save" => {
                projects::get(db, &s(args, "projectId"))?;
                to(runs::save(
                    db,
                    &s(args, "projectId"),
                    &s(args, "id"),
                    &s(args, "file"),
                    &s(args, "status"),
                    &s(args, "data"),
                ))
            }
            "runs_list" => to(runs::list_of(
                db,
                &s(args, "projectId"),
                opt(args, "file").as_deref(),
                args["limit"].as_u64().map_or(50, |n| n as usize),
            )),
            "runs_list_all" => to(runs::list_all(db, n(args, "limit").max(1) as usize)),
            // The plan's judge tab (PLAN-JUDGE-CHAT step 5, master_v2_answer.rs).
            "plan_judge_say" => self.v2_judge_say(&s(args, "projectId"), args, None),
            "plan_judge_timeline" => self.v2_judge_timeline(&s(args, "projectId"), args),
            c if c.starts_with("plan_run_") => self.plan_run(c, args, stream),
            c if c.starts_with("inbox_") => self.inbox(c, args, stream),
            c if c.starts_with("tasks_") => self.tasks(c, args, stream),
            c if c.starts_with("window_state") => self.window_state(c, args, stream),
            c if c.starts_with("skills_") => self.skills_cmd(c, args),
            // PLAN-SEARCH: reading pages and what is kept of the web stand with the voice's search.
            c if c.starts_with("voice_") || c.starts_with("web_") => {
                self.voice_cmd(c, args, stream)
            }
            // Live mode (PLAN-LIVE-MODE) is answered with the voice's commands.
            "live_start" | "live_stop" | "live_state" | "live_pause" => {
                self.voice_cmd(cmd, args, stream)
            }
            // A chat's sign_in act is done by the voice's sign-in code.
            "screen_sign_in" | "screen_fill_card" => self.voice_cmd(cmd, args, stream),
            // Stage V: the screen helper in the signed-in session links here (screen_helper.rs).
            "screen_helper_attach" => {
                let id =
                    crate::screen_helper::attach(stream(&s(args, "onEvent")), b(args, "raised"));
                Ok(json!({"helper": id}))
            }
            "screen_helper_reply" => {
                let answer = match args.get("err") {
                    Some(e) => Err(e
                        .as_str()
                        .unwrap_or("The screen helper failed.")
                        .to_string()),
                    None => Ok(args["ok"].clone()),
                };
                crate::screen_helper::reply(args["req"].as_u64().unwrap_or(0), answer);
                Ok(Value::Null)
            }
            c if c.starts_with("servers_") || c.starts_with("remote_") => {
                let out = self.servers(c, args, stream)?;
                if c == "remote_call" {
                    self.note_forwarded(args, &out, opened_terminals);
                }
                Ok(out)
            }
            // A found project studied before the voice answers about it (PLAN-VOICE-HANDS 24, owner 2026-12-22): its
            // index (built the first time), notes, decisions and plans, compared with the kept summary's stamps in code.
            "voice_study" => to(crate::voice_study::study(&self.db, &s(args, "id"))),
            "voice_study_save" => {
                let sources: Vec<crate::voice_study::Source> =
                    serde_json::from_value(args["sources"].clone()).unwrap_or_default();
                let kept = crate::voice_study::save(
                    &self.db,
                    &s(args, "id"),
                    &s(args, "summary"),
                    &sources,
                )?;
                Ok(json!({"summary": kept}))
            }
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }
}

pub(crate) fn hostname() -> String {
    // dn1: macOS has no HOSTNAME in a program's environment and no /etc/hostname, so a Mac was listed without a name:
    // there the computer's own name ("Neel's Mac mini") is used, and `hostname` is the last way anywhere.
    let out = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    let given = |v: Option<String>| v.map(|h| h.trim().to_string()).filter(|h| !h.is_empty());
    given(std::env::var("HOSTNAME").ok())
        .or_else(|| given(std::env::var("COMPUTERNAME").ok()))
        .or_else(|| {
            if cfg!(target_os = "macos") {
                given(out("scutil", &["--get", "ComputerName"]))
            } else {
                None
            }
        })
        .or_else(|| given(std::fs::read_to_string("/etc/hostname").ok()))
        .or_else(|| given(out("hostname", &[])))
        .unwrap_or_default()
}

/// Answers one connection's messages until it ends, then closes the terminals it opened. Each command runs on its
/// own thread, so a long one (a test run, a push) does not hold up the others.
/// Mobile step 11: the item a told Inbox change added, when it is new.
fn new_inbox_item(change: &Value) -> Option<crate::inbox::InboxItem> {
    if change["change"] != "add" || change["new"] != true {
        return None;
    }
    serde_json::from_value(change["item"].clone()).ok()
}

/// Mobile step 11: whether a new Inbox item wakes the phones: the Notifications settings' choice of what is told
/// and their quiet hours, at local minute `minute`. Desktop notifications turned off do not stop the phone's.
fn push_wanted(
    s: &crate::notify::NotifySettings,
    item: &crate::inbox::InboxItem,
    minute: u16,
) -> bool {
    let phone = crate::notify::NotifySettings {
        desktop: true,
        ..s.clone()
    };
    crate::notify::wanted(&phone, item) && !crate::notify::held_quiet(&phone, item, minute)
}

pub fn handle_connection(master: Arc<Master>, input: impl BufRead, out: Out) {
    handle_connection_from(master, input, out, false)
}

/// Who is at the other end of a connection to this master.
#[derive(Debug, Clone)]
pub enum Peer {
    /// The window, the command line, an SSH link or a local link: everything this master offers.
    Own,
    /// PLAN-ACCOUNT-DEVICES 6: another device of this machine's Jagnar account, over a session sealed by the two
    /// devices' keys (its signing key).
    Account(String),
    /// A computer paired through the relay: its pairing id, and the relay side that keeps the pairing (with its
    /// project limit, PLAN-ACCOUNT-DEVICES 10).
    Paired(String, std::sync::Weak<crate::relay_client::RelayMaster>),
}

/// PLAN-ACCOUNT-DEVICES 9: what one of your devices asks after its first good link by device keys with this machine:
/// to forget the relay pairing it had with this machine (`{"pairing": id}`), now that the account links the two.
/// Answered only on an account session; forgetting a pairing that is gone already is no error.
pub const FORGET_PAIRING: &str = "relay_forget_pairing";

/// O1 (f): as handle_connection; `gated` for the window's and the command line's own connections (their hello says
/// "from"), whose calls beyond the editor need this machine signed in. Links from other masters are not gated here:
/// the master that sent the call checked its own window.
pub fn handle_connection_from(master: Arc<Master>, input: impl BufRead, out: Out, gated: bool) {
    handle_connection_as(master, input, out, gated, Peer::Own)
}

/// As handle_connection_from, for a connection from `peer` (a relay session says whose it is).
pub fn handle_connection_as(
    master: Arc<Master>,
    input: impl BufRead,
    out: Out,
    gated: bool,
    peer: Peer,
) {
    let terminals: Arc<Mutex<HashSet<String>>> = Arc::default();
    let mut running = Vec::new();
    // PLAN-ACCOUNT-DEVICES 17: whether this connection's device gave the guard its code, and its open connections.
    let guard_conn = Arc::new(crate::guard::Conn::default());
    if let Peer::Account(key) = &peer {
        master.guard.connected(key);
    }
    for line in input.lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let (master, out, terminals, peer, guard_conn) = (
            master.clone(),
            out.clone(),
            terminals.clone(),
            peer.clone(),
            guard_conn.clone(),
        );
        running.push(std::thread::spawn(move || {
            let id = msg["id"].clone();
            let cmd = msg["cmd"].as_str().unwrap_or("");
            let stream_out = out.clone();
            let stream = move |name: &str| {
                let (o, name) = (stream_out.clone(), name.to_string());
                Sink::new(move |event: Value| {
                    send_line(&o, &json!({"stream": name, "event": event}))
                })
            };
            let done = if gated {
                master.gate(cmd, &msg["args"])
            } else {
                Ok(())
            };
            // PLAN-SELF 5: the voice's machine and settings commands come only from this machine's own window (or
            // command line), never from another device, a paired computer or another master's link.
            let done = done.and_then(|_| {
                if crate::gate::own_window_only(cmd) && !(gated && matches!(peer, Peer::Own)) {
                    Err(crate::gate::OWN_WINDOW_ONLY.to_string())
                } else {
                    Ok(())
                }
            });
            // PLAN-ACCOUNT-DEVICES 10: a paired computer limited to chosen projects reaches only those.
            let limit = match &peer {
                // A pairing whose relay side is gone reaches nothing.
                Peer::Paired(pairing, relay) => match relay.upgrade() {
                    Some(r) => r.device_projects(pairing),
                    None => Some(Vec::new()),
                },
                Peer::Own | Peer::Account(_) => None,
            };
            let done = done.and_then(|_| match &limit {
                Some(allowed) => crate::pair_limits::allows(
                    cmd,
                    &msg["args"],
                    allowed,
                    &terminals.lock().unwrap_or_else(|e| e.into_inner()),
                    &|id| master.session_project(id),
                ),
                None => Ok(()),
            });
            let reply = match done.and_then(|_| {
                // PLAN-ACCOUNT-DEVICES 17: on a guarded machine a device's commands wait for the code; the guard's
                // own commands from a device or a paired computer are answered here, never as this machine's own.
                if let Some(answer) = master.guard_step(&peer, &guard_conn, cmd, &msg["args"]) {
                    answer
                } else if cmd == FORGET_PAIRING {
                    master.forget_pairing_for(&peer, &msg["args"])
                } else {
                    master.dispatch(cmd, &msg["args"], &stream, &terminals)
                }
            }) {
                Ok(v) if limit.is_some() => json!({"id": id, "ok": crate::pair_limits::filter(
                    cmd,
                    limit.as_deref().unwrap_or_default(),
                    v,
                )}),
                Ok(v) => json!({"id": id, "ok": v}),
                Err(e) => json!({"id": id, "err": e}),
            };
            send_line(&out, &reply);
        }));
        running.retain(|t| !t.is_finished());
    }
    // Commands still running finish first (agent sessions themselves go on in the background).
    for t in running {
        let _ = t.join();
    }
    if let Peer::Account(key) = &peer {
        master.guard.disconnected(key);
    }
    // The other side is gone: what this connection followed (the app's link, an Inbox, a run) hears so at once. A
    // socket whose peer closed can still take a first write on Windows, so a follower would seem to listen (M4c: the
    // tray's Open then started no app).
    *out.lock().unwrap_or_else(|e| e.into_inner()) = Box::new(Gone);
    for id in terminals.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        if let Some((key, id)) = server_cmds::forwarded(id) {
            master.close_forwarded(key, id);
        } else if crate::pipes::is_pipe(id) {
            master.pipes.stop(id);
        } else if let Some(turn) = master.terminals.orphan(id, holder_of(&terminals)) {
            // ST1 flow 25 c2: the shell goes on for a while; a window that comes back takes it over (term_attach).
            let (me, id, grace) = (
                Arc::downgrade(&master),
                id.clone(),
                master.terminals.grace(),
            );
            std::thread::spawn(move || {
                std::thread::sleep(grace);
                if let Some(m) = me.upgrade() {
                    m.terminals.end_orphan(&id, turn);
                }
            });
        }
    }
}

/// A connection's identity while it lasts (c2): the address of its own set of opened terminals.
fn holder_of(opened: &Mutex<HashSet<String>>) -> usize {
    opened as *const _ as usize
}

/// The writer of a connection that ended: every write fails.
struct Gone;

impl Write for Gone {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }
}

/// A master's default backups folder (a test build's has its own name, as in the desktop app).
fn backups_default() -> PathBuf {
    crate::backups::master_default_dir(crate::data_location::from_source())
}

/// Where the daily backups of a data folder go and the window storage they take along. On the desktop app's own
/// data (M4b) the app's: its backups folder and its WebView folder (settings and layout), so the app's Settings,
/// Backups lists and prunes the same ones as before. Elsewhere a master's own folder, with no window storage.
fn backup_place(dir: &Path, app_data: bool) -> (Option<PathBuf>, PathBuf) {
    if app_data {
        let from_source = crate::data_location::from_source();
        (
            crate::data_location::Defaults::real().webview_for(dir),
            crate::backups::default_dir(from_source),
        )
    } else {
        (None, backups_default())
    }
}

/// Where the background service notes its address and token (readable by its user only).
fn service_file(dir: &Path) -> PathBuf {
    dir.join("master.json")
}

#[cfg(unix)]
fn private(file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn private(_file: &Path) {}

/// Marks a restart under way (24z3 D3): a connection that finds no service then waits for the new one instead of
/// starting a second.
fn restart_mark(dir: &Path) -> PathBuf {
    dir.join("master-restarting")
}

/// Why this master was asked to end ("update", "quit", "restart"), read once by the next one (M5a).
fn stop_note_file(dir: &Path) -> PathBuf {
    dir.join("master-stopped-why")
}

/// The projects whose run only waited for the owner's answers when an update went in, read once by the next master.
fn waiting_runs_file(dir: &Path) -> PathBuf {
    dir.join("runs-waiting-for-answers.json")
}

/// The lock a running master holds on its data folder (s1).
fn lock_file(dir: &Path) -> PathBuf {
    dir.join("master.lock")
}

/// Takes the data folder's master lock; `None` when another master holds it.
fn take_lock(dir: &Path) -> Result<Option<std::fs::File>, String> {
    watch::take_lock_at(&lock_file(dir))
}

/// A watcher or a core holds this folder (M5b; it may still be starting and not yet have written its address).
fn held(dir: &Path) -> bool {
    watch::held(dir)
}

/// A restart mark younger than half a minute.
fn restarting(dir: &Path) -> bool {
    std::fs::metadata(restart_mark(dir))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(30))
}

impl Master {
    /// What this master does by itself once it runs (24z3 D4), with no window connected: starts its own start-up
    /// list, and keeps Claude Code current when its settings ask for that (20 seconds after start, then once a day;
    /// never while an agent is working). On the desktop app's own data (M4b) this master is This PC and does these
    /// jobs in the app's place; the app no longer runs them, so nothing runs twice.
    pub fn start_own(self: &Arc<Self>) {
        let settings = crate::settings::get_all(&self.db).unwrap_or_default();
        // M5b: started once without its start-up list after crashes at start (its watcher's safe fix).
        if watch::skip_startup() {
            eprintln!("Started without the start-up list (after crashes at start).");
        } else {
            self.startup
                .start_all(&crate::startup::items_from_settings(&settings));
        }
        // M5b: Jagnar cleans up after itself: test browser profiles left by a process that ended without its own
        // cleanup, and (This PC) the updater's folders of updates already installed.
        std::thread::spawn({
            let app_data = self.app_data;
            // tb1: test builds' kept files of removed projects, or unused for two weeks (only with a project list
            // that reads, so a broken database never looks like "no projects").
            let projects = crate::projects::list(&self.db)
                .ok()
                .map(|l| l.into_iter().map(|p| p.id).collect::<Vec<_>>());
            let dir = self.dir.clone();
            move || {
                crate::browser::sweep_profiles(false);
                if app_data {
                    crate::browser::sweep_updater_folders();
                }
                if let Some(ids) = projects {
                    crate::test_build::sweep(&dir, &ids, crate::test_build::KEEP_UNUSED);
                }
            }
        });
        self.offer_home_install();
        // Tasks and reminders (T1, T2): due ones are run by this master, window or not.
        self.start_task_timer();
        // Claude Code's current models, asked again when its version changed since the kept answer (plan steps and
        // the picker read the kept answer; nothing waits for this).
        if !cfg!(test) {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(5));
                crate::claude_models::refresh();
            });
        }
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            loop {
                let Some(m) = me.upgrade() else { return };
                crate::claude_update::auto_update(&m.db);
                drop(m);
                std::thread::sleep(Duration::from_secs(24 * 3600));
            }
        });
        // M8a: its own look for a newer Jagnar, two minutes after start, then every hour, with no window needed.
        if crate::master_update::checks_by_itself() {
            let me = Arc::downgrade(self);
            std::thread::spawn(move || {
                std::thread::sleep(crate::master_update::FIRST_CHECK);
                loop {
                    let Some(m) = me.upgrade() else { return };
                    let state = m.updates.check(m.app_data);
                    // O1-K: a newer knowledge release is looked for at the same time and taken by itself.
                    crate::knowledge_pack::check(&m.db, &*m.inbox_teller());
                    // M8c: "Download updates by themselves" on this master: it puts the update in itself, still
                    // waiting for running work. M8d: This PC's whole install closes Jagnar's windows, so while one is
                    // open its update is only downloaded and held ("Restart to update"); it goes in at a look with
                    // no window open.
                    if crate::master_update::auto_wanted(
                        &crate::settings::get_all(&m.db).unwrap_or_default(),
                        &state,
                    ) {
                        let hold = m.app_data && m.app_links.reach(&json!({"do": "wait"})) > 0;
                        if let Err(e) = m.update_install(hold) {
                            log(&format!("The update did not start by itself: {e}"));
                        }
                    }
                    drop(m);
                    std::thread::sleep(crate::master_update::CHECK_EVERY);
                }
            });
        }
        // Agent processes of chats idle for 10 minutes are closed (each holds a few hundred MB with its MCP servers);
        // the next message opens the session again with its whole history. Lost in M5a with the window's own core,
        // so a master kept every chat's agent until it quit.
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(60));
                let Some(m) = me.upgrade() else { return };
                let closed = m.agents.close_idle(&m.db, crate::agent::IDLE_CLOSE_SECS);
                if closed > 0 {
                    log(&format!("Closed {closed} idle agent process(es)."));
                }
                // PLAN-CHAT-EXIT step 2: a question card waiting ten minutes, or whose agent ended, is told once.
                m.tell_open_questions();
                drop(m);
            }
        });
        // The one-time tidy-up of chat lines kept before pictures were files (chat_compact): two minutes after start
        // (the window loads first), a small batch at a time with a pause between; then the database is vacuumed once
        // when no window, agent process or plan run is using this machine.
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(120));
            loop {
                let Some(m) = me.upgrade() else { return };
                let more = match crate::chat_compact::step(&m.db, crate::chat_compact::BATCH) {
                    Ok(more) => more,
                    Err(e) => {
                        log(&format!("Chat tidy-up stopped: {e}"));
                        return;
                    }
                };
                drop(m);
                std::thread::sleep(Duration::from_millis(if more { 300 } else { 0 }));
                if !more {
                    break;
                }
            }
            loop {
                let Some(m) = me.upgrade() else { return };
                let s = m.dir.as_path();
                if crate::chat_compact::state(s).vacuumed {
                    return;
                }
                let quiet = m.windows.load(std::sync::atomic::Ordering::SeqCst) == 0
                    && m.agents.count() == 0
                    && m.runs.active().is_empty();
                match crate::chat_compact::vacuum_if_due(&m.db, quiet) {
                    Ok(true) => log("Chat tidy-up: the database was vacuumed."),
                    Ok(false) => {}
                    Err(e) => {
                        log(&format!("Chat tidy-up: the vacuum failed: {e}"));
                        return;
                    }
                }
                drop(m);
                std::thread::sleep(Duration::from_secs(60));
            }
        });
        // The OmniRoute watch (24z3 D5): a minute after start, then every 30 minutes, with no window needed.
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            loop {
                let Some(m) = me.upgrade() else { return };
                m.omniroute_look();
                drop(m);
                std::thread::sleep(crate::omniroute::WATCH_EVERY);
            }
        });
        // The memory disk (24z3 D6): 90 seconds after start, then every 10 minutes, with this master's own disk and
        // passphrase, shown or not.
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(90));
            loop {
                let Some(m) = me.upgrade() else { return };
                crate::memory_disk::sync_due(&m.db, &m.dir);
                drop(m);
                std::thread::sleep(crate::memory_disk::SYNC_EVERY);
            }
        });
        // O1-M: synced memory through the account, 20 seconds after start, then every 30 seconds (one call each).
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            loop {
                let Some(m) = me.upgrade() else { return };
                m.memory_account_look();
                drop(m);
                std::thread::sleep(crate::memory_account::LOOK_EVERY);
            }
        });
        // Its own servers (migration M3b): the ones marked to connect at start-up, now and again while away. On the
        // app's own data too (M5c part 2): This PC's master holds This PC's server connections, window or not.
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                let Some(m) = me.upgrade() else { return };
                m.connect_away_servers();
                drop(m);
                std::thread::sleep(server_cmds::RECONNECT_EVERY);
            }
        });
    }

    /// Ends this master: its agent sessions, terminals, start-up commands and server connections end with it.
    pub fn end(&self) -> ! {
        self.end_because("")
    }

    /// Ends this master, keeping why for its runs to say after the next start (M5a: "Stopped by the update").
    pub fn end_because(&self, why: &str) -> ! {
        self.end_with(why, 0)
    }

    /// Ends this master with an exit code its watcher reads (M8d: [`watch::INSTALL_CODE`]).
    fn end_with(&self, why: &str, code: i32) -> ! {
        if runs::stop_note(why).is_some() {
            let _ = std::fs::write(stop_note_file(&self.dir), why);
        }
        self.agents.stop_all();
        self.terminals.kill_all();
        self.startup.stop_all();
        self.remotes.disconnect_all();
        let _ = std::fs::remove_file(service_file(&self.dir));
        // A clean end: no state note left to read as a crash or a shutdown (M5b), no browser profile left behind.
        let _ = std::fs::remove_file(watch::state_file(&self.dir));
        crate::browser::sweep_profiles(true);
        std::process::exit(code);
    }

    /// M4c, the tray's "Open Jagnar": a running app shows its window; with none, the app beside this master starts.
    pub fn open_app(&self) {
        self.open_app_at(None);
    }

    /// The Mac's allows now; a missing one puts (or keeps) an Inbox item that opens Settings, Mac permissions, and it
    /// goes once both are on. Only for the app's own master on a Mac (elsewhere: `{"mac": false}`).
    pub(crate) fn check_mac_permissions(&self) -> Value {
        let st = crate::mac_permissions::status();
        if !self.app_data || st["mac"] != true {
            return st;
        }
        match crate::mac_permissions::inbox_text(&st) {
            Some((title, text)) => {
                let item = crate::inbox::NewItem {
                    kind_of: "problem".into(),
                    kind: "mac".into(),
                    title,
                    text,
                    key: Some(crate::mac_permissions::INBOX_KEY.into()),
                    open: Some(json!({"label": "Open Mac permissions", "view": "mac"})),
                    form: None,
                    source: None,
                };
                if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item)
                    && new
                {
                    (self.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
                }
            }
            None => {
                if crate::inbox::resolve(&self.db, crate::mac_permissions::INBOX_KEY)
                    .unwrap_or(false)
                {
                    (self.inbox_teller())(&json!({"change": "remove", "item": null}));
                }
            }
        }
        st
    }

    /// O4: the voice settings (defaults filled in).
    fn voice_settings(&self) -> Value {
        crate::voice::settings_of(&crate::settings::get_all(&self.db).unwrap_or_default())
    }

    /// O4: the voice starts with Jagnar when it was left on (This PC only).
    /// A test build from the source tree does not start it by itself (owner 2026-12-03: a test window beside the
    /// installed Jagnar read questions aloud); turning it on by hand still works, and JAGNAR_TEST_VOICE=1 starts it.
    pub fn voice_start_if_on(&self) {
        let test_build =
            crate::data_location::from_source() && std::env::var_os("JAGNAR_TEST_VOICE").is_none();
        if self.app_data && !test_build && self.voice_settings()["on"] == true {
            self.voice_turn_on();
        }
    }

    fn voice_turn_on(&self) {
        // The core's own part of some helper events (V5, V7 of docs/PLAN-VOICE-CHECK.md).
        let me2 = self.me.get().cloned();
        self.voice.set_on_event(Arc::new(move |v: &Value| {
            if let Some(m) = me2.as_ref().and_then(|w| w.upgrade()) {
                m.voice_event(v);
            }
        }));
        let me = self.me.get().cloned();
        let open: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if let Some(m) = me.as_ref().and_then(|w| w.upgrade()) {
                m.open_app_at(None);
            }
        });
        self.voice.turn_on(&self.dir, self.voice_settings(), open);
    }

    /// The voice's devices and live watch (docs/PLAN-VOICE-CHECK.md): a microphone + speaker pair's own settings
    /// come in when that pair is in use (a pair never checked gets the check offered in the window); a watch issue
    /// that is Jagnar's own setting is fixed and told.
    fn voice_event(&self, v: &Value) {
        let now = self.voice_settings();
        let str_of = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["ev"].as_str().unwrap_or("") {
            "mic" => {
                let (mic, speaker) = (str_of("name"), str_of("speaker"));
                if let Some(n) = crate::voice::pair_settings(&now, &mic, &speaker) {
                    let _ = self.voice_save(n);
                } else if !crate::voice::pair_checked(&now, &mic, &speaker) {
                    self.voice
                        .tell(&json!({"ev": "check_offer", "mic": mic, "speaker": speaker}));
                }
            }
            "watch" => {
                let issue = str_of("issue");
                let strong = crate::voice::strong_noise_ready(&self.dir);
                if let Some((n, say)) = crate::voice::watch_fix(
                    &now,
                    &issue,
                    &str_of("mic"),
                    &str_of("speaker"),
                    strong,
                ) && self.voice_save(n).is_ok()
                {
                    self.voice
                        .tell(&json!({"ev": "watch_fixed", "issue": issue, "say": say}));
                }
            }
            _ => {}
        }
    }

    /// Keeps the voice settings and brings the running voice in line with them.
    /// Voice settings merged into the kept ones and saved; `tell`: the windows read them again (a change made
    /// elsewhere than Settings, Voice).
    fn voice_set_values(
        &self,
        vals: &serde_json::Map<String, Value>,
        tell: bool,
    ) -> Result<Value, String> {
        let mut now = self.voice_settings();
        for (k, v) in vals {
            now[k] = v.clone();
        }
        let st = self.voice_save(now)?;
        if tell {
            self.voice.tell(&json!({"ev": "settings"}));
        }
        Ok(st)
    }

    fn voice_save(&self, now: Value) -> Result<Value, String> {
        let mut keep = serde_json::Map::new();
        keep.insert(crate::voice::SETTINGS_KEY.into(), now.clone());
        crate::settings::set_many(&self.db, &keep)?;
        if now["on"] == true {
            self.voice.keep_running();
            // A model the settings need is not fetched yet (the extended listener for this language, the strong
            // noise cleaner): the voice stops, fetches it, and starts again.
            if self.voice.running() && !crate::voice::all_fetched(&self.dir, &now) {
                self.voice.stop();
                self.voice_turn_on();
            } else if self.voice.running() {
                let mut c = now.clone();
                c["cmd"] = json!("config");
                self.voice.send(&c)?;
            } else {
                self.voice_turn_on();
            }
        } else if self.voice.running() {
            self.voice.stop();
        }
        Ok(self.voice.status(&self.dir, &now))
    }

    /// O4: the voice_* commands (This PC's own Jagnar only). The web's (PLAN-SEARCH) are for the agents too, so a
    /// server answers them.
    fn voice_cmd(&self, cmd: &str, args: &Value, stream: Streams) -> Result<Value, String> {
        let web = cmd == "voice_search" || cmd.starts_with("web_");
        if !self.app_data && !web {
            return Err(
                "The voice is only on a desktop computer's own Jagnar, not on a server.".into(),
            );
        }
        match cmd {
            "voice_status" => Ok(self.voice.status(&self.dir, &self.voice_settings())),
            // PLAN-SELF 1: the talker's "About Jagnar" block (machines, features, settings), names only.
            "voice_self_brief" => Ok(json!({"text": self.self_brief()})),
            // PLAN-SELF 5: the chats' Jagnar tools for the voice (master_voice_self.rs); the two that change something
            // only after the window's spoken yes.
            "voice_machines" | "voice_machine_files" | "voice_machine_run" | "voice_help"
            | "voice_settings_get" | "voice_settings_check" | "voice_settings_set" => {
                self.voice_self(cmd, args)
            }
            "voice_follow" => {
                let name = s(args, "onEvent");
                if !name.is_empty() {
                    self.voice.follow(stream(&name), args.get("main").and_then(Value::as_bool).unwrap_or(false));
                }
                Ok(self.voice.status(&self.dir, &self.voice_settings()))
            }
            "voice_set" => {
                let empty = serde_json::Map::new();
                let vals = args.get("values").and_then(Value::as_object).unwrap_or(&empty);
                // PLAN-SELF 3: a chat changed a voice setting; the windows read the settings again to show it.
                self.voice_set_values(vals, s(args, "from") == "chat")
            }
            // "Look into it": a read-only agent answers about files and folders without the screen; its steps go to the
            // voice bar as it works, and the voice says the whole answer (owner 2026-12-06: no Inbox).
            "voice_look" => {
                let question = s(args, "question");
                let voice = self.voice.clone();
                let tell = move |t: &str| {
                    voice.tell(&json!({"ev": "look", "text": t}));
                };
                // Jagnar's memory first: the projects with their folders, and the memory notes.
                let from = crate::voice::LookFrom {
                    projects: crate::projects::list(&self.db)?
                        .into_iter()
                        .filter(|p| !p.missing)
                        .map(|p| format!("{}: {}", p.name, p.path))
                        .collect(),
                    notes: crate::memory::list(&self.db, None, false)?
                        .into_iter()
                        .filter(|e| e.kind != "skill")
                        .map(|e| if e.body.is_empty() { e.title } else { format!("{}: {}", e.title, e.body) })
                        .map(|l| l.replace('\n', " ").chars().take(300).collect())
                        .take(60)
                        .collect(),
                    places: crate::places::find(&self.db, &format!("{question} {}", s(args, "words")), 30)?
                        .into_iter()
                        .map(|p| p.path)
                        .collect(),
                };
                let (say, seen) = crate::voice::look_with_agent(
                    &self.dir,
                    &question,
                    &s(args, "words"),
                    &s(args, "language"),
                    &from,
                    &crate::voice::claude_model_asked(&s(args, "claudeModel"), &self.voice_settings()),
                    &tell,
                )?;
                // Bit by bit: every place the look touched goes into the index for the next look.
                let _ = crate::places::note(&self.db, &seen);
                Ok(json!({"say": say}))
            }
            // The voice check (docs/PLAN-VOICE-CHECK.md): a step, "advise" or "reset"; answers come as "check" events.
            "voice_check" => self
                .voice
                .send(&json!({"cmd": "check", "step": s(args, "step")}))
                .map(|()| Value::Null),
            // The system's microphone level, after the user said yes in the window: changeDb, or setDb (undo).
            "voice_mic_level" => {
                let mut c = json!({"cmd": "mic_level"});
                if let Some(x) = args.get("changeDb").and_then(Value::as_f64) {
                    c["change_db"] = json!(x);
                }
                if let Some(x) = args.get("setDb").and_then(Value::as_f64) {
                    c["set_db"] = json!(x);
                }
                self.voice.send(&c).map(|()| Value::Null)
            }
            // A finished check applied: its pair settings now and kept for the microphone + speaker pair.
            "voice_check_apply" => {
                let now = crate::voice::with_check(
                    &self.voice_settings(),
                    &s(args, "mic"),
                    &s(args, "speaker"),
                    args.get("values").unwrap_or(&Value::Null),
                    args.get("numbers").unwrap_or(&Value::Null),
                    &s(args, "when"),
                );
                self.voice_save(now)
            }
            "voice_listen" => self
                .voice
                .send(&json!({"cmd": "listen", "why": s(args, "why")}))
                .map(|()| Value::Null),
            // The chat's microphone, with the voice on or off.
            "voice_dictate" => {
                let me = self.me.get().cloned();
                let open: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    if let Some(m) = me.as_ref().and_then(|w| w.upgrade()) {
                        m.open_app_at(None);
                    }
                });
                self.voice.dictate(&self.dir, &self.voice_settings(), &s(args, "why"), open).map(|()| Value::Null)
            }
            "voice_speak" => {
                let text = if b(args, "raw") { s(args, "text") } else { crate::voice::speakable(&s(args, "text")) };
                self.voice
                    .send(&json!({"cmd": "speak", "id": s(args, "id"), "text": text, "then_listen": b(args, "thenListen"),
                        "tone": s(args, "tone")}))
                    .map(|()| Value::Null)
            }
            "voice_try" => self
                .voice
                .send(&json!({"cmd": "speak", "id": "try", "text": "Hello! This is how I sound. Say Hey Jagnar when you need me.", "then_listen": false}))
                .map(|()| Value::Null),
            "voice_stop" => self.voice.send(&json!({"cmd": "stop"})).map(|()| Value::Null),
            // Step 56: the chat's speaker where the window has no speech (Linux): the system's speech reads the parts;
            // the call ends when the reading does. Needs no sign-in and works with the voice off.
            "voice_read" => {
                let parts: Vec<String> = args["parts"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default();
                self.reader.read(&parts).map(|()| Value::Null)
            }
            "voice_read_stop" => {
                self.reader.stop();
                Ok(Value::Null)
            }
            // S5: what was said, matched by meaning on this computer; the helper answers with a "meaning" event the
            // window waits for (no model call when it is sure).
            "voice_meaning" => self
                .voice
                .send(&json!({"cmd": "meaning", "id": s(args, "id"), "text": s(args, "text"), "choices": args["choices"],
                    "min": args["min"], "gap": args["gap"]}))
                .map(|()| Value::Null),
            "voice_meaning_warm" => self
                .voice
                .send(&json!({"cmd": "meaning_warm", "choices": args["choices"]}))
                .map(|()| Value::Null),
            // The voice's answer from the paid agent when no free models are set up (the window asks).
            "voice_think" => to(crate::voice::think_with_agent(
                &self.dir,
                &s(args, "system"),
                &s(args, "prompt"),
                &crate::voice::claude_model_asked(&s(args, "claudeModel"), &self.voice_settings()),
            )),
            // S2: the voice was woken; its thinking session starts while the user talks.
            "voice_warm" => {
                // "local": the chosen Ollama model is loaded instead (who thinks: Settings, Voice).
                if s(args, "via") == "local" {
                    let (url, model) = (s(args, "url"), s(args, "model"));
                    std::thread::spawn(move || crate::voice_think::warm_local(&url, &model));
                } else if crate::voice_think::possible() {
                    let (dir, system) = (self.dir.clone(), s(args, "system"));
                    let model = crate::voice::claude_model_asked(&s(args, "claudeModel"), &self.voice_settings());
                    std::thread::spawn(move || crate::voice_think::warm_up(&dir, &system, &model));
                }
                Ok(Value::Null)
            }
            // A2: the voice's actions on this computer. Opening and finding are done at once; closing an app comes here
            // only after the user said yes to the window's question. Nothing is removed.
            "voice_pc" => {
                let target = s(args, "target");
                match s(args, "act").as_str() {
                    "open_url" => crate::voice_pc::open_url(&target).map(|u| json!({"done": u})),
                    "open_path" => crate::voice_pc::open_path(&target).map(|p| json!({"done": p})),
                    "open_app" => crate::voice_pc::open_app(&target).map(|a| json!({"done": a})),
                    "close_app" => crate::voice_pc::close_app(&target).map(|a| json!({"done": a})),
                    "find" => {
                        let mut roots = crate::voice_pc::user_folders();
                        roots.extend(
                            crate::projects::list(&self.db)
                                .unwrap_or_default()
                                .into_iter()
                                .map(|p| std::path::PathBuf::from(p.path)),
                        );
                        let found = crate::voice_pc::find(&target, &roots, 8);
                        Ok(json!({"found": found.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>()}))
                    }
                    other => Err(format!("The voice cannot do {other} on this computer.")),
                }
            }
            // V1 See: the screen(s) as pictures, the open windows and the parts of the front windows (Stage V,
            // docs/PLAN-TASKS.md). Optional maxSide, windowsDeep, maxElements (screen::Look).
            "voice_see" => crate::screen::run("see", args),
            // V2 Act: one act on the screen (screen_act::Act); closing a window comes only after the user's yes.
            "voice_act" => crate::screen::run("act", args),
            // A chat's sign_in act: a fresh look, then the saved value typed into the focused field of that site's page
            // (the checks of the voice's sign_in); only that it was typed comes back, never the value.
            "screen_sign_in" => {
                if s(args, "site").trim().is_empty() {
                    return Err("A sign_in needs the site it is for.".into());
                }
                let look = json!({"maxSide": 320, "windowsDeep": 1, "maxElements": 250});
                let seen: crate::screen::Seen = serde_json::from_value(crate::screen::run("see", &look)?)
                    .map_err(|e| format!("an unreadable look: {e}"))?;
                let act = json!({"act": "sign_in", "site": args["site"], "field": args["field"]});
                let text = crate::screen_loop::sign_in_text(&act, &seen, &crate::skills::login_value)?;
                crate::screen::run("act", &json!({"act": "type", "text": text}))?;
                Ok(json!({"typed": true}))
            }
            // Voice hands step 6: a chat's `fill card` (after its click). The master looks, checks the page and the
            // field, and types the saved card's field itself; only where it was typed comes back. The chat asked the
            // owner before the call (screen_act's own question).
            "screen_fill_card" => {
                let look = json!({"maxSide": 0, "windowsDeep": 1, "maxElements": 250});
                let seen: crate::screen::Seen = serde_json::from_value(crate::screen::run("see", &look)?)
                    .map_err(|e| format!("an unreadable look: {e}"))?;
                let field = s(args, "field");
                let site = crate::screen_loop::card_target(&seen, &field)?;
                let text = crate::skills::card_value(&s(args, "card"), &field)?;
                crate::screen::run("act", &json!({"act": "type", "text": text}))?;
                Ok(json!({"typed": true, "site": site}))
            }
            // Whether the voice may use windows run as administrator: {"on": true} asks Windows' admin question once.
            "voice_admin" => service::screen_admin(&self.dir, args.get("on").and_then(Value::as_bool)),
            // V3 Loop: a job on the screen ("goal", "language"; who reads the screen: "via" claude|local|online with
            // "model", "url", "endpoint"). Runs on its own thread; its steps come as {"ev":"do"} voice events.
            // Stage K: "skill" names a skill the owner taught (its steps go with the job; what it earned is not asked).
            "voice_do" => {
                let thinker = crate::screen_loop::Thinker::from_args(args)?;
                let skill = crate::skills::find(&self.db, &s(args, "skill"))?;
                // PLAN-VOICE-HANDS 8: "handoff" (the voice's own model reads the screen and a worker exists): the job
                // ends when it gets stuck, with "stuck" in its status, so the window hands it to the worker.
                self.screen_job(
                    &s(args, "goal"),
                    &s(args, "language"),
                    thinker,
                    skill,
                    b(args, "handoff"),
                    Box::new(|_| {}),
                )
            }
            // Live mode (docs/PLAN-LIVE-MODE.md): a Gemini Live session that hears the user, sees the screen and
            // acts through live_tools; optional "voice" and "model".
            "live_start" => {
                let (voice, dir, db) = (self.voice.clone(), self.dir.clone(), self.db.clone());
                let job: crate::live_mode::JobFn = Arc::new(move |goal, ended| {
                    let thinker = crate::screen_loop::Thinker::from_args(&json!({}))?;
                    screen_job_with(&voice, &dir, &db, goal, "", thinker, None, false, ended)
                });
                crate::live_mode::start(
                    crate::live_mode::Parts {
                        voice: self.voice.clone(),
                        url: crate::gemini_live::LIVE_URL.to_string(),
                        keys: crate::model_keys::keys("gemini"),
                        screen: Box::new(crate::screen::run),
                        shoot: Box::new(crate::gemini_live::screen_png),
                        job,
                        frame_every: crate::gemini_live::FRAME_EVERY,
                    },
                    &s(args, "voice"),
                    &s(args, "model"),
                )
            }
            "live_stop" => Ok(json!({"stopped": crate::live_mode::stop()})),
            "live_state" => Ok(crate::live_mode::state()),
            "live_pause" => Ok(crate::live_mode::pause(b(args, "on"))),
            "voice_do_stop" => Ok(json!({"stopped": crate::screen_loop::stop()})),
            "voice_do_answer" => Ok(json!({"taken": crate::screen_loop::answer(b(args, "yes"), args["me"].as_bool())})),
            // Voice hands step 6: the owner's words while a job waits for a one-time code go here, never to a model.
            // Words with no piece of a code in them ("no", "stop") come back as "words": the window reads them by
            // meaning as usual.
            "voice_do_code" => {
                let text = s(args, "text");
                match crate::screen_loop::give_code(&text) {
                    Ok(taken) => Ok(json!({"taken": taken})),
                    Err(_) if !crate::screen_loop::has_code_bits(&text) => {
                        Ok(json!({"taken": false, "words": true}))
                    }
                    Err(e) => Err(e),
                }
            }
            "voice_do_status" => Ok(crate::screen_loop::status()),
            "voice_do_last" => Ok(crate::screen_loop::last()),
            // PLAN-COMPRESS step 1: what the compression proxy's requests cost, summed over a time range (seconds; `to`
            // 0 = now), for one agent session or all.
            "compress_usage" => Ok(crate::compress_usage::sum(
                &crate::paths::data_dir(),
                args["from"].as_i64().unwrap_or(0),
                args["to"].as_i64().unwrap_or(0),
                &s(args, "session"),
            )),
            // S6, PLAN-SEARCH 1: a web search for the voice and the agents: the service and key the user chose
            // (Settings, Voice), else Jagnar's own search, which needs none.
            "voice_search" => {
                let service = crate::voice_search::Service::of(&self.voice_settings());
                // A place named for the weather: its weather is the whole answer; not known or no answer: a search.
                let weather = crate::web_weather::weather(&s(args, "weather")).ok().flatten();
                let whole = weather.is_some();
                let query = s(args, "query");
                let hits = match weather {
                    Some(w) => vec![w],
                    None => {
                        let news = b(args, "news");
                        crate::web_store::search(&self.db, &service.name, &query, news, || {
                            crate::voice_search::find(&service, &query, news)
                        })?
                    }
                };
                // PLAN-SEARCH 5: the short answer a free model writes from the first pages ("spoken": quick, for the
                // voice); none leaves the results as they are.
                let wanted = match args["answer"].as_str() {
                    Some("spoken") => Some(crate::web_answer::SPOKEN),
                    Some("written") => Some(crate::web_answer::WRITTEN),
                    _ => None,
                };
                let settings = crate::settings::get_all(&self.db).unwrap_or_default();
                let answer = wanted.filter(|_| !whole && !hits.is_empty()).and_then(|l| {
                    let models = crate::web_answer::free_models(&settings)?;
                    let pages = crate::web_read::read_found(&self.db, &hits, l.pages, l.reading);
                    let question = Some(s(args, "question")).filter(|q| !q.trim().is_empty()).unwrap_or(query);
                    crate::web_answer::answer(&question, &hits, &pages, crate::web_answer::ask_free(models, l.model))
                });
                let read = args["read"].as_u64().unwrap_or(0) as usize;
                let pages = crate::web_read::read_found(&self.db, &hits, read, crate::web_read::PAGES_LIMIT);
                Ok(json!({
                    "text": crate::voice_search::as_text(&hits),
                    "withAddresses": crate::voice_search::with_addresses(&hits),
                    "count": hits.len(),
                    "answer": answer.as_ref().map(|a| a.written()),
                    "answerSpoken": answer.as_ref().map(|a| a.spoken()),
                    "pages": pages
                        .iter()
                        .map(|f| {
                            json!({"url": f.page.url, "title": f.page.title, "text": crate::web_read::start(&f.page.text)})
                        })
                        .collect::<Vec<_>>(),
                }))
            }
            // PLAN-SEARCH 3: the text of a page of the public web, a portion at a time (`from`, in characters).
            "web_read" => {
                let url = crate::web_read::address(&s(args, "url"))?;
                let from = args["from"].as_u64().unwrap_or(0) as usize;
                let page = crate::web_store::page(&self.db, &url, from > 0, || {
                    crate::web_read::read(&url)
                })?;
                Ok(crate::web_read::portion(&page, from))
            }
            // PLAN-SEARCH 6: a research in the background; its report is saved in the project `dir`.
            "web_research_start" => {
                let settings = crate::settings::get_all(&self.db).unwrap_or_default();
                let models = crate::web_answer::free_models(&settings).ok_or(
                    "A research needs a free model: set one up in Settings, Models (Cloudflare or Nemotron cost nothing).",
                )?;
                let service = crate::voice_search::Service::of(&self.voice_settings());
                let (db, question) = (self.db.clone(), s(args, "question"));
                let asked = question.trim().to_string();
                self.research.start(&question, std::path::Path::new(&s(args, "dir")), move |say, stop| {
                    let search = |q: &str| {
                        crate::web_store::search(&db, &service.name, q, false, || {
                            crate::voice_search::find(&service, q, false)
                        })
                    };
                    let read = |hits: &[crate::voice_search::Hit]| {
                        crate::web_read::read_found(&db, hits, crate::web_research::PAGES, crate::web_read::PAGES_LIMIT)
                    };
                    let ask = crate::web_answer::ask_free(models.patient(), crate::web_research::MODEL);
                    let tools = crate::web_research::Tools { search: &search, read: &read, ask: &ask };
                    crate::web_research::research(&asked, &tools, say, stop)
                })
            }
            "web_research_status" => self.research.status(&s(args, "id")),
            "web_research_stop" => self.research.stop(&s(args, "id")),
            // PLAN-SEARCH 4: how much of the searches and pages is kept, and forgetting it (Settings, Voice).
            "web_store_info" => crate::web_store::info(&self.db),
            "web_store_clear" => {
                crate::web_store::clear(&self.db)?;
                crate::web_store::info(&self.db)
            }
            // PLAN-VOICE-HANDS 12: a picture from a prompt through the user's Cloudflare account, saved in the
            // project's pictures folder (chat agents through picture_make, the voice through "make a picture").
            "voice_picture" => {
                let url = crate::llm::cloudflare_saved_url(
                    &crate::settings::get_all(&self.db).unwrap_or_default(),
                );
                let key = crate::model_keys::get("cloudflare").unwrap_or_default();
                if url.is_empty() || key.trim().is_empty() {
                    return Err(crate::pictures::make(&url, "", "x", "").unwrap_err());
                }
                let dir = s(args, "dir");
                if dir.trim().is_empty() || !std::path::Path::new(&dir).is_dir() {
                    return Err("Open a project first: the picture is saved in its pictures folder.".into());
                }
                let prompt = s(args, "prompt");
                let (bytes, secs) = crate::pictures::make(&url, &key, &prompt, &s(args, "model"))?;
                let path = crate::pictures::save(std::path::Path::new(&dir), &prompt, &bytes)?;
                Ok(json!({"path": path.to_string_lossy(), "secs": secs}))
            }
            // Who can think for the voice here, and what Jagnar suggests (from the graphics card's memory).
            "voice_thinkers" => {
                let claude = crate::voice_think::possible();
                let models = crate::voice_think::local_models(&s(args, "url"));
                let m = crate::machine::detect();
                let card = m.gpu.as_ref().map(|g| g.vram_gb).unwrap_or(0.0);
                // A free talker is ready when one of their keys is kept (Nemotron free, Gemini free, Workers AI).
                let free_ready = ["nvidia", "gemini", "cloudflare"]
                    .iter()
                    .any(|k| crate::model_keys::has(k));
                let (kind, model, why) = crate::voice_think::suggest(claude, free_ready, &models, card);
                let search = self.voice_settings()["search"].as_str().unwrap_or("").to_string();
                let search_key = !search.is_empty() && crate::model_keys::has(&search);
                Ok(json!({
                    "claude": claude,
                    "models": models,
                    "cardGb": card,
                    "ramGb": m.ram_gb,
                    // PLAN-VOICE-HANDS 7: Nemotron 4B on this computer is offered with 5 GB+ free; Nemotron free
                    // needs the user's NVIDIA key.
                    "freeRamGb": crate::machine::room().map(|r| r.free_ram_gb).unwrap_or(0.0),
                    "nvidiaKey": crate::model_keys::has("nvidia"),
                    // Gemini free (Google AI Studio) talks too when its key is kept (owner 2026-12-21).
                    "geminiKey": crate::model_keys::has("gemini"),
                    // The chosen web search service has its key (none: the voice offers the browser instead).
                    "searchKey": search_key,
                    // PLAN-VOICE-HANDS 11: the Workers AI address (it carries the account ID) when a token is kept.
                    "cloudflareUrl": if crate::model_keys::has("cloudflare") {
                        crate::llm::cloudflare_saved_url(
                            &crate::settings::get_all(&self.db).unwrap_or_default(),
                        )
                    } else {
                        String::new()
                    },
                    "suggest": {"kind": kind, "model": model, "why": why},
                }))
            }
            // S2/S3: the answer from the warm session (or the local model with "via":"local"), its "say" spoken
            // sentence by sentence while it is written. Gives {raw, spoken}; without a thinker here an error, and the
            // window asks its free models instead.
            "voice_answer" => {
                let local = s(args, "via") == "local";
                // PLAN-VOICE-HANDS 11 (owner 2026-12-21): Nemotron and Cloudflare speak while they write too; their
                // setup comes with the call and their keys are added here.
                let setup = (s(args, "via") == "setup").then(|| s(args, "setup"));
                if !local && setup.is_none() && !crate::voice_think::possible() {
                    return Err("no warm thinker here".into());
                }
                let (id, then_listen) = (s(args, "id"), b(args, "thenListen"));
                let mut said = 0usize;
                let mut started = false;
                let started_at = std::time::Instant::now();
                let mut first_words_ms = 0u128;
                let (system, prompt) = (s(args, "system"), s(args, "prompt"));
                let reply_first = setup.is_some();
                // PLAN-VOICE-HANDS 20: a model's short strength check is never spoken.
                let quiet = b(args, "quiet");
                let mut speak_so_far = |text: &str| {
                    if quiet {
                        return;
                    }
                    let found = if reply_first {
                        crate::voice_think::say_so_far_reply_first(text)
                    } else {
                        crate::voice_think::say_so_far(text)
                    };
                    let Some((say, done)) = found else { return };
                    let end = if done { say.len() } else { crate::voice_think::sentences_end(&say) };
                    if end <= said {
                        return;
                    }
                    let part = crate::voice_think::plain(&say[said..end]);
                    said = end;
                    let cmd = if started {
                        json!({"cmd": "more", "id": id, "text": part, "last": done})
                    } else {
                        first_words_ms = started_at.elapsed().as_millis();
                        // M3: the tone is written before "say", so it is known by the first sentence; the "more"
                        // parts keep it (the helper's Speaking carries it).
                        json!({"cmd": "speak", "id": id, "text": part, "then_listen": then_listen, "more": !done,
                            "tone": crate::voice_think::tone_so_far(text)})
                    };
                    started = self.voice.send(&cmd).is_ok() || started;
                };
                let raw = if let Some(setup) = &setup {
                    let setup = crate::brain::with_keys(setup, crate::model_keys::get)?;
                    let setup: crate::brain::Setup =
                        serde_json::from_str(&setup).map_err(|e| e.to_string())?;
                    crate::brain::decide_streamed(&setup, &system, &prompt, &mut speak_so_far).map(|(_, text)| text)
                } else if local {
                    crate::voice_think::answer_local(&s(args, "url"), &s(args, "model"), &system, &prompt, &mut speak_so_far)
                } else {
                    let model = crate::voice::claude_model_asked(&s(args, "claudeModel"), &self.voice_settings());
                    crate::voice_think::answer(&self.dir, &system, &model, &prompt, &mut speak_so_far)
                }?;
                if started {
                    // The last words, in case the answer's end was never seen as complete.
                    let _ = self.voice.send(&json!({"cmd": "more", "id": id, "text": "", "last": true}));
                }
                Ok(json!({"raw": raw, "spoken": started, "firstWordsMs": first_words_ms, "totalMs": started_at.elapsed().as_millis()}))
            }
            "voice_mute" => self.voice.set_muted(b(args, "on")).map(|()| Value::Null),
            // Test builds only (JAGNAR_TEST_VOICE): words as if the voice helper heard them, so a talk can be driven
            // without a microphone.
            "voice_test_heard" if std::env::var_os("JAGNAR_TEST_VOICE").is_some() => {
                self.voice.tell(&json!({"ev": "heard", "text": s(args, "text")}));
                Ok(Value::Null)
            }
            // Test builds only (JAGNAR_TEST_VOICE), PLAN-LIVE-MODE 12: which Gemini Live models answer this screen in
            // text, with this computer's Gemini keys (they never leave the core; the answer names models only).
            "voice_live_text_check" if std::env::var_os("JAGNAR_TEST_VOICE").is_some() => {
                let keys = crate::model_keys::keys("gemini");
                // "picture": "known" sends a picture whose content is known, so the answers can be checked.
                let png = if s(args, "picture") == "known" {
                    crate::gemini_live::known_picture()
                } else {
                    crate::gemini_live::screen_png()?
                };
                let jpeg = crate::gemini_live::png_to_jpeg(&png, crate::gemini_live::FRAME_SIDE)?;
                let q = s(args, "question");
                let q = if q.is_empty() {
                    "What is on this screen? Name the app in front and one line of text you can read.".to_string()
                } else {
                    q
                };
                to(crate::gemini_live::text_check(keys, &jpeg, &q))
            }
            // The voice's log (owner 2026-12-04): part of the user's memory on this machine; never leaves it.
            "voice_log_add" => {
                let st = self.voice_settings();
                if !crate::voice_log::is_on(&st) {
                    return Ok(json!({"kept": false}));
                }
                let turn: crate::voice_log::Turn =
                    serde_json::from_value(args["turn"].clone()).map_err(|e| e.to_string())?;
                crate::voice_log::add(&self.dir, &turn, crate::voice_log::days_kept(&st))?;
                Ok(json!({"kept": true}))
            }
            "voice_log_find" => {
                let since = args["since"].as_i64();
                let limit = args["limit"].as_u64().unwrap_or(20).min(200) as usize;
                to(Ok(crate::voice_log::find(&self.dir, &s(args, "query"), since, limit)))
            }
            "voice_log_clear" => crate::voice_log::clear(&self.dir).map(|()| Value::Null),
            // What the learning reads (enough new turns, else none) and what About me has already.
            "voice_log_to_learn" => {
                let turns = crate::voice_log::to_learn(&self.dir);
                if turns.is_empty() || !crate::voice_log::is_on(&self.voice_settings()) {
                    return Ok(Value::Null);
                }
                let known: Vec<String> = crate::memory::list(&self.db, None, true)?
                    .into_iter()
                    .filter(|e| e.part() == "me")
                    .map(|e| e.title)
                    .collect();
                let settings = self.voice_settings();
                Ok(json!({
                    "lines": crate::voice_log::lines(&turns),
                    "last": turns.last().map(|t| t.t).unwrap_or(0),
                    "known": known,
                    // Misheard words are looked for only when the user turned that on (Settings, Voice).
                    "misheard": crate::voice_log::learns_misheard(&settings),
                    "knownMisheard": settings["misheard"],
                }))
            }
            // The learning's findings: suggestions in About me (the user keeps or deletes them in Memory).
            "voice_log_learned" => {
                let mut added = 0;
                for (title, body) in crate::voice_log::parse_learned(&s(args, "raw")) {
                    if crate::memory::suggest_about_me(&self.db, &title, &body)?.is_some() {
                        added += 1;
                    }
                }
                // Misheard words: kept (the user sees and deletes them in Settings, Voice) only while that is on.
                let mut settings = self.voice_settings();
                let mut misheard = 0;
                if crate::voice_log::learns_misheard(&settings) {
                    let pairs = crate::voice_log::parse_misheard(&s(args, "raw"));
                    if !pairs.is_empty() {
                        let (list, new) = crate::voice_log::merge_misheard(&settings["misheard"], &pairs);
                        settings["misheard"] = list;
                        let mut keep = serde_json::Map::new();
                        keep.insert(crate::voice::SETTINGS_KEY.into(), settings);
                        crate::settings::set_many(&self.db, &keep)?;
                        misheard = new;
                    }
                }
                crate::voice_log::mark_learned(&self.dir, args["last"].as_i64().unwrap_or_else(crate::store::now))?;
                Ok(json!({"added": added, "misheard": misheard}))
            }
            // The voice's thin layer (PLAN-VOICE-HANDS 22, owner 2026-12-22): About me summarised (the raw lines,
            // trimmed, until a summary is made) and the regular things, in place of 40 raw About me lines a turn.
            "voice_thin" => crate::voice_thin::state(
                &self.dir,
                &self.db,
                crate::tasks::now_ms(),
                &jiff::tz::TimeZone::system(),
            ),
            // The About me lines a summary is to be made from, with their fingerprint (made in the window, in the
            // background, never during a turn).
            "voice_about_me" => {
                let lines = crate::voice_thin::about_lines(&crate::memory::list(&self.db, None, false)?);
                Ok(json!({"fp": crate::voice_thin::fingerprint(&lines), "lines": lines}))
            }
            "voice_about_me_summary" => {
                let kept = crate::voice_thin::save_summary(&self.dir, &s(args, "summary"), &s(args, "fp"))?;
                Ok(json!({"summary": kept}))
            }
            // A project, plan, task, reminder or note named by the voice, matched in code by how it sounds, with the
            // user's earlier answers first (PLAN-VOICE-HANDS 23, owner 2026-12-22: alike names are asked, never guessed).
            "voice_find" => to(crate::voice_find::find(
                &self.db,
                &self.voice_settings(),
                &s(args, "name"),
                &s(args, "kind"),
            )),
            // The projects, tasks and reminders named word for word in what the user said: a talk that named one
            // without a lookup has the judge look it up (PLAN-VOICE-HANDS 27).
            "voice_named" => to(crate::voice_find::named(&self.db, &s(args, "heard"))),
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }

    /// Starts a job on the screen (V3) with the voice's mouth and the windows' events; a skill's done run is counted
    /// (Stage K). `ended` also gets the job's last status (task reports).
    pub(crate) fn screen_job(
        &self,
        goal: &str,
        language: &str,
        thinker: crate::screen_loop::Thinker,
        skill: Option<crate::skills::Skill>,
        handoff: bool,
        ended: Box<dyn Fn(&Value) + Send + Sync>,
    ) -> Result<Value, String> {
        screen_job_with(
            &self.voice,
            &self.dir,
            &self.db,
            goal,
            language,
            thinker,
            skill,
            handoff,
            ended,
        )
    }

    /// Opens Jagnar; started for a notification's item (M5a), it opens its Inbox there.
    pub fn open_app_at(&self, item: Option<String>) {
        if self.app_links.reach(&json!({"do": "show"})) > 0 {
            bring_app_forward();
            return;
        }
        start_app(item);
    }

    /// M4c, the tray's "Quit Jagnar": the app's windows close first, as when closed by hand, then this master ends.
    /// A window still open after 20 seconds (its closing was cancelled) keeps everything running.
    pub fn quit_all(&self) {
        // M5a: work going on here stops with it; said first, and nothing stops without a yes.
        let (agents, runs) = self.work();
        // s2: one thing is "it", more are "they".
        let they = if agents.max(0) as usize + runs == 1 {
            "It"
        } else {
            "They"
        };
        // s10 (owner, 2026-11-25): with plan runs going, "Go on next time" quits too, and the runs start again by
        // themselves at the next start (resume_cut_off).
        let mut why = "quit";
        if let Some(what) = work_text((agents, runs)) {
            let text = if runs > 0 {
                format!(
                    "Quitting Jagnar stops {what} on this computer.\n\nGo on next time: the plan {} by itself when \
                     Jagnar starts again. Quit: {} for you to choose Resume.",
                    if runs == 1 {
                        "run goes on"
                    } else {
                        "runs go on"
                    },
                    if runs == 1 { "it waits" } else { "they wait" },
                )
            } else {
                format!(
                    "Quitting Jagnar stops {what} on this computer. {they} can be resumed afterwards.\n\nQuit anyway?"
                )
            };
            match self.ask_quit(&text, runs > 0) {
                quit_question::QuitChoice::Keep => return,
                quit_question::QuitChoice::Quit => {}
                quit_question::QuitChoice::Later => why = "quit-later",
            }
        }
        if self.app_links.reach(&json!({"do": "quit"})) > 0 {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                std::thread::sleep(Duration::from_millis(300));
                if self.app_links.reach(&json!({"do": "wait"})) == 0 {
                    break;
                }
                if Instant::now() >= deadline {
                    return;
                }
            }
        }
        self.end_because(why)
    }

    /// Looks at this master's OmniRoute once; its Inbox changes go to the connections that follow the Inbox.
    fn omniroute_look(&self) -> Option<Vec<crate::omniroute::Connection>> {
        let tell = self.inbox_teller();
        crate::omniroute::look(&self.db, &move |event: &str, value: Value| {
            if event == "jagnar-inbox" {
                tell(&value);
            }
        })
    }

    /// PLAN-ACCOUNT-DEVICES 17: the guard's part in a command from `peer`. Some(answer) when the guard answers it (its
    /// own commands from another device or a paired computer, or "code needed" before a device's code); None lets the
    /// command run. The machine's own connections are never held.
    pub(crate) fn guard_step(
        &self,
        peer: &Peer,
        conn: &crate::guard::Conn,
        cmd: &str,
        args: &Value,
    ) -> Option<Result<Value, String>> {
        use crate::guard::{CODE_CMD, SET_CMD, STATUS_CMD, Who};
        let key = match peer {
            Peer::Own => return None,
            Peer::Account(k) => Some(k.as_str()),
            Peer::Paired(..) => None,
        };
        let g = &self.guard;
        let site = || self.guard_site();
        match (cmd, key) {
            (STATUS_CMD, _) => Some(Ok(g.setting().to_json())),
            (SET_CMD, Some(_)) => Some(g.with_site(site, |s| g.set(Who::Device, args, s))),
            (SET_CMD, None) => Some(g.with_site(site, |s| g.set(Who::Paired, args, s))),
            (CODE_CMD, Some(k)) => Some(g.with_site(site, |s| g.submit(k, conn, args, s))),
            (CODE_CMD, None) => Some(Ok(json!({"open": true}))),
            (_, Some(k)) => g.admit(k, conn).err().map(Err),
            (_, None) => None,
        }
    }

    /// The guard's jagnar.com: this machine's own sign-in there.
    fn guard_site(&self) -> crate::guard::SiteChecker<'_> {
        let (site, client) = crate::account::home();
        crate::guard::SiteChecker {
            accounts: &self.accounts,
            site,
            client,
        }
    }

    /// O1-D: tells the account site who this machine is (name, system, version). Signed in elsewhere or not at all:
    /// nothing is sent. Signed out on the website (or from another device): the sign-in is forgotten and the Inbox
    /// says so once.
    /// Lost phones: a phone removed from the account on jagnar.com loses its pairings here too (its sessions end at
    /// once). Asks the site only when this master is signed in and a pairing carries an account id. Gives the names
    /// of the devices removed.
    pub fn check_lost_devices(&self) -> Result<Vec<String>, String> {
        if !self.relay.has_account_devices() {
            return Ok(Vec::new());
        }
        let (site, client) = crate::account::home();
        if self.accounts.kept_via(&site).is_empty() {
            return Ok(Vec::new());
        }
        let removed = self.accounts.removed_devices(&site, &client)?;
        Ok(self.relay.remove_lost(&removed))
    }

    pub fn report_device(&self) -> Result<(), String> {
        let (site, client) = crate::account::home();
        if self.accounts.kept_via(&site).is_empty() {
            return Ok(());
        }
        let info = proven_report(
            &self.accounts,
            &site,
            &client,
            &self.dir,
            crate::account::DeviceInfo::this_device(&self.machine_id),
        );
        match self.accounts.device_report(&site, &client, &info) {
            Ok(_) => {
                // Signed in again: an old "signed out" line has had its say.
                if crate::inbox::resolve(&self.db, "account-signed-out").unwrap_or(false) {
                    (self.inbox_teller())(&json!({"change": "remove", "item": null}));
                }
                Ok(())
            }
            Err(e) if crate::account::is_signed_out_by_site(&e) => {
                self.tell_signed_out(&site);
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    /// O1-D: one Inbox line that this machine was signed out of its Jagnar account by the site.
    /// PLAN-CHAT-EXIT step 2: chats' question cards waiting ten minutes, or whose agent ended, each become one Inbox
    /// item (the phone is woken with it).
    fn tell_open_questions(&self) {
        for q in self.agents.questions_to_tell(crate::store::now()) {
            let chat = agent::get(&self.db, &q.session_id)
                .map(|s| s.title)
                .unwrap_or_default();
            let item = crate::agent_exit::question_item(&q, &chat);
            if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
                (self.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
            }
        }
    }

    /// A chat's question card was answered: its Inbox item goes.
    fn question_answered(&self, request_id: &str) {
        if crate::inbox::resolve(&self.db, &crate::agent_exit::question_key(request_id))
            .unwrap_or(false)
        {
            (self.inbox_teller())(&json!({"change": "remove", "item": null}));
        }
    }

    fn tell_signed_out(&self, site: &str) {
        let host = site
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        let item = crate::inbox::NewItem {
            kind_of: "info".into(),
            kind: "account".into(),
            title: format!("Signed out from {host}"),
            text: format!(
                "This machine was signed out of its Jagnar account, on {host} or from another device. Sign in again under Settings, Account to use it here."
            ),
            key: Some("account-signed-out".into()),
            open: None,
            form: None,
            source: None,
        };
        if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
            (self.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
        }
    }

    /// O1-M: whether this machine's memory disk is its Jagnar account.
    pub(crate) fn memory_on_account(&self) -> bool {
        crate::memory_account::is_on(&crate::settings::get_all(&self.db).unwrap_or_default())
    }

    /// PLAN-ACCOUNT-DEVICES 4: runs `f` with this machine's account devices, device key and Inbox. None when it is not
    /// signed in or has no device key.
    pub(crate) fn with_device_trust<R>(
        &self,
        f: impl FnOnce(&crate::device_trust::Ctx) -> R,
    ) -> Option<R> {
        let (site, client) = crate::account::home();
        if self.accounts.kept_via(&site).is_empty() {
            return None;
        }
        let keys = crate::device_keys::this_device().ok()?;
        let live = DeviceSite {
            accounts: &self.accounts,
            site,
            client,
            last: Default::default(),
        };
        let teller = self.inbox_teller();
        let tell = move |v: &Value| teller(v);
        let out = f(&crate::device_trust::Ctx {
            db: &self.db,
            dir: &self.dir,
            site: &live,
            keys: &keys,
            tell: &tell,
        });
        // PLAN-ACCOUNT-DEVICES 5: the list the trust check read (after it wrote what it trusts) is your devices' list.
        if let Some(v) = live.last.take() {
            let trust = crate::device_trust::Trust::read(&self.dir);
            let servers = crate::servers::list(&self.db).unwrap_or_default();
            let list = crate::account_list::build(&v, &trust, &servers, crate::store::now());
            // PLAN-ACCOUNT-DEVICES 9: device-key entries of devices no longer yours leave the server list.
            self.drop_leftover_account_entries(&list);
            self.keep_account_list(list);
        }
        Some(out)
    }

    /// PLAN-ACCOUNT-DEVICES 4: one look at the account's devices (approve itself when first, cards for new ones).
    /// Not signed in (or no device key): your devices' list is empty.
    /// PLAN-ACCOUNT-DEVICES 11: a device that left the account's list (signed out) is cut off here; signed out itself
    /// (the site refused this device's sign-in), this device says so, forgets the account's trust and drops all its
    /// account links.
    pub fn check_account_devices(&self) -> Result<(), String> {
        *self
            .account_looked
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        let done = match self.with_device_trust(|c| crate::device_trust::check(c).map(|_| ())) {
            Some(Ok(())) => {
                self.cut_account_links(true);
                // PLAN-ACCOUNT-DEVICES 9: pairings with devices that are yours now move over to device-key links.
                self.move_pairings_over();
                Ok(())
            }
            Some(Err(e)) if crate::account::is_signed_out_by_site(&e) => {
                crate::device_trust::forget_account(&self.dir);
                self.cut_account_links(false);
                self.keep_account_list(Vec::new());
                self.drop_leftover_account_entries(&[]);
                self.tell_signed_out(&crate::account::home().0);
                Err(e)
            }
            Some(Err(e)) => Err(e),
            None => {
                self.cut_account_links(false);
                self.keep_account_list(Vec::new());
                // Signed out (not a device key that could not be read just now): no device-key entry can open.
                if self.accounts.kept_via(&crate::account::home().0).is_empty() {
                    // PLAN-ACCOUNT-DEVICES 15: the account's trust goes as on a sign-out by the site, so the home and
                    // direct listeners (kept while signed in, remote access off or on) answer none of its devices.
                    crate::device_trust::forget_account(&self.dir);
                    self.drop_leftover_account_entries(&[]);
                }
                Ok(())
            }
        };
        // PLAN-ACCOUNT-DEVICES 6: once signed in, the relay learns this device's key (the account's devices find it).
        // PLAN-ACCOUNT-DEVICES 15: signed in = linked for the account's devices even with remote access off; signed
        // out with it off = the link ends.
        if let Some(me) = self.me.get().and_then(|w| w.upgrade()) {
            self.relay.follow_account(me);
        }
        self.relay.announce_device();
        done
    }

    /// PLAN-ACCOUNT-DEVICES 13: before a device of the account gets a link here: a look at the account's list when the
    /// last one is older than the quick check, waited for up to ACCOUNT_LOOK_WAIT (a site that is slow or cannot be
    /// reached holds no home link up; the look still ends and cuts the link if the device was signed out). So a
    /// device signed out while no link was open is refused at once instead of served until the next five-minute look.
    pub(crate) fn fresh_account_look(&self) {
        {
            let mut last = self
                .account_looked
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !account_look_due(*last, Instant::now()) {
                return;
            }
            *last = Some(Instant::now());
        }
        let Some(me) = self.me.get().and_then(|w| w.upgrade()) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = me.check_account_devices();
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(ACCOUNT_LOOK_WAIT);
    }

    /// PLAN-ACCOUNT-DEVICES 11: ends the links with this account's devices that may no longer be open: every one when
    /// this device is not signed in (or not on the account's list), else those whose device left the list.
    pub(crate) fn cut_account_links(&self, signed_in: bool) {
        let trust = crate::device_trust::Trust::read(&self.dir);
        let on_list = signed_in && !trust.uid.is_empty() && trust.listed.contains(&trust.me);
        let cut = self
            .relay
            .cut_account_links(&|k| on_list && trust.peer(k).is_some());
        if !cut.is_empty() {
            eprintln!("Account links closed (signed out): {}", cut.len());
        }
    }

    /// PLAN-ACCOUNT-DEVICES 5: keeps your devices' list; a change is told to the windows on `remote_watch`.
    fn keep_account_list(&self, list: Vec<crate::account_list::Device>) {
        let mut kept = self.account_list.lock().unwrap_or_else(|e| e.into_inner());
        if kept.list.as_ref() == Some(&list) {
            return;
        }
        let v = json!({ "accountDevices": list });
        kept.list = Some(list);
        drop(kept);
        self.remote_watchers.send(&v);
    }

    /// PLAN-ACCOUNT-DEVICES 5: your devices as last seen (This PC first). Before the first look (a minute after start)
    /// one look is started now and the list comes on `remote_watch`.
    fn account_list(&self) -> Vec<crate::account_list::Device> {
        let mut kept = self.account_list.lock().unwrap_or_else(|e| e.into_inner());
        if kept.list.is_none() && !kept.asked {
            kept.asked = true;
            if let Some(me) = self.me.get().and_then(|w| w.upgrade()) {
                std::thread::spawn(move || {
                    let _ = me.check_account_devices();
                });
            }
        }
        kept.list.clone().unwrap_or_default()
    }

    /// PLAN-ACCOUNT-DEVICES 5: opens one of your devices: answers the id of the server entry that reaches it.
    /// An existing pairing with it is used as it is; otherwise an entry that reaches it by its device keys through the
    /// relay (step 6) is kept first, and the windows hear the list again with that entry as the device's server.
    pub fn open_account_device(&self, id: &str) -> Result<String, String> {
        let list = self.account_list();
        let servers = crate::servers::list(&self.db)?;
        match crate::account_list::open(&list, &servers, id)? {
            crate::account_list::Opened::Server(server) => Ok(server),
            crate::account_list::Opened::New(entry) => {
                crate::servers::save(&self.db, &entry)?;
                let servers = crate::servers::list(&self.db)?;
                self.keep_account_list(crate::account_list::with_servers(list, &servers));
                Ok(entry["id"].as_str().unwrap_or_default().to_string())
            }
        }
    }

    /// O1-M: runs `f` with this machine's account, memory key store and Inbox.
    pub(crate) fn with_memory_account<R>(
        &self,
        f: impl FnOnce(&crate::memory_account::Ctx) -> R,
    ) -> R {
        let (site, client) = crate::account::home();
        let live = crate::memory_account::Live {
            accounts: &self.accounts,
            site,
            client,
        };
        let keys = crate::memory_key::KeyStore::here(&self.dir, &self.machine_id, self.app_data);
        let teller = self.inbox_teller();
        let tell = move |v: &Value| teller(v);
        f(&crate::memory_account::Ctx {
            db: &self.db,
            dir: &self.dir,
            site: &live,
            keys: &keys,
            tell: &tell,
        })
    }

    /// O1-M: one look at the account's synced memory, when it is chosen and this machine is signed in.
    fn memory_account_look(&self) {
        let (site, _) = crate::account::home();
        if self.memory_on_account() && !self.accounts.kept_via(&site).is_empty() {
            let st = self.with_memory_account(crate::memory_account::look);
            if st.state == "signed-out" {
                self.tell_signed_out(&site);
            }
        }
    }

    /// What works on this master now: agent sessions working, and plan runs going (M5a: said before it all stops).
    pub fn work(&self) -> (i64, usize) {
        (agent::working_count(&self.db), self.runs.active().len())
    }

    /// Tells a change of this master's Inbox (made by its own work) to the connections that follow it; on This PC
    /// with no window following, a new item is told on the desktop by the master itself (M5a).
    pub(crate) fn inbox_teller(&self) -> Arc<dyn Fn(&Value) + Send + Sync> {
        let watchers = self.inbox_watchers.clone();
        let me = self.me.get().cloned();
        Arc::new(move |change: &Value| {
            watchers.send(change);
            if let Some(m) = me.as_ref().and_then(std::sync::Weak::upgrade) {
                m.push_to_phones(change);
                #[cfg(feature = "desktop")]
                m.tell_when_alone(change);
            }
        })
    }

    /// Mobile step 11: a new Inbox item wakes the paired phones that gave a push token (by this master's
    /// Notifications settings, as the desktop is told). The push says nothing of the item; the phone fetches it.
    fn push_to_phones(&self, change: &Value) {
        let Some(item) = new_inbox_item(change) else {
            return;
        };
        let s: crate::notify::NotifySettings = crate::settings::get_all(&self.db)
            .ok()
            .and_then(|all| all.get("notifications").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        if push_wanted(&s, &item, crate::notify::local_minute()) {
            self.relay.push(&item.id);
        }
    }

    /// A new Inbox item while no window follows This PC's master: told on the desktop by This PC's Notifications
    /// settings, once; a click opens Jagnar at it. With a window following, the app tells it (desktop.rs).
    #[cfg(feature = "desktop")]
    fn tell_when_alone(self: &Arc<Self>, change: &Value) {
        if !self.app_data || change["change"] != "add" || change["new"] != true {
            return;
        }
        let Ok(item) = serde_json::from_value::<crate::inbox::InboxItem>(change["item"].clone())
        else {
            return;
        };
        if self.app_links.reach(&json!({"do": "wait"})) > 0 {
            return;
        }
        let s: crate::notify::NotifySettings = crate::settings::get_all(&self.db)
            .ok()
            .and_then(|all| all.get("notifications").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        if !crate::notify::wanted(&s, &item)
            || crate::notify::held_quiet(&s, &item, crate::notify::local_minute())
        {
            return;
        }
        for one in crate::notify::compose(std::slice::from_ref(&item), false) {
            let me = Arc::downgrade(self);
            let shown =
                crate::master_notify::show(&one, !crate::data_location::from_source(), move |id| {
                    if let Some(m) = me.upgrade() {
                        m.open_app_at(Some(id.unwrap_or_default()).filter(|i| !i.is_empty()));
                    }
                });
            if let Err(e) = shown {
                eprintln!("Desktop notification failed: {e}");
            }
        }
    }

    /// Starts a new service that waits for this one to end, then ends this one: its agent sessions and terminals
    /// stop, a booked restore is applied by the new one before its database opens. The answer goes out first.
    fn restart(&self, dir: &Path) -> Result<(), String> {
        self.restart_from(dir, None)
    }

    /// M8b: puts the update the last look found in. M8d: This PC's master installs the whole app instead (the app's
    /// signed installer, kept in its data folder), and ends for it once nothing works.
    fn update_install(&self, hold: bool) -> Result<crate::master_update::UpdateState, String> {
        let exe = crate::data_location::current_exe().map_err(|e| e.to_string())?;
        let target = if self.app_data {
            crate::master_update::Target::Installer {
                folder: self.dir.join("updates"),
                program: exe,
            }
        } else {
            crate::master_update::Target::Program(exe)
        };
        let me = self.me.get().cloned().ok_or("The master is not ready.")?;
        const KEY: &str = "master-update-waits";
        let (busy_me, wait_me, waited_me, dir) =
            (me.clone(), me.clone(), me.clone(), self.dir.clone());
        let hooks = crate::master_update::InstallHooks {
            busy: Box::new(move || {
                let m = busy_me.upgrade()?;
                // A run that only waits for the owner's answers holds nothing back: it goes on after the restart
                // once answered (keep_waiting_runs).
                work_text((crate::agent::working_count(&m.db), m.runs.working().len()))
            }),
            waits: Box::new(move |version, what| {
                let Some(m) = wait_me.upgrade() else { return };
                let item = crate::inbox::NewItem {
                    kind_of: "info".into(),
                    kind: "update".into(),
                    title: format!("Update to {version} waits for running work"),
                    text: format!(
                        "{} working. The update goes in as soon as it ends; nothing is cut off.",
                        crate::master_update::is_or_are(what)
                    ),
                    key: Some(KEY.into()),
                    open: None,
                    form: None,
                    source: None,
                };
                if let Ok((added, new)) = crate::inbox::add_new(&m.db, &item) {
                    (m.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
                }
            }),
            waited: Box::new(move || {
                let Some(m) = waited_me.upgrade() else { return };
                if crate::inbox::resolve(&m.db, KEY).unwrap_or(false) {
                    (m.inbox_teller())(&json!({"change": "remove", "item": null}));
                }
            }),
            restart: Box::new(move |path| match me.upgrade() {
                Some(m) => {
                    m.keep_waiting_runs();
                    let out = if m.app_data {
                        m.install_whole_app(path)
                    } else {
                        m.restart_from(&dir, Some(path))
                    };
                    if out.is_err() {
                        let _ = std::fs::remove_file(waiting_runs_file(&dir));
                    }
                    out
                }
                None => Err("The master ended before the update went in.".into()),
            }),
        };
        self.updates.install(target, hooks, hold)
    }

    /// M8d: puts This PC's whole install in from the checked `installer`. The app's windows close first, as for the
    /// tray's Quit (their unsaved text is kept as drafts); then a helper waits for the app and this master to end and
    /// runs the installer quietly, which replaces both and starts Jagnar again (in the background when no window was
    /// open). A window that does not close stops the update; nothing changes then.
    ///
    /// L2: on Linux the helper puts the app's tarball into the user's home folder instead ([`linux_install_script`]).
    fn install_whole_app(&self, installer: &Path) -> Result<(), String> {
        self.put_whole_app_in(|master, app, background| {
            if cfg!(windows) {
                Ok(installer_script(&[master, app], installer, background))
            } else if cfg!(target_os = "macos") {
                // MU2: Jagnar.app swapped where it is (the app's own bundle; the master is inside it).
                let bundle = app_bundle(app).ok_or(
                    "Jagnar does not run from an app bundle (Jagnar.app), so this update cannot go in here.",
                )?;
                Ok(mac_install_script(&[master, app], installer, &bundle, background))
            } else {
                let (home, own) = linux_install_home()?;
                Ok(linux_install_script(
                    master, app, installer, background, &home, own,
                ))
            }
        })
    }

    /// s18: the answer to "Install for this user": Jagnar started from an unpacked tarball puts itself into the home
    /// folder, as an update would (windows closed first, then started again from there with its menu entry).
    fn install_unpacked(&self) -> Result<(), String> {
        let (home, own) = linux_install_home()?;
        let app = crate::sign_in_start::app_exe()?;
        // MU3: on a Mac, Jagnar.app moves into an Applications folder.
        if cfg!(target_os = "macos") {
            let from = mac_outside_applications(&app, &home)
                .ok_or("Jagnar is in the Applications folder already.")?;
            let to = mac_applications_dir(&home);
            return self.put_whole_app_in(|master, app, background| {
                Ok(mac_move_script(&[master, app], &from, &to, background))
            });
        }
        let from = unpacked_copy(&app, &home)
            .ok_or("This Jagnar is not an unpacked copy, so there is nothing to install.")?;
        self.put_whole_app_in(|master, app, background| {
            Ok(linux_copy_script(
                master, app, &from, background, &home, own,
            ))
        })
    }

    /// s18: Jagnar started on Linux from an unpacked tarball has no menu entry and no `jagnar://` link handler until
    /// its first update. This PC's master asks once, in the Inbox, whether to install it for this user.
    fn offer_home_install(&self) {
        let mac = cfg!(target_os = "macos");
        if !(cfg!(target_os = "linux") || mac) || !self.app_data {
            return;
        }
        let asked = self.dir.join(HOME_INSTALL_ASKED);
        if asked.exists() {
            return;
        }
        let Ok((home, _)) = linux_install_home() else {
            return;
        };
        let Ok(app) = crate::sign_in_start::app_exe() else {
            return;
        };
        // MU3: on a Mac, a Jagnar.app outside the Applications folders (the disk image, Downloads, macOS's
        // read-only copy of a downloaded app) cannot update in place.
        let from = if mac {
            mac_outside_applications(&app, &home)
        } else {
            unpacked_copy(&app, &home)
        };
        let Some(from) = from else {
            return;
        };
        if std::fs::write(&asked, b"").is_err() {
            return;
        }
        let (title, text, label) = if mac {
            (
                "Move Jagnar to Applications?",
                format!(
                    "Jagnar runs from {}, outside the Applications folder, so updates cannot go in there and it \
                     may not be found in Launchpad. Moved, it updates in place. No password is needed. Jagnar closes \
                     and opens again from Applications; the copy here (or the disk image) can be removed afterwards.",
                    from.display()
                ),
                "Move to Applications",
            )
        } else {
            (
                "Install Jagnar for this user?",
                format!(
                    "Jagnar runs from the unpacked folder {}. Installed, it gets an entry in the app menu, opens Jagnar \
                     links, and updates in place. No password is needed. Jagnar closes and starts again from its new \
                     place; the unpacked folder can be deleted afterwards.",
                    from.display()
                ),
                "Install for this user",
            )
        };
        let item = crate::inbox::NewItem {
            kind_of: "answer".into(),
            kind: "update".into(),
            title: title.into(),
            text,
            key: Some(HOME_INSTALL_KEY.into()),
            open: None,
            form: Some(json!({"choices": [
                {"id": "install", "label": label},
                {"id": "later", "label": "Not now"}
            ]})),
            source: Some(json!({"kind": HOME_INSTALL_KEY})),
        };
        if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
            (self.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
        }
    }

    /// s18: "Install for this user" answered: the install starts a moment later, so the answer's reply goes out first.
    pub(crate) fn home_install_answered(&self, item: &crate::inbox::InboxItem) -> bool {
        let kind = item
            .source
            .as_ref()
            .and_then(|s| s.get("kind"))
            .and_then(Value::as_str);
        if kind != Some(HOME_INSTALL_KEY) {
            return false;
        }
        let choice = item
            .answer
            .as_ref()
            .and_then(|a| a.get("choice"))
            .and_then(Value::as_str);
        if choice == Some("install")
            && let Some(me) = self.me.get().and_then(|w| w.upgrade())
        {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                if let Err(e) = me.install_unpacked() {
                    let note = crate::inbox::NewItem {
                        kind_of: "problem".into(),
                        kind: "update".into(),
                        title: if cfg!(target_os = "macos") {
                            "Jagnar was not moved to Applications"
                        } else {
                            "Jagnar was not installed for this user"
                        }
                        .into(),
                        text: e,
                        key: Some(format!("{HOME_INSTALL_KEY}-failed")),
                        open: None,
                        form: None,
                        source: None,
                    };
                    if let Ok((added, new)) = crate::inbox::add_new(&me.db, &note) {
                        (me.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
                    }
                }
            });
        }
        true
    }

    fn put_whole_app_in(
        &self,
        script_for: impl FnOnce(&Path, &Path, bool) -> Result<String, String>,
    ) -> Result<(), String> {
        // MU2: macOS too (the bundle swapped by mac_install_script).
        if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            return Err(
                "This PC's whole install updates by itself on Windows, Linux and macOS only."
                    .into(),
            );
        }
        let had_window = self.app_links.reach(&json!({"do": "wait"})) > 0;
        if had_window && self.app_links.reach(&json!({"do": "quit"})) > 0 {
            let deadline = Instant::now() + Duration::from_secs(20);
            while self.app_links.reach(&json!({"do": "wait"})) > 0 {
                if Instant::now() >= deadline {
                    return Err("A Jagnar window did not close, so the update did not go in. Close it, then choose Restart to update again.".into());
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
        let master = crate::data_location::current_exe().map_err(|e| e.to_string())?;
        let app = crate::sign_in_start::app_exe()?;
        let script = script_for(&master, &app, !had_window)?;
        // A watched core's children end with its watcher (its job object), so the watcher starts the helper.
        if watch::watched() {
            std::fs::write(watch::install_file(&self.dir), &script).map_err(|e| e.to_string())?;
            self.end_with("update", watch::INSTALL_CODE)
        }
        run_helper(&script)?;
        self.end_because("update")
    }

    /// A restart, or (M8b, `updated`: the program now in place) the end of an update: the service is started again
    /// from that program, as a watched core's watcher would otherwise start the old one it runs from.
    fn restart_from(&self, dir: &Path, updated: Option<&Path>) -> Result<(), String> {
        let me = self
            .me
            .get()
            .and_then(|w| w.upgrade())
            .ok_or("The master is not ready.")?;
        std::fs::write(restart_mark(dir), b"").map_err(|e| e.to_string())?;
        let _ = std::fs::write(
            stop_note_file(dir),
            if updated.is_some() {
                "update"
            } else {
                "restart"
            },
        );
        // M5b: a core its watcher started asks the watcher to start it again (its exit code); else a new service is
        // started that waits for this one to end.
        let watched = watch::watched();
        let started = match updated {
            Some(exe) if !watched => spawn_service(exe, dir, Some(std::process::id())),
            _ if !watched => start_service(dir, Some(std::process::id())),
            _ => Ok(()),
        };
        if let Err(e) = started {
            let _ = std::fs::remove_file(restart_mark(dir));
            return Err(e);
        }
        let dir = dir.to_path_buf();
        let updated = updated.is_some();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            me.agents.stop_all();
            me.terminals.kill_all();
            me.startup.stop_all();
            me.remotes.disconnect_all();
            let _ = std::fs::remove_file(service_file(&dir));
            let _ = std::fs::remove_file(watch::state_file(&dir));
            std::process::exit(match (watched, updated) {
                (true, true) => watch::UPDATED_CODE,
                (true, false) => watch::RESTART_CODE,
                _ => 0,
            });
        });
        Ok(())
    }
}

/// m1 (Mac): the .app bundle a program runs from (…/Jagnar.app/Contents/MacOS/jagnar), if it runs from one.
pub(crate) fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension().is_some_and(|e| e == "app");
    is_bundle.then(|| bundle.to_path_buf())
}

/// m1 (Mac): the master's own helper app inside Jagnar.app. A program run from inside an app bundle counts as that
/// app for macOS; with the master beside the app, the Dock, `open` and the tray brought the master forward and the
/// window never opened. Its own bundle (dev.jagnar.master, no Dock icon) keeps the two apart.
pub(crate) const MAC_HELPER_APP: &str = "Jagnar Master.app";

/// m1: where the master sits in an app bundle (`Jagnar.app/Contents/Helpers/Jagnar Master.app/...`).
pub(crate) fn mac_helper_master(app_bundle: &Path) -> PathBuf {
    app_bundle
        .join("Contents/Helpers")
        .join(MAC_HELPER_APP)
        .join("Contents/MacOS/jagnar-master")
}

/// m1: the app's program for a master in its helper app (the way back from `mac_helper_master`), if it is one.
pub(crate) fn mac_app_of_helper(master: &Path) -> Option<PathBuf> {
    let helper = app_bundle(master)?;
    let helpers = helper.parent()?;
    let contents = helpers.parent()?;
    (helpers.file_name()? == "Helpers" && contents.file_name()? == "Contents")
        .then(|| contents.join("MacOS/jagnar"))
}

/// The command that starts the app. m1 (Mac): through `open` when it runs from a .app bundle, so it comes to the
/// front; a program started straight by a background process opens behind the app in use. Arguments added after
/// this go to the app (`open --args`). Needs the master in its own helper app (`mac_helper_master`).
fn app_command(exe: &Path) -> std::process::Command {
    if cfg!(target_os = "macos")
        && let Some(bundle) = app_bundle(exe)
    {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg("-a").arg(bundle).arg("--args");
        return c;
    }
    std::process::Command::new(exe)
}

/// m1 (Mac): brings the running app to the front. Its own window focus cannot do it since macOS 14: an app comes
/// forward by itself only after the user acted on it, and the tray click went to this master. Launch Services can.
/// Elsewhere the app's own focus is enough. Needs the master in its own helper app (`mac_helper_master`).
fn bring_app_forward() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Some(bundle) = crate::sign_in_start::app_exe()
        .ok()
        .and_then(|exe| app_bundle(&exe))
    else {
        return;
    };
    let _ = std::process::Command::new("/usr/bin/open")
        .arg("-a")
        .arg(bundle)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Starts the app beside this master (for a notification's item, its Inbox opens there).
fn start_app(item: Option<String>) {
    match crate::sign_in_start::app_exe() {
        Ok(exe) => {
            let mut c = app_command(&exe);
            if item.is_some() {
                c.arg(crate::notify::link(item.as_deref()));
            }
            let started = c
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Err(e) = started {
                eprintln!("Jagnar could not start: {e}");
            }
        }
        Err(e) => eprintln!("{e}"),
    }
}

/// M8d: the PowerShell line that waits (a minute at most) for every process running one of `programs` to end, then
/// starts `installer` quietly as an update that starts Jagnar again (`background`: without a window).
pub fn installer_script(programs: &[&Path], installer: &Path, background: bool) -> String {
    let q = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "''"));
    let list: Vec<String> = programs.iter().map(|p| q(p)).collect();
    let mut args = vec!["'/S'", "'/UPDATE'", "'/R'"];
    if background {
        args.extend(["'/ARGS'", "'--background'"]);
    }
    format!(
        "$p = @({}); Get-Process | Where-Object {{ $p -contains $_.Path }} | Wait-Process -Timeout 60 -ErrorAction SilentlyContinue; Start-Process -FilePath {} -ArgumentList @({})",
        list.join(", "),
        q(installer),
        args.join(", ")
    )
}

/// L2: where Linux puts the app: the user's home folder (`own`: the user's real one, where a system-wide copy from the
/// .deb is moved out of the way), or `JAGNAR_INSTALL_HOME` for a test.
fn linux_install_home() -> Result<(PathBuf, bool), String> {
    match std::env::var_os("JAGNAR_INSTALL_HOME").filter(|h| !h.is_empty()) {
        Some(h) => Ok((PathBuf::from(h), false)),
        None => std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| (PathBuf::from(h), true))
            .ok_or_else(|| "The home folder is not known, so the update cannot go in.".into()),
    }
}

/// s18: the mark that "Install for this user" was asked (once per data folder), and its Inbox key.
const HOME_INSTALL_ASKED: &str = "home-install-asked";
const HOME_INSTALL_KEY: &str = "home-install";

/// s18: the folder of an unpacked Jagnar tarball this `app` runs from, or None for an installed copy (the home
/// folder's ~/.local/lib/jagnar, a system-wide one in /usr or /opt), a build in the source tree, or a folder that
/// does not hold both programs.
pub fn unpacked_copy(app: &Path, home: &Path) -> Option<PathBuf> {
    if crate::data_location::from_source_path(app) {
        return None;
    }
    let dir = app.parent()?;
    let installed =
        dir == home.join(".local/lib/jagnar") || dir.starts_with("/usr") || dir.starts_with("/opt");
    let whole = dir.join("jagnar").is_file() && dir.join("jagnar-master").is_file();
    (!installed && whole).then(|| dir.to_path_buf())
}

/// MU2: the Mac helper, as `sh -c` runs it; the @NAMES@ are filled in by [`mac_install_script`]. Waits for the app and
/// its master to end (ps; macOS has no /proc), unpacks the new Jagnar.app beside the bundle, swaps it in, keeps the
/// one before beside it as "<name>.prev" (hidden from Launchpad by the name), and opens Jagnar again. A tarball that
/// does not unpack into a Jagnar.app changes nothing and opens the old one again.
const MAC_INSTALL: &str = r#"n=0
while [ $n -lt 120 ]; do
  busy=
  if ps -axo comm= | grep -qxF -e @PROGRAMS@; then busy=1; fi
  [ -z "$busy" ] && break
  n=$((n + 1)); sleep 0.5
done
app=@BUNDLE@
new="$app.new"
rm -rf "$new"
if ! { mkdir -p "$new" && @UNPACK@ && [ -x "$new/Jagnar.app/Contents/MacOS/jagnar" ]; }; then
  rm -rf "$new"
  open -a @OLD_APP@ @ARGS@ >/dev/null 2>&1
  exit 1
fi
xattr -dr com.apple.quarantine "$new/Jagnar.app" >/dev/null 2>&1
rm -rf "$app.prev"
[ -d "$app" ] && mv "$app" "$app.prev"
mv "$new/Jagnar.app" "$app"
rm -rf "$new"
open -a "$app" @ARGS@ >/dev/null 2>&1
"#;

/// MU2: the shell lines that wait (a minute at most) for `programs` (the app and its master) to end, put the
/// checked `tarball`'s Jagnar.app in place of `bundle`, and open Jagnar again (`background`: without a window).
pub fn mac_install_script(
    programs: &[&Path],
    tarball: &Path,
    bundle: &Path,
    background: bool,
) -> String {
    let unpack = format!("tar -xzf {} -C \"$new\"", shell_quote(tarball));
    mac_put_in_script(programs, &unpack, bundle, bundle, background)
}

/// MU3: the same helper moving Jagnar into an Applications folder: the running `from` bundle (the disk image,
/// Downloads, macOS's read-only translocated copy) is copied to `<to_dir>/Jagnar.app` (one there before kept as
/// .prev), and Jagnar opens again from there. A copy that fails opens the old one again.
pub fn mac_move_script(programs: &[&Path], from: &Path, to_dir: &Path, background: bool) -> String {
    let unpack = format!("ditto {} \"$new/Jagnar.app\"", shell_quote(from));
    let bundle = to_dir.join("Jagnar.app");
    mac_put_in_script(programs, &unpack, &bundle, from, background)
}

fn mac_put_in_script(
    programs: &[&Path],
    unpack: &str,
    bundle: &Path,
    old_app: &Path,
    background: bool,
) -> String {
    let list: Vec<String> = programs.iter().map(|p| shell_quote(p)).collect();
    MAC_INSTALL
        .replace("@PROGRAMS@", &list.join(" -e "))
        .replace("@BUNDLE@", &shell_quote(bundle))
        .replace("@UNPACK@", unpack)
        .replace("@OLD_APP@", &shell_quote(old_app))
        .replace(
            "@ARGS@",
            if background {
                "--args --background"
            } else {
                ""
            },
        )
}

/// MU3: the Jagnar.app this `app` runs from when it is not in an Applications folder (/Applications or the user's
/// ~/Applications), or None (there already, a test build in the source tree, or no app bundle).
pub fn mac_outside_applications(app: &Path, home: &Path) -> Option<PathBuf> {
    if crate::data_location::from_source_path(app) {
        return None;
    }
    let bundle = app_bundle(app)?;
    let parent = bundle.parent()?;
    let in_apps = parent == Path::new("/Applications") || parent == home.join("Applications");
    (!in_apps).then_some(bundle)
}

/// MU3: where Jagnar.app goes: /Applications when this user may write there (administrators can, without a
/// password), else the user's own ~/Applications.
fn mac_applications_dir(home: &Path) -> PathBuf {
    let system = Path::new("/Applications");
    let probe = system.join(format!(".jagnar-write-check-{}", std::process::id()));
    let writable = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    let _ = std::fs::remove_file(&probe);
    if writable {
        system.to_path_buf()
    } else {
        home.join("Applications")
    }
}

/// The Linux helper (L2), as `sh -c` runs it; the @NAMES@ are filled in by [`linux_install_script`].
const LINUX_INSTALL: &str = r#"n=0
while [ $n -lt 120 ]; do
  busy=
  for e in /proc/[0-9]*/exe; do
    case "$(readlink "$e" 2>/dev/null)" in @PROGRAMS@) busy=1; break ;; esac
  done
  [ -z "$busy" ] && break
  n=$((n + 1)); sleep 0.5
done
lib=@HOME@/.local/lib/jagnar
rm -rf "$lib.new"
if ! { mkdir -p "$lib.new" && @UNPACK@ && [ -x "$lib.new/jagnar" ] && [ -x "$lib.new/jagnar-master" ]; }; then
  rm -rf "$lib.new"
  @OLD_APP@ @FLAG@ </dev/null >/dev/null 2>&1 &
  exit 1
fi
rm -rf "$lib.prev"
[ -d "$lib" ] && mv "$lib" "$lib.prev"
mv "$lib.new" "$lib"
apps=@HOME@/.local/share/applications
icons=@HOME@/.local/share/icons/hicolor/128x128/apps
mkdir -p @HOME@/.local/bin "$apps" "$icons"
ln -sfn "$lib/jagnar" @HOME@/.local/bin/jagnar
[ -f "$lib/jagnar.png" ] && cp -f "$lib/jagnar.png" "$icons/jagnar.png"
printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Jagnar' 'Comment=Jagnar' "Exec=\"$lib/jagnar\" %u" "Icon=$icons/jagnar.png" 'Terminal=false' 'Categories=Development;' 'MimeType=x-scheme-handler/jagnar;' 'StartupWMClass=jagnar' > "$apps/Jagnar.desktop"
update-desktop-database "$apps" >/dev/null 2>&1
xdg-mime default Jagnar.desktop x-scheme-handler/jagnar >/dev/null 2>&1
"$lib/jagnar" @FLAG@ </dev/null >/dev/null 2>&1 &
asked=@HOME@/.local/lib/jagnar-system-copy-asked
if @OWN@ && [ ! -e "$asked" ] && dpkg-query -W -f='${Status}' jagnar 2>/dev/null | grep -q 'ok installed'; then
  touch "$asked"
  sleep 5
  pkexec dpkg -r jagnar >/dev/null 2>&1
fi
"#;

/// L2: the shell lines that wait (a minute at most) for the app and its master (`master`, `app`: the programs they run
/// from) to end, unpack the checked `tarball` into `home`/.local/lib/jagnar (the one before kept as `.prev`), link
/// ~/.local/bin/jagnar, write the app's menu entry and `jagnar://` link handler, and start Jagnar again from there
/// (`background`: without a window). A tarball that does not unpack changes nothing and starts the old app again.
/// `own` (the user's real home): the first time, a system-wide copy from the .deb is removed (the system asks for the
/// password once; refused, it stays and the home-folder copy is the one the menu and the sign-in start use).
pub fn linux_install_script(
    master: &Path,
    app: &Path,
    tarball: &Path,
    background: bool,
    home: &Path,
    own: bool,
) -> String {
    let unpack = format!("tar -xzf {} -C \"$lib.new\"", shell_quote(tarball));
    linux_put_in_script(master, app, &unpack, background, home, own)
}

/// s18: the same helper for a Jagnar started from an unpacked tarball: its folder `from` is copied into the home
/// folder (the menu entry and link handler written as for an update), and Jagnar starts again from there. The
/// unpacked folder itself stays as it is.
pub fn linux_copy_script(
    master: &Path,
    app: &Path,
    from: &Path,
    background: bool,
    home: &Path,
    own: bool,
) -> String {
    let unpack = format!("cp -a {}/. \"$lib.new\"", shell_quote(from));
    linux_put_in_script(master, app, &unpack, background, home, own)
}

fn shell_quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', r"'\''"))
}

fn linux_put_in_script(
    master: &Path,
    app: &Path,
    unpack: &str,
    background: bool,
    home: &Path,
    own: bool,
) -> String {
    let q = |p: &Path| shell_quote(p);
    LINUX_INSTALL
        .replace("@PROGRAMS@", &format!("{}|{}", q(master), q(app)))
        .replace("@HOME@", &q(home))
        .replace("@UNPACK@", unpack)
        .replace("@OLD_APP@", &q(app))
        .replace("@FLAG@", if background { "--background" } else { "" })
        .replace("@OWN@", if own { "true" } else { "false" })
}

/// M8d: starts the helper that runs the installer (its `installer_script` line); it outlives this master.
fn run_helper(script: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let args: Vec<std::ffi::OsString> = [
            "powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ]
        .iter()
        .map(|a| a.into())
        .collect();
        // M8d drive: PowerShell started with DETACHED_PROCESS ends at once without running its command; with a hidden
        // console of its own (CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP) it runs, and outlives this master.
        spawn_alone_with(&args, 0x0800_0000 | 0x0000_0200)
            .map_err(|e| e.replace("The master service", "The update's installer"))
    }
    #[cfg(not(windows))]
    {
        // L2: `sh` in a process group of its own, so it outlives this master and the app it waits for.
        use std::os::unix::process::CommandExt;
        std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("The update's helper could not start: {e}"))
    }
}

/// What would stop, in words ("2 agent sessions and 1 plan run"), or None when nothing works.
pub fn work_text((agents, runs): (i64, usize)) -> Option<String> {
    let part = |n: u64, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let parts: Vec<String> = [
        part(agents.max(0) as u64, "agent session"),
        part(runs as u64, "plan run"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// Asks before the tray's Quit stops work (M5a). Yes quits; anything else keeps it all running. Since t1 only when
/// Jagnar's own question window cannot start (the app's program is missing).
#[cfg(all(windows, feature = "desktop"))]
fn confirm_quit(text: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Quit Jagnar"));
    // SAFETY: both strings are NUL-terminated UTF-16 that live for the call; no owner window.
    let answer = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    answer == IDYES
}

/// No box to ask with here when Jagnar's own question window cannot start: the tray's Quit goes on.
#[cfg(not(all(windows, feature = "desktop")))]
fn confirm_quit(_text: &str) -> bool {
    true
}

/// The file the desktop app keeps in its own data folder (24z3 D6), so a master service opened on it knows it is This PC.
const APP_MARK: &str = "jagnar-app.mark";

/// The account store of a master on a data folder: This PC's own names on the desktop app's data, else its own.
fn accounts_for(dir: &Path, machine_id: &str, app_data: bool) -> crate::account::Accounts {
    if app_data {
        crate::account::Accounts::this_pc(dir)
    } else {
        crate::account::Accounts::master(dir, machine_id)
    }
}

/// The account of the master on a data folder, for `jagnar-master login` and `logout`.
pub fn accounts_at(dir: &Path) -> crate::account::Accounts {
    let _ = std::fs::create_dir_all(dir);
    accounts_for(dir, &crate::machine::lasting_id(dir), on_app_data(dir))
}

/// How often a master asks the account site for phones removed there.
const LOST_CHECK_EVERY: Duration = Duration::from_secs(5 * 60);
/// PLAN-ACCOUNT-DEVICES 11: how often the account's list is looked at while a link with one of its devices is open, so
/// a device signed out is cut off within a minute (one call to the site; none while no such link is open).
const ACCOUNT_LINK_CHECK_EVERY: Duration = Duration::from_secs(45);
/// PLAN-ACCOUNT-DEVICES 13: how long a device's new link waits for a fresh look at the account (home links give up on
/// a handshake after 3 seconds).
const ACCOUNT_LOOK_WAIT: Duration = Duration::from_secs(2);

/// PLAN-ACCOUNT-DEVICES 13: whether a look at the account is due before a device's link opens (none yet, or the last
/// one older than the quick check).
fn account_look_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= ACCOUNT_LINK_CHECK_EVERY)
}

/// O1-D, after `jagnar-master login`: the server shows on the account's devices list at once. Quiet on failure (the
/// running master reports again within the hour).
/// PLAN-ACCOUNT-DEVICES 4: the account site as device trust sees it (this machine's sign-in).
struct DeviceSite<'a> {
    accounts: &'a crate::account::Accounts,
    site: String,
    client: String,
    /// PLAN-ACCOUNT-DEVICES 5: the last device list the site answered (your devices' list is built from it).
    last: std::cell::RefCell<Option<Value>>,
}

impl DeviceSite<'_> {
    fn keep(&self, got: Result<Value, String>) -> Result<Value, String> {
        if let Ok(v) = &got
            && v.is_array()
        {
            *self.last.borrow_mut() = Some(v.clone());
        }
        got
    }
}

impl crate::device_trust::Site for DeviceSite<'_> {
    fn devices(&self) -> Result<Value, String> {
        self.keep(self.accounts.devices(&self.site, &self.client))
    }

    fn approve(&self, id: &str, at: i64, signature: &str) -> Result<Value, String> {
        self.keep(
            self.accounts
                .device_approve(&self.site, &self.client, id, at, signature),
        )
    }

    fn user_id(&self) -> Result<String, String> {
        let who = self.accounts.me_at(&self.site, &self.client)?;
        if who.user_id.trim().is_empty() {
            return Err("The site did not say which account this is.".into());
        }
        Ok(who.user_id)
    }
}

/// PLAN-ACCOUNT-DEVICES 20: every `jagnar-master` command works on this data folder from its start. `login` opens no
/// master, so its device key was made in the fallback temp folder and the service made another one a minute later:
/// the first approval card named keys the device no longer used. Absolute, so a later change of folder moves nothing.
pub fn use_data_dir(dir: &Path) {
    paths::set_data_dir(std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()));
}

pub fn report_device_at(dir: &Path) {
    let (site, client) = crate::account::home();
    let accounts = accounts_at(dir);
    let info = proven_report(
        &accounts,
        &site,
        &client,
        dir,
        crate::account::DeviceInfo::this_device(&crate::machine::lasting_id(dir)),
    );
    let _ = accounts.device_report(&site, &client, &info);
}

/// A device report with the proof that this device holds its signing key (the site lets only such a device act on
/// the account's other devices). The account id comes from the kept trust, else from the site; without it, or
/// without keys, the report goes as it is.
fn proven_report(
    accounts: &crate::account::Accounts,
    site: &str,
    client: &str,
    dir: &Path,
    info: crate::account::DeviceInfo,
) -> crate::account::DeviceInfo {
    let Ok(keys) = crate::device_keys::this_device() else {
        return info;
    };
    let kept = crate::device_trust::Trust::read(dir);
    let uid = if kept.me == keys.public().sign_key && !kept.uid.is_empty() {
        kept.uid
    } else {
        match accounts.me_at(site, client) {
            Ok(who) => who.user_id,
            Err(_) => return info,
        }
    };
    info.with_proof(&uid, &keys, crate::store::now())
}

/// Called by the desktop app at start-up on its data folder. A master on it keeps This PC's names and account, and
/// leaves to the app what the app still holds until M5 (its running sessions and runs, a booked restore, This PC's
/// server connections); since M4b it runs This PC's background jobs.
pub fn mark_app_data(dir: &Path) {
    let file = dir.join(APP_MARK);
    if !file.is_file() {
        let _ = std::fs::write(
            file,
            "This folder is the Jagnar desktop app's own data. A master service opened on it is This PC.\n",
        );
    }
}

fn on_app_data(dir: &Path) -> bool {
    dir.join(APP_MARK).is_file()
}

/// h3: the data folder of a `jagnar-master` started without --data. On a computer with the desktop app it is the app's
/// own folder (where the user moved it, if so), so "jagnar-master status" there answers about This PC instead of
/// starting a second, empty master (which also held the next update back). A server without the app, or a computer
/// whose own master folder is in use already, keeps the master default.
pub fn default_data_dir() -> PathBuf {
    let d = crate::data_location::Defaults::real();
    pick_default_dir(&d.base, &crate::paths::default_master_dir())
}

fn pick_default_dir(app_base: &Path, master_default: &Path) -> PathBuf {
    let app = crate::data_location::read(app_base)
        .dir
        .unwrap_or_else(|| app_base.to_path_buf());
    if on_app_data(&app) && !master_default.join("jagnar.db").is_file() {
        app
    } else {
        master_default.to_path_buf()
    }
}

/// What shows This PC's master's tray icon and answers it until the master ends (migration M4c). Only the desktop
/// build's `jagnar-master` program has one (it links the tray; the library and its tests do not). M5b: the tray
/// belongs to the watcher, so it stays while a crashed core starts again.
pub type Tray = fn(Arc<Watch>) -> !;

/// `jagnar-master serve` (M5b): the watcher of this data folder's core, until the core ends cleanly. `tray`: shown
/// when this master is This PC's. One watcher per data folder; a second one leaves it to the first.
pub fn serve(dir: &Path, tray: Option<Tray>) -> Result<(), String> {
    crate::login_path::adopt();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let Some(_lock) = watch::take_lock_at(&watch::watcher_lock(dir))? else {
        return Ok(());
    };
    let w = Arc::new(Watch::new(dir));
    // Its own end is told in the log too (its standard error leads nowhere when the app started it), so a watcher
    // that went is not a mystery: the core lives on without it, and without the tray icon, until it hands over.
    let log_dir = dir.to_path_buf();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        watch::note(&log_dir, &format!("Jagnar's watcher stopped: {info}"));
        before(info);
    }));
    // The icon needs the main thread, so the watching goes on in another one; its end ends the program.
    if let Some(tray) = tray.filter(|_| w.app_data()) {
        let w2 = w.clone();
        std::thread::spawn(move || {
            if let Err(e) = w2.run() {
                eprintln!("{e}");
            }
            std::process::exit(0);
        });
        tray(w);
    }
    w.run()
}

/// What this core does now, noted for its watcher (read after a crash) and for the next core (its age tells a
/// shutdown from a crash). A clean end removes it.
fn note_state(m: &Master) {
    let settings = crate::settings::get_all(&m.db).unwrap_or_default();
    let startup = if watch::skip_startup() {
        0
    } else {
        crate::startup::items_from_settings(&settings).len()
    };
    let (agents, runs) = m.work();
    let v = json!({
        "pid": std::process::id(),
        "at": watch::now_secs(),
        "agents": agents,
        "runs": runs,
        "startup": startup,
    });
    let _ = std::fs::write(watch::state_file(&m.dir), v.to_string());
}

/// `jagnar-master core`: the master that does the work, until it is stopped (started by its watcher, M5b).
pub fn serve_core(dir: &Path) -> Result<(), String> {
    // s5: the login shell's PATH (nvm, fnm...) before anything here looks for a program.
    crate::login_path::adopt();
    // One master per data folder (s1): the app's launch and its first This PC call could each start one. The lock
    // is held until this process ends; a second master finds it taken and leaves the folder to the first.
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let Some(_lock) = take_lock(dir)? else {
        return Ok(());
    };
    // Its standard error is the watcher's log pipe: children it starts get none of it (as in k1).
    #[cfg(windows)]
    keep_own_stdio_from_children();
    let master = Master::open(dir)?.shared();
    note_state(&master);
    // Mac and Linux: a core whose watcher went hands over to a new one (the tray icon comes back).
    #[cfg(unix)]
    watch::follow_watcher(Arc::downgrade(&master), dir.to_path_buf());
    master.start_own();
    master.voice_start_if_on();
    // A Mac may have forgotten its allows after an update: the Inbox says so.
    master.check_mac_permissions();
    // Stage V: a master started at boot has no screen; its helper starts with the user's sign-in (set here too for a
    // start at boot turned on before the helper existed).
    #[cfg(windows)]
    if master.app_data && crate::screen::session_zero() {
        let _ = crate::screen_helper::at_sign_in(dir, true);
    }
    let me = Arc::downgrade(&master);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(20));
            let Some(m) = me.upgrade() else { return };
            note_state(&m);
        }
    });
    master.resume_cut_off();
    // O1-D: a minute after start, then every hour, this machine tells the account site who it is; that same call is
    // how it learns it was signed out on the website.
    let me = Arc::downgrade(&master);
    std::thread::spawn(move || {
        let every = crate::account::device_check_every();
        std::thread::sleep(every.min(Duration::from_secs(60)));
        loop {
            let Some(m) = me.upgrade() else { return };
            let _ = m.report_device();
            drop(m);
            std::thread::sleep(every);
        }
    });
    // Lost phones (mobile step 8): the account's removed list, a minute after start, then every few minutes.
    let me = Arc::downgrade(&master);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            let Some(m) = me.upgrade() else { return };
            let _ = m.check_lost_devices();
            // PLAN-ACCOUNT-DEVICES 4: new devices to approve, and this one's own approval.
            let _ = m.check_account_devices();
            drop(m);
            std::thread::sleep(LOST_CHECK_EVERY);
        }
    });
    // PLAN-ACCOUNT-DEVICES 13: and a device's new link is let in only after a fresh enough look at the account.
    let me = Arc::downgrade(&master);
    master.relay.on_account_link(Arc::new(move || {
        if let Some(m) = me.upgrade() {
            m.fresh_account_look();
        }
    }));
    // PLAN-ACCOUNT-DEVICES 11: while an account link is open, a device signed out is cut off within a minute.
    let me = Arc::downgrade(&master);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(ACCOUNT_LINK_CHECK_EVERY);
            let Some(m) = me.upgrade() else { return };
            if m.relay.has_account_links() {
                let _ = m.check_account_devices();
            }
        }
    });
    // The daily backup (24z3 D3), as in the desktop app: checked 2 minutes after start, then every hour. On the app's
    // own data (M4b) these are This PC's backups: the app's folder, with its window storage, as the app made them.
    let backup_dir = dir.to_path_buf();
    let (backup_web, backup_default) = backup_place(dir, master.app_data);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(120));
        loop {
            if let Err(e) = crate::backups::run_due(
                &backup_dir,
                backup_web.as_deref(),
                Some(&backup_default),
                false,
            ) {
                eprintln!("Backup failed: {e}");
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let file = service_file(dir);
    let tmp = file.with_extension("tmp");
    // The file is made private before the token is written into it.
    std::fs::write(&tmp, "").map_err(|e| e.to_string())?;
    private(&tmp);
    std::fs::write(
        &tmp,
        json!({"port": port, "token": token, "pid": std::process::id()}).to_string(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(restart_mark(dir));
    accept(listener, master, token);
    Ok(())
}

/// Takes the service's connections: each must open with its token.
fn accept(listener: TcpListener, master: Arc<Master>, token: String) {
    for stream in listener.incoming().flatten() {
        let (master, token) = (master.clone(), token.clone());
        std::thread::spawn(move || {
            let Ok(write_half) = stream.try_clone() else {
                return;
            };
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            // The first line must carry the token; anything else is closed at once.
            if reader.read_line(&mut first).is_err() {
                return;
            }
            let hello: Value = serde_json::from_str(&first).unwrap_or(Value::Null);
            if hello["token"].as_str() != Some(token.as_str()) {
                return;
            }
            if hello["stop"] == true {
                master.end_because(hello["why"].as_str().unwrap_or(""));
            }
            // M5b: the watcher's tray asks the core (the app's links and the work are here).
            match hello["tray"].as_str() {
                Some("open") => return master.open_app(),
                Some("quit") => return master.quit_all(),
                _ => {}
            }
            // A test build's own crash, to drive the watcher live (never in an installed copy).
            if hello["crash"] == true && crate::data_location::from_source() {
                eprintln!("Crashing on purpose (test build).");
                std::process::abort();
            }
            let out: Out = Arc::new(Mutex::new(Box::new(write_half)));
            let gated = matches!(hello["from"].as_str(), Some("window" | "cli"));
            let window = hello["from"] == "window";
            if window {
                master
                    .windows
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            let m = master.clone();
            handle_connection_from(master, reader, out, gated);
            if window {
                m.windows.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
    }
}

/// Connects to the running service (with its token), if there is one.
fn connect(dir: &Path) -> Option<(TcpStream, String)> {
    let info: Value =
        serde_json::from_str(&std::fs::read_to_string(service_file(dir)).ok()?).ok()?;
    let port = info["port"].as_u64()? as u16;
    let token = info["token"].as_str()?.to_string();
    let s =
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).ok()?;
    Some((s, token))
}

/// A link to the running service of `dir` and its token, without starting one (the screen helper).
pub fn service_link(dir: &Path) -> Option<(TcpStream, String)> {
    connect(dir)
}

pub fn is_running(dir: &Path) -> bool {
    connect(dir).is_some()
}

/// Starts the background service, detached from this process and its terminal.
/// `after`: a service that is ending (a restart); the new one waits for it before it opens the data.
fn start_service(dir: &Path, after: Option<u32>) -> Result<(), String> {
    let exe = crate::data_location::current_exe().map_err(|e| e.to_string())?;
    spawn_service(&exe, dir, after)
}

/// The master program next to the running one (the desktop app ships `jagnar-master` beside `jagnar`).
pub fn master_exe_beside_me() -> Result<PathBuf, String> {
    let exe = crate::data_location::current_exe().map_err(|e| e.to_string())?;
    // m1 (Mac): the master is its own helper app inside Jagnar.app.
    if cfg!(target_os = "macos")
        && let Some(helper) = app_bundle(&exe).map(|b| mac_helper_master(&b))
        && helper.is_file()
    {
        return Ok(helper);
    }
    let master = exe.with_file_name(if cfg!(windows) {
        "jagnar-master.exe"
    } else {
        "jagnar-master"
    });
    if master.is_file() {
        Ok(master)
    } else {
        Err(format!(
            "The master program was not found next to Jagnar ({}).",
            master.display()
        ))
    }
}

/// M4a: This PC's master on the desktop app's own data, started at the app's launch unless it runs already (or a
/// restart of it is under way). Does not wait for it: the app's window does not call it yet (M5).
pub fn start_this_pc(dir: &Path) -> Result<(), String> {
    if is_running(dir) || restarting(dir) {
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if held(dir) {
        return Ok(());
    }
    let exe = master_exe_beside_me()?;
    let _ = std::fs::remove_file(service_file(dir));
    spawn_service(&exe, dir, None)
}

fn spawn_service(exe: &Path, dir: &Path, after: Option<u32>) -> Result<(), String> {
    // s5: on Windows the service outlives whoever starts it, so it gets none of their handles. Started with every
    // inheritable handle (as Command does), it kept the app's links to This PC's master open after the app was gone
    // (the app -> bridge -> a second master's service), and the tray's Quit waited for a window that no longer was.
    #[cfg(windows)]
    {
        let mut args = vec![
            exe.as_os_str().to_owned(),
            "serve".into(),
            "--data".into(),
            dir.as_os_str().to_owned(),
        ];
        if let Some(pid) = after {
            args.push(format!("--after-pid={pid}").into());
        }
        keep_own_stdio_from_children();
        spawn_alone(&args)
    }
    #[cfg(not(windows))]
    {
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("serve").arg("--data").arg(dir);
        // L1: the window's font setting stays with the window; the master and its terminals get the user's.
        #[cfg(target_os = "linux")]
        crate::linux_fonts::give_back(&mut cmd);
        if let Some(pid) = after {
            cmd.arg(format!("--after-pid={pid}"));
        }
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd.spawn()
            .map_err(|e| format!("The master service could not start: {e}"))?;
        Ok(())
    }
}

/// One argument of a Windows command line, quoted the way the program's own argument parser reads it back.
#[cfg(windows)]
fn quote_arg(a: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let s: Vec<u16> = a.encode_wide().collect();
    let plain = !s.is_empty()
        && !s
            .iter()
            .any(|&c| c == ' ' as u16 || c == '\t' as u16 || c == '"' as u16);
    if plain {
        return s;
    }
    let mut out = vec!['"' as u16];
    let mut slashes = 0;
    for &c in &s {
        if c == '\\' as u16 {
            slashes += 1;
            continue;
        }
        // Backslashes before a quote are doubled, and the quote escaped.
        let n = if c == '"' as u16 {
            slashes * 2 + 1
        } else {
            slashes
        };
        out.extend(std::iter::repeat_n('\\' as u16, n));
        slashes = 0;
        out.push(c);
    }
    // Backslashes before the closing quote are doubled.
    out.extend(std::iter::repeat_n('\\' as u16, slashes * 2));
    out.push('"' as u16);
    out
}

/// Starts a detached program that inherits no handles at all (s5), with no console window.
#[cfg(windows)]
fn spawn_alone(args: &[std::ffi::OsString]) -> Result<(), String> {
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
    spawn_alone_with(args, 0x0000_0008 | 0x0000_0200 | 0x0800_0000)
}

/// Starts a program that inherits no handles, with these creation flags.
#[cfg(windows)]
fn spawn_alone_with(args: &[std::ffi::OsString], flags: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
    };
    let mut line: Vec<u16> = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            line.push(' ' as u16);
        }
        line.extend(quote_arg(a));
    }
    line.push(0);
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        CreateProcessW(
            std::ptr::null(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            flags,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(format!(
            "The master service could not start: {}",
            std::io::Error::last_os_error()
        ));
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

/// Windows starts children with every inheritable handle, whatever their own stdio is. This process's
/// stdin/stdout/stderr (the SSH session, or the pipes of whoever ran `--stdio`) would then stay open in the
/// long-lived service, and the caller would never see the output end after this process exits (finding k1).
/// The handles stay usable here; only children no longer get copies.
#[cfg(windows)]
fn keep_own_stdio_from_children() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    for h in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        if !h.is_null() && h as isize != -1 {
            // A console handle or a closed one may refuse; nothing to keep from children then.
            unsafe { SetHandleInformation(h as _, HANDLE_FLAG_INHERIT, 0) };
        }
    }
}

/// Connects to the service, starting it first when it is not running.
pub fn ensure_service(dir: &Path) -> Result<(TcpStream, String), String> {
    if let Some(c) = connect(dir) {
        return Ok(c);
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // A restart under way: its new service is coming (it waits for the old one to end first).
    if restarting(dir) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline && restarting(dir) {
            if let Some(c) = connect(dir) {
                return Ok(c);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(c) = connect(dir) {
            return Ok(c);
        }
    }
    // M5b: its watcher stopped at the crash limit and waits for the owner: said at once, nothing started.
    if held(dir)
        && let Some(text) = watch::stopped_text(dir)
    {
        return Err(text);
    }
    // A master that holds the folder is starting: wait for its address instead of starting another (s1).
    if !held(dir) {
        let _ = std::fs::remove_file(service_file(dir));
        start_service(dir, None)?;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(c) = connect(dir) {
            return Ok(c);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("The master service did not start in 10 seconds.".into())
}

/// `jagnar-master --stdio`: passes messages between standard input/output (the SSH connection) and the service.
/// `window`: the desktop app's own link to This PC (O1 f: its calls are gated); else another master over SSH.
pub fn stdio_bridge(dir: &Path, window: bool) -> Result<(), String> {
    let (stream, token) = ensure_service(dir)?;
    let mut to_service = stream.try_clone().map_err(|e| e.to_string())?;
    let hello = if window {
        json!({"token": token, "from": "window"})
    } else {
        json!({"token": token})
    };
    writeln!(to_service, "{hello}").map_err(|e| e.to_string())?;
    let from_service = stream;
    let down = std::thread::spawn(move || {
        let mut out = std::io::stdout();
        let _ = std::io::copy(&mut BufReader::new(from_service), &mut out);
    });
    let mut input = std::io::stdin().lock();
    let _ = std::io::copy(&mut input, &mut to_service);
    // The desktop went away: close our side so the service ends this connection (and its terminals).
    let _ = to_service.shutdown(std::net::Shutdown::Both);
    let _ = down.join();
    Ok(())
}

/// Connects to This PC's master with its hello sent, waiting up to 10 seconds while it is starting (the app starts
/// it at launch; this never starts a second one).
fn this_pc_link(dir: &Path) -> Result<(TcpStream, BufReader<TcpStream>), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut s, token) = loop {
        if let Some(c) = connect(dir) {
            break c;
        }
        if Instant::now() >= deadline {
            return Err(watch::stopped_text(dir)
                .unwrap_or_else(|| "This PC's master is not running.".into()));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    writeln!(s, "{}", json!({"token": token})).map_err(|e| e.to_string())?;
    let reader = BufReader::new(s.try_clone().map_err(|e| e.to_string())?);
    Ok((s, reader))
}

/// M4b: one call to This PC's master on the app's own data (its start-up list lives there now). The answer, or the
/// master's error. Until M5 only the jobs that moved go this way; the window calls the app's core for the rest.
pub fn this_pc_call(dir: &Path, cmd: &str, args: Value) -> Result<Value, String> {
    let (mut s, reader) = this_pc_link(dir)?;
    s.set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    writeln!(s, "{}", json!({"id": 1, "cmd": cmd, "args": args})).map_err(|e| e.to_string())?;
    for line in reader.lines() {
        let line = line.map_err(|e| format!("This PC's master did not answer: {e}"))?;
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg["id"] == 1 {
            let _ = s.shutdown(std::net::Shutdown::Both);
            return match msg.get("err") {
                Some(e) => Err(e
                    .as_str()
                    .unwrap_or("This PC's master refused the call.")
                    .into()),
                None => Ok(msg["ok"].clone()),
            };
        }
    }
    Err("This PC's master closed the connection.".into())
}

/// M4b: follows the Inbox of This PC's master (what its own jobs add, such as the OmniRoute watch's sign-ins to
/// renew) and hands each change to `on`, in the payload of the app's "jagnar-inbox" event. Kept up while `go` says
/// so: when the master restarts or is not up yet it tries again every 3 seconds.
pub fn follow_this_pc_inbox(dir: &Path, go: impl Fn() -> bool, on: impl Fn(Value)) {
    follow_this_pc(dir, "inbox_watch", go, on)
}

/// M4c: the app's link to This PC's master; what the tray asks of the app's windows ({"do": "show"} or "quit")
/// goes to `on`. Kept up as `follow_this_pc_inbox` is.
pub fn follow_this_pc_app(dir: &Path, go: impl Fn() -> bool, on: impl Fn(Value)) {
    follow_this_pc(dir, "app_follow", go, on)
}

/// Keeps one streaming command to This PC's master open while `go` says so, handing its events to `on`.
fn follow_this_pc(dir: &Path, cmd: &str, go: impl Fn() -> bool, on: impl Fn(Value)) {
    while go() {
        if let Ok((mut s, reader)) = this_pc_link(dir)
            && writeln!(
                s,
                "{}",
                json!({"id": 1, "cmd": cmd, "args": {"onEvent": "follow"}})
            )
            .is_ok()
        {
            for line in reader.lines().map_while(Result::ok) {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if msg["stream"] == "follow" {
                    on(msg["event"].clone());
                }
                if !go() {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Stops the running service, if any.
pub fn stop_service(dir: &Path) -> bool {
    stop_service_because(dir, "")
}

/// Stops the running service, saying why ("update", "quit", "restart"): its runs say so after the next start.
pub fn stop_service_because(dir: &Path, why: &str) -> bool {
    if let Some((mut s, token)) = connect(dir) {
        let _ = writeln!(s, "{}", json!({"token": token, "stop": true, "why": why}));
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_file(service_file(dir));
        return true;
    }
    false
}

/// A screen job (V3) with the voice's mouth and the windows' events (Master::screen_job, and live mode's do_on_screen).
#[allow(clippy::too_many_arguments)]
pub(crate) fn screen_job_with(
    voice: &Arc<crate::voice::Voice>,
    dir: &Path,
    db: &Db,
    goal: &str,
    language: &str,
    thinker: crate::screen_loop::Thinker,
    skill: Option<crate::skills::Skill>,
    handoff: bool,
    ended: Box<dyn Fn(&Value) + Send + Sync>,
) -> Result<Value, String> {
    let data = dir.to_path_buf();
    let (speak_to, tell_to, dir, db) =
        (voice.clone(), voice.clone(), dir.to_path_buf(), db.clone());
    let (state_of, listen_to, db_wait) = (voice.clone(), voice.clone(), db.clone());
    crate::screen_loop::set_voice_hooks(crate::screen_loop::VoiceHooks {
        state: Box::new(move || state_of.state()),
        listen: Box::new(move || {
            let _ = listen_to.send(&json!({"cmd": "listen", "why": "answer"}));
        }),
        wait_secs: Box::new(move || {
            crate::voice::settings_of(&crate::settings::get_all(&db_wait).unwrap_or_default())["answer_wait"]
                .as_u64()
                .unwrap_or(30)
        }),
    });
    let hands = crate::screen_loop::Hands {
        screen: Box::new(crate::screen::run),
        speak: Box::new(move |text, listen| {
            let _ = speak_to.send(
                &json!({"cmd": "speak", "id": format!("do{}", crate::llm::short_id()),
                "text": crate::voice::speakable(text), "then_listen": listen}),
            );
        }),
        tell: Box::new(move |v| {
            tell_to.tell(&v);
        }),
        admin_on: Box::new(move || service::screen_admin(&dir, Some(true))),
        ended: Box::new(move |st| {
            if st["state"] == "done"
                && let Some(id) = st["skill"]["id"].as_str()
            {
                let _ = crate::skills::ran(&db, id);
            }
            ended(st);
        }),
    };
    let sign_ins: Vec<String> = crate::skills::logins()
        .iter()
        .filter_map(|l| l["site"].as_str().map(str::to_string))
        .collect();
    crate::screen_loop::start(
        data,
        goal,
        language,
        thinker,
        hands,
        skill,
        sign_ins,
        crate::skills::card_names(),
        handoff,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// dn1: every machine has a name to show in the account's devices (a Mac once had none).
    #[test]
    fn this_machine_has_a_name() {
        assert!(!hostname().is_empty());
    }

    /// Mobile step 11: only a new item wakes the phones, by the Notifications settings' choice and quiet hours;
    /// desktop notifications turned off do not stop the phone's, and a reminder passes quiet hours.
    #[test]
    fn a_new_inbox_item_wakes_the_phones_by_the_notification_settings() {
        let change = |kind_of: &str, kind: &str, new: bool| {
            json!({"change": "add", "new": new, "item": {
                "id": "it-1", "at": 1, "type": kind_of, "kind": kind, "title": "t", "text": "x",
                "read": false, "status": "open"}})
        };
        assert!(new_inbox_item(&change("answer", "run", false)).is_none());
        assert!(new_inbox_item(&json!({"change": "update", "new": true, "item": {}})).is_none());
        let answer = new_inbox_item(&change("answer", "run", true)).unwrap();
        let news = new_inbox_item(&change("info", "run", true)).unwrap();
        let reminder = new_inbox_item(&change("info", "reminder", true)).unwrap();
        assert_eq!(answer.id, "it-1");

        let mut s = crate::notify::NotifySettings {
            desktop: false,
            ..Default::default()
        };
        let noon = 12 * 60;
        assert!(push_wanted(&s, &answer, noon));
        assert!(!push_wanted(&s, &news, noon), "news only with \"all\"");
        s.what = "all".into();
        assert!(push_wanted(&s, &news, noon));
        s.quiet = true;
        let night = 23 * 60;
        assert!(!push_wanted(&s, &answer, night));
        assert!(push_wanted(&s, &reminder, night));
        assert!(push_wanted(&s, &answer, noon));
    }

    /// Mobile step 11 (live check): an item the window writes with inbox_add went straight to the watchers and woke
    /// no phone. Every new item in the master's Inbox commands goes through the teller.
    #[test]
    fn inbox_commands_tell_new_items_through_the_teller() {
        let src = include_str!("master_inbox.rs");
        let arm = &src[src.find("\"inbox_add\" =>").unwrap()..];
        let arm = &arm[..arm.find("\"inbox_answer\" =>").unwrap()];
        assert!(arm.contains("self.inbox_teller()("), "{arm}");
        assert!(!arm.contains("inbox_watchers"), "{arm}");
    }

    /// m1: only a program inside Something.app/Contents/MacOS counts as a Mac app bundle.
    #[test]
    fn app_bundle_found_only_inside_a_dot_app() {
        let p = Path::new("/Applications/Jagnar.app/Contents/MacOS/jagnar");
        assert_eq!(
            app_bundle(p),
            Some(PathBuf::from("/Applications/Jagnar.app"))
        );
        assert_eq!(
            app_bundle(Path::new("/home/u/.local/lib/jagnar/jagnar")),
            None
        );
        assert_eq!(
            app_bundle(Path::new("/x/Jagnar/Contents/MacOS/jagnar")),
            None
        );
        assert_eq!(app_bundle(Path::new("jagnar")), None);
    }

    /// MU2: the Mac helper's lines name the programs to wait for, the bundle and the tarball, quoted.
    #[test]
    fn mac_install_script_names_its_parts() {
        let s = mac_install_script(
            &[Path::new("/A p/Jagnar.app/Contents/MacOS/jagnar")],
            Path::new("/u/up/Jagnar_0.2.0_mac.tar.gz"),
            Path::new("/A p/Jagnar.app"),
            true,
        );
        assert!(s.contains("grep -qxF -e '/A p/Jagnar.app/Contents/MacOS/jagnar'"));
        assert!(s.contains("app='/A p/Jagnar.app'"));
        assert!(s.contains("tar -xzf '/u/up/Jagnar_0.2.0_mac.tar.gz'"));
        assert!(s.contains("--args --background"));
        assert!(
            !mac_install_script(&[], Path::new("/t"), Path::new("/b"), false)
                .contains("--background")
        );
    }

    /// MU2, run for real on a Mac: a good tarball replaces the bundle (old one kept as .prev); a bad one leaves it.
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_install_script_swaps_the_bundle() {
        let d = tempfile::tempdir().unwrap();
        let bundle = d.path().join("Jagnar.app");
        let program = |root: &Path, says: &str| {
            let macos = root.join("Contents/MacOS");
            std::fs::create_dir_all(&macos).unwrap();
            std::fs::write(macos.join("jagnar"), format!("#!/bin/sh\necho {says}\n")).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(macos.join("jagnar"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        };
        program(&bundle, "old");
        let build = d.path().join("build");
        program(&build.join("Jagnar.app"), "new");
        let tar = d.path().join("Jagnar_9.9.9_mac.tar.gz");
        assert!(
            std::process::Command::new("tar")
                .arg("-czf")
                .arg(&tar)
                .arg("-C")
                .arg(&build)
                .arg("Jagnar.app")
                .status()
                .unwrap()
                .success()
        );
        // `open` would start the fake app: the test runs the script with `open` stubbed out.
        let run = |script: String| {
            let script = format!("open() {{ :; }}\n{script}");
            std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .status()
                .unwrap()
        };
        let nobody = d.path().join("nobody-runs-this");
        assert!(run(mac_install_script(&[&nobody], &tar, &bundle, false)).success());
        let now = std::fs::read_to_string(bundle.join("Contents/MacOS/jagnar")).unwrap();
        assert!(now.contains("new"), "{now}");
        let prev = d.path().join("Jagnar.app.prev/Contents/MacOS/jagnar");
        assert!(std::fs::read_to_string(prev).unwrap().contains("old"));
        // A tarball that is not a Jagnar.app: nothing changes.
        let bad = d.path().join("bad.tar.gz");
        std::fs::write(d.path().join("x.txt"), "x").unwrap();
        std::process::Command::new("tar")
            .arg("-czf")
            .arg(&bad)
            .arg("-C")
            .arg(d.path())
            .arg("x.txt")
            .status()
            .unwrap();
        assert!(!run(mac_install_script(&[&nobody], &bad, &bundle, false)).success());
        assert!(
            std::fs::read_to_string(bundle.join("Contents/MacOS/jagnar"))
                .unwrap()
                .contains("new")
        );
        assert!(!d.path().join("Jagnar.app.new").exists());
    }

    /// MU3: only a Jagnar.app outside both Applications folders is offered the move; test builds never.
    #[test]
    fn mac_outside_applications_finds_only_stray_copies() {
        let home = Path::new("/Users/u");
        let exe = |b: &str| PathBuf::from(format!("{b}/Contents/MacOS/jagnar"));
        assert_eq!(
            mac_outside_applications(&exe("/Volumes/Jagnar/Jagnar.app"), home),
            Some(PathBuf::from("/Volumes/Jagnar/Jagnar.app"))
        );
        assert!(mac_outside_applications(&exe("/Users/u/Downloads/Jagnar.app"), home).is_some());
        assert!(
            mac_outside_applications(
                &exe("/private/var/folders/x/AppTranslocation/A/d/Jagnar.app"),
                home
            )
            .is_some()
        );
        assert_eq!(
            mac_outside_applications(&exe("/Applications/Jagnar.app"), home),
            None
        );
        assert_eq!(
            mac_outside_applications(&exe("/Users/u/Applications/Jagnar.app"), home),
            None
        );
        assert_eq!(
            mac_outside_applications(
                &exe("/Users/u/src/q/target/release/bundle/macos/Jagnar.app"),
                home
            ),
            None
        );
        assert_eq!(
            mac_outside_applications(Path::new("/usr/local/bin/jagnar"), home),
            None
        );
        let s = mac_move_script(
            &[],
            Path::new("/Volumes/Q/Jagnar.app"),
            Path::new("/Applications"),
            false,
        );
        assert!(s.contains("ditto '/Volumes/Q/Jagnar.app' \"$new/Jagnar.app\""));
        let to = shell_quote(&Path::new("/Applications").join("Jagnar.app"));
        assert!(s.contains(&format!("app={to}")));
        assert!(
            s.contains("open -a '/Volumes/Q/Jagnar.app'"),
            "a failed copy opens the old one"
        );
    }

    /// MU3, run for real on a Mac: the running copy is copied into the Applications folder given.
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_move_script_copies_the_bundle() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("Downloads/Jagnar.app");
        let macos = from.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("jagnar"), "#!/bin/sh\necho moved\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(macos.join("jagnar"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let apps = d.path().join("Applications");
        let nobody = d.path().join("nobody-runs-this");
        let script = format!(
            "open() {{ :; }}\n{}",
            mac_move_script(&[&nobody], &from, &apps, false)
        );
        assert!(
            std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .status()
                .unwrap()
                .success()
        );
        let now = std::fs::read_to_string(apps.join("Jagnar.app/Contents/MacOS/jagnar")).unwrap();
        assert!(now.contains("moved"));
        assert!(
            from.exists(),
            "the copy it came from stays (a disk image cannot be changed)"
        );
    }

    /// m1: the master's helper app inside Jagnar.app, and the way back to the app's program.
    #[test]
    fn mac_helper_master_and_back() {
        let master = mac_helper_master(Path::new("/Applications/Jagnar.app"));
        assert_eq!(
            master,
            PathBuf::from(
                "/Applications/Jagnar.app/Contents/Helpers/Jagnar Master.app/Contents/MacOS/jagnar-master"
            )
        );
        assert_eq!(
            mac_app_of_helper(&master),
            Some(PathBuf::from(
                "/Applications/Jagnar.app/Contents/MacOS/jagnar"
            ))
        );
        // A master beside the app (Linux, Windows, an old Mac layout) is no helper.
        assert_eq!(
            mac_app_of_helper(Path::new(
                "/Applications/Jagnar.app/Contents/MacOS/jagnar-master"
            )),
            None
        );
    }

    /// h3: a plain "jagnar-master status" on a computer with the app talks to the app's master, not a new empty one.
    #[test]
    fn a_master_started_without_a_folder_uses_the_apps_data_when_the_app_is_here() {
        let t = tempfile::tempdir().unwrap();
        let (app, own) = (t.path().join("dev.jagnar.desktop"), t.path().join("jagnar"));
        // A server without the app: its own default.
        assert_eq!(pick_default_dir(&app, &own), own);
        // The app has run here: its folder.
        std::fs::create_dir_all(&app).unwrap();
        mark_app_data(&app);
        assert_eq!(pick_default_dir(&app, &own), app);
        // The app's data moved elsewhere: there.
        let moved = t.path().join("D-drive/jagnar");
        std::fs::create_dir_all(&moved).unwrap();
        mark_app_data(&moved);
        let loc = crate::data_location::Location {
            dir: Some(moved.clone()),
            ..Default::default()
        };
        crate::data_location::write(&app, &loc).unwrap();
        assert_eq!(pick_default_dir(&app, &own), moved);
        // A master of its own was set up on this computer before: it stays that one.
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("jagnar.db"), "").unwrap();
        assert_eq!(pick_default_dir(&app, &own), own);
    }

    /// F56: a settings change made through one connection reaches the windows that follow the settings.
    #[test]
    fn settings_changes_reach_the_watching_windows() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        call(&m, "settings_set", json!({"values": {"team": "old"}})).unwrap();
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let h = heard.clone();
        let streams = move |_: &str| {
            let h = h.clone();
            Sink::new(move |v: Value| {
                h.lock().unwrap().push(v);
                true
            })
        };
        let first = m
            .dispatch(
                "settings_watch",
                &json!({"onEvent": "s1"}),
                &streams,
                &Mutex::new(HashSet::new()),
            )
            .unwrap();
        assert_eq!(first["team"], "old");
        call(
            &m,
            "settings_set",
            json!({"values": {"team": "new", "gone": null}}),
        )
        .unwrap();
        assert_eq!(
            heard.lock().unwrap().as_slice(),
            [json!({"values": {"team": "new", "gone": null}})]
        );
        // A refused save tells nobody.
        assert!(call(&m, "settings_set", json!({"values": {"masters": []}})).is_err());
        assert_eq!(heard.lock().unwrap().len(), 1);
        // A save made by the master's own code (notify, memory, set-up copy) streams the same way, once.
        let own = json!({"notifyEmail": "a@b.test"});
        crate::settings::set_many(&m.db, own.as_object().unwrap()).unwrap();
        let heard = heard.lock().unwrap();
        assert_eq!(heard.len(), 2);
        assert_eq!(heard[1], json!({"values": {"notifyEmail": "a@b.test"}}));
    }

    /// PLAN-ACCOUNT-DEVICES 11: while an account link is open, the account's list is looked at often enough that a
    /// device signed out is cut off within a minute; the five-minute full check stays as it was.
    #[test]
    fn a_signed_out_device_is_looked_for_within_a_minute() {
        assert!(ACCOUNT_LINK_CHECK_EVERY < Duration::from_secs(60));
        assert!(
            ACCOUNT_LINK_CHECK_EVERY >= Duration::from_secs(30),
            "one site call, not a stream of them"
        );
        assert_eq!(LOST_CHECK_EVERY, Duration::from_secs(5 * 60));
    }

    /// PLAN-ACCOUNT-DEVICES 13: a device's new link waits for a look at the account when the last one is older than
    /// the quick check (or there was none), and only briefly, so a home link's handshake still fits.
    #[test]
    fn a_new_device_link_waits_for_a_fresh_enough_look() {
        let now = Instant::now() + Duration::from_secs(3600);
        assert!(account_look_due(None, now));
        assert!(account_look_due(
            Some(now - ACCOUNT_LINK_CHECK_EVERY - Duration::from_secs(1)),
            now
        ));
        assert!(!account_look_due(Some(now - Duration::from_secs(10)), now));
        assert!(ACCOUNT_LOOK_WAIT < crate::direct::HANDSHAKE_LIMIT);
    }

    /// PLAN-ACCOUNT-DEVICES 5: your devices' list reaches the windows on `remote_watch` when it changes, `account_list`
    /// answers it, and opening one of your devices goes through its pairing when it has one.
    #[test]
    fn your_devices_reach_the_windows_and_open_through_a_pairing() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        assert_eq!(call(&m, "account_list", json!({})).unwrap(), json!([]));
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let h = heard.clone();
        let streams = move |_: &str| {
            let h = h.clone();
            Sink::new(move |v: Value| {
                h.lock().unwrap().push(v);
                true
            })
        };
        m.dispatch(
            "remote_watch",
            &json!({"onEvent": "w1"}),
            &streams,
            &Mutex::new(HashSet::new()),
        )
        .unwrap();
        let mut trust = crate::device_trust::Trust {
            me: "k-me".into(),
            ..Default::default()
        };
        trust
            .keys
            .insert("k-mac".into(), crate::device_trust::Known::default());
        let site = json!([
            {"id": "s-1", "name": "Test PC", "signKey": "k-me", "this": true},
            {"id": "s-2", "name": "Test Mac", "machine": "m-mac", "signKey": "k-mac", "seen": 1},
            {"id": "s-3", "name": "Test Laptop", "machine": "m-lap", "signKey": "k-other"},
        ]);
        let list = crate::account_list::build(&site, &trust, &[], crate::store::now());
        m.keep_account_list(list.clone());
        m.keep_account_list(list);
        {
            let heard = heard.lock().unwrap();
            assert_eq!(heard.len(), 1, "an unchanged list tells nobody");
            let ids: Vec<&str> = heard[0]["accountDevices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["id"].as_str().unwrap())
                .collect();
            assert_eq!(ids, ["s-1", "s-2"]);
        }
        assert_eq!(
            call(&m, "account_list", json!({})).unwrap()[1]["name"],
            "Test Mac"
        );
        call(
            &m,
            "servers_save",
            json!({"server": {"id": "p-mac", "name": "Mac", "machineId": "m-mac", "target": "root@mac.test"}}),
        )
        .unwrap();
        assert_eq!(
            call(&m, "account_device_open", json!({"id": "s-2"})).unwrap(),
            json!({"server": "p-mac"})
        );
        assert!(call(&m, "account_device_open", json!({"id": "s-3"})).is_err());
        // Signed out (here not signed in at all): the list empties and the windows hear it.
        m.check_account_devices().unwrap();
        assert_eq!(call(&m, "account_list", json!({})).unwrap(), json!([]));
        assert_eq!(
            heard.lock().unwrap().last().unwrap(),
            &json!({"accountDevices": []})
        );
    }

    fn call(m: &Master, cmd: &str, args: Value) -> Result<Value, String> {
        let streams = |_: &str| Sink::new(|_: Value| true);
        m.dispatch(cmd, &args, &streams, &Mutex::new(HashSet::new()))
    }

    /// The window's clean-up at every start: when it removes no chat, the whole-database image scan is skipped (it held
    /// loading chats back for a visible time on Windows 0.1.94); when it removes one, that chat's images go.
    #[test]
    fn a_clean_up_that_removes_no_chat_leaves_the_images_alone() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let p = projects::add(&m.db, &project.path().to_string_lossy()).unwrap();
        let att = data.path().join("attachments");
        std::fs::create_dir_all(&att).unwrap();
        let img = att.join("ab12.png");
        std::fs::write(&img, b"x").unwrap();
        let old = std::time::SystemTime::now() - agent::UNUSED_IMAGE_AGE - Duration::from_secs(60);
        let set_old = || {
            std::fs::File::options()
                .write(true)
                .open(&img)
                .unwrap()
                .set_modified(old)
                .unwrap()
        };
        set_old();
        let line = json!({"type": "jagnar_user", "text": "see", "images": [{"name": "a.png", "file": "ab12.png"}]});
        m.db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'Old', 'claude-code', 'm', 'default', 'ended', 1, 1)",
                [&p.id],
            )
            .unwrap();
        // An unused image and no chat old enough: nothing removed, and the scan does not run.
        assert_eq!(
            call(&m, "agent_clean_up", json!({"days": 0, "keep": []})).unwrap(),
            json!(0)
        );
        assert!(img.exists());
        // The old chat showed it: removed with the chat.
        m.db.conn()
            .execute(
                "INSERT INTO session_events (session_id, seq, line) VALUES ('s1', 1, ?1)",
                [line.to_string()],
            )
            .unwrap();
        assert_eq!(
            call(&m, "agent_clean_up", json!({"days": 30, "keep": []})).unwrap(),
            json!(1)
        );
        assert!(!img.exists());
    }

    /// Step 58: an app that watches a chat handed over while it was away (the phone) is told at once where it goes on.
    #[test]
    fn a_watch_on_a_handed_over_session_names_the_session_the_chat_goes_on_in() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let p = projects::add(&m.db, &project.path().to_string_lossy()).unwrap();
        for (id, from) in [("s1", None), ("s2", Some("s1"))] {
            m.db.conn()
                .execute(
                    "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at,
                      continues_from) VALUES (?1, ?2, 'Chat', 'claude-code', 'm', 'default', 'idle', 1, 1, ?3)",
                    rusqlite::params![id, p.id, from],
                )
                .unwrap();
        }
        let old = call(
            &m,
            "agent_watch",
            json!({"sessionId": "s1", "onEvent": "w"}),
        )
        .unwrap();
        assert_eq!(old["continuedBy"]["id"], "s2", "{old}");
        let named = call(
            &m,
            "agent_watch",
            json!({"sessionId": "s1", "watchId": "k1", "onEvent": "w"}),
        )
        .unwrap();
        assert_eq!(named["continuedBy"]["id"], "s2", "{named}");
        let new = call(
            &m,
            "agent_watch",
            json!({"sessionId": "s2", "onEvent": "w"}),
        )
        .unwrap();
        assert!(new.get("continuedBy").is_none(), "{new}");
    }

    /// V1 See through the master's own command, as the voice calls it (a real look at this computer's screen).
    /// cargo test --lib master::tests::voice_see_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn voice_see_live() {
        let data = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let m = Master::open(data.path()).unwrap();
        let seen = call(
            &m,
            "voice_see",
            json!({"maxSide": 800, "windowsDeep": 1, "maxElements": 50}),
        )
        .unwrap();
        let screens = seen["screens"].as_array().unwrap();
        assert!(!screens.is_empty());
        assert!(
            screens[0]["png"].as_str().unwrap().starts_with("iVBOR"),
            "a PNG"
        );
        assert!(screens[0]["scale"].as_f64().unwrap() <= 1.0);
        assert!(
            seen["windows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["focused"] == true)
        );
        assert!(seen["elements"].as_array().unwrap().len() <= 50);
        println!(
            "{} screens, {} windows, {} parts, notes {}",
            screens.len(),
            seen["windows"].as_array().unwrap().len(),
            seen["elements"].as_array().unwrap().len(),
            seen["notes"]
        );
        // No pictures, no parts: only the windows.
        let bare = call(&m, "voice_see", json!({"maxSide": 0, "windowsDeep": 0})).unwrap();
        assert_eq!(bare["screens"][0]["png"], "");
        assert_eq!(bare["elements"].as_array().unwrap().len(), 0);
    }

    /// Live mode's commands reach the master through dispatch (the Mac test build 2026-12-24 said "does not know the
    /// command live_start": only voice_* names went to voice_cmd).
    #[test]
    fn live_mode_commands_are_answered_through_dispatch() {
        let data = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let m = Master::open(data.path()).unwrap();
        assert_eq!(
            call(&m, "live_state", json!({})).unwrap(),
            json!({"on": false, "paused": false})
        );
        assert_eq!(
            call(&m, "live_stop", json!({})).unwrap(),
            json!({"stopped": false})
        );
        assert_eq!(
            call(&m, "live_pause", json!({"on": true})).unwrap(),
            json!({"on": false, "paused": false})
        );
        // Without a Gemini key live_start says so (never "does not know the command").
        if crate::model_keys::keys("gemini").is_empty() {
            let e = call(&m, "live_start", json!({})).unwrap_err();
            assert!(!e.contains("does not know the command"), "{e}");
        }
    }

    /// PLAN-SEARCH: the web commands reach their code through the master (the Mac test build of 2026-12-25 said
    /// "does not know the command web_read").
    #[test]
    fn the_web_commands_are_answered_by_the_master() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let e = call(&m, "web_read", json!({"url": "http://127.0.0.1/"})).unwrap_err();
        assert!(!e.contains("does not know the command"), "{e}");
        let e = call(&m, "voice_status", json!({})).unwrap_err();
        assert!(e.contains("not on a server"), "{e}");
        assert_eq!(call(&m, "web_store_info", json!({})).unwrap()["pages"], 0);
        assert_eq!(
            call(&m, "web_store_clear", json!({})).unwrap()["searches"],
            0
        );
    }

    /// ma1: turning synced memory on makes the account the memory disk, whoever asks (not only the window).
    #[test]
    fn turning_synced_memory_on_makes_the_account_the_memory_disk() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        call(
            &m,
            "settings_set",
            json!({"values": {"memoryDisk": {"mode": "off", "folder": "F"}}}),
        )
        .unwrap();
        let _ = call(&m, "memory_account_on", json!({}));
        let s = call(&m, "settings_get", json!({})).unwrap();
        assert_eq!(s["memoryDisk"]["mode"], "account");
        assert_eq!(s["memoryDisk"]["auto"], true);
        assert_eq!(
            s["memoryDisk"]["folder"], "F",
            "the rest of the choice stays"
        );
    }

    #[test]
    fn keeps_unsaved_text_of_its_files_while_another_machine_is_shown() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let draft = json!({"projectId": id, "path": "a.js", "text": "let a = 2;", "hash": "h1"});
        call(&m, "drafts_put", json!({"projectId": id, "draft": draft})).unwrap();
        let list = call(&m, "drafts_list", json!({"projectId": id})).unwrap();
        assert_eq!(list[0]["text"], "let a = 2;");
        assert_eq!(list[0]["hash"], "h1");
        // A project this master does not have is refused.
        let other = json!({"projectId": "nope", "path": "a.js", "text": "x", "hash": ""});
        assert!(
            call(
                &m,
                "drafts_put",
                json!({"projectId": "nope", "draft": other})
            )
            .is_err()
        );
        call(&m, "drafts_drop", json!({"projectId": id, "path": "a.js"})).unwrap();
        assert_eq!(
            call(&m, "drafts_list", json!({"projectId": id})).unwrap(),
            json!([])
        );
    }

    // M8d: the helper waits for the app and This PC's master to end, then runs the installer quietly as an update.
    #[test]
    fn the_installer_helper_waits_for_both_programs_then_runs_the_update_quietly() {
        let master = Path::new(r"C:\Users\O'Neil\AppData\Local\Jagnar\jagnar-master.exe");
        let app = Path::new(r"C:\Users\O'Neil\AppData\Local\Jagnar\jagnar.exe");
        let setup = Path::new(r"C:\Data\updates\Jagnar_0.9.0_setup.exe");
        let s = installer_script(&[master, app], setup, false);
        assert!(
            s.starts_with(
                r"$p = @('C:\Users\O''Neil\AppData\Local\Jagnar\jagnar-master.exe', 'C:\Users\O''Neil\AppData\Local\Jagnar\jagnar.exe');"
            ),
            "{s}"
        );
        assert!(s.contains("Wait-Process -Timeout 60"), "{s}");
        assert!(
            s.ends_with(
                r"Start-Process -FilePath 'C:\Data\updates\Jagnar_0.9.0_setup.exe' -ArgumentList @('/S', '/UPDATE', '/R')"
            ),
            "{s}"
        );
        // No window was open: Jagnar comes back in the background.
        assert!(
            installer_script(&[master], setup, true)
                .ends_with("@('/S', '/UPDATE', '/R', '/ARGS', '--background')")
        );
    }

    // L2: the Linux helper waits for both programs, quoted, and puts the app into the home folder.
    #[test]
    fn the_linux_helper_waits_for_both_programs_and_installs_into_the_home_folder() {
        let master = Path::new("/usr/bin/jagnar-master");
        let app = Path::new("/usr/bin/jagnar");
        let tar = Path::new("/home/o'neil/.local/share/q/updates/Jagnar_0.9.0_linux.tar.gz");
        let home = Path::new("/home/o'neil");
        let s = linux_install_script(master, app, tar, false, home, true);
        assert!(
            s.contains("in '/usr/bin/jagnar-master'|'/usr/bin/jagnar') busy=1"),
            "{s}"
        );
        assert!(
            s.contains("lib='/home/o'\\''neil'/.local/lib/jagnar\n"),
            "{s}"
        );
        assert!(
            s.contains("tar -xzf '/home/o'\\''neil/.local/share/"),
            "{s}"
        );
        assert!(s.contains("dpkg-query -W -f='${Status}' jagnar"), "{s}");
        assert!(!s.contains('@'), "every name is filled in: {s}");
        assert!(s.contains("if true && "), "{s}");
        // No window was open: Jagnar comes back in the background; a test home never removes the system copy.
        let b = linux_install_script(master, app, tar, true, home, false);
        assert!(b.contains("\"$lib/jagnar\" --background </dev/null"), "{b}");
        assert!(b.contains("if false && "), "{b}");
    }

    // L2, run for real on Linux: the tarball goes in, the one before is kept, the menu entry and link are written, the
    // new app is started; a broken tarball changes nothing and starts the old app again.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_helper_puts_the_tarball_in_and_starts_the_new_app() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let started = h.join("started.txt");
        let program = |file: &Path, says: &str| {
            let text = format!("#!/bin/sh\necho \"{says} $*\" >> '{}'\n", started.display());
            std::fs::write(file, text).unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let build = h.join("build");
        std::fs::create_dir_all(&build).unwrap();
        program(&build.join("jagnar"), "new app");
        program(&build.join("jagnar-master"), "new master");
        std::fs::write(build.join("jagnar.png"), "png").unwrap();
        let tar = h.join("Jagnar_0.9.0_linux.tar.gz");
        let packed = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&tar)
            .arg("-C")
            .arg(&build)
            .args(["jagnar", "jagnar-master", "jagnar.png"])
            .status()
            .unwrap();
        assert!(packed.success());
        let lib = h.join(".local/lib/jagnar");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("jagnar"), "old").unwrap();
        let old_app = h.join("old-app");
        program(&old_app, "old app");
        let run = || {
            let master = Path::new("/nowhere/jagnar-master");
            let script = linux_install_script(master, &old_app, &tar, true, h, false);
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .status()
                .unwrap();
            // The started app runs in the background.
            std::thread::sleep(Duration::from_millis(500));
        };
        run();
        let prev = h.join(".local/lib/jagnar.prev/jagnar");
        assert_eq!(std::fs::read_to_string(prev).unwrap(), "old");
        assert!(lib.join("jagnar-master").is_file());
        let entry =
            std::fs::read_to_string(h.join(".local/share/applications/Jagnar.desktop")).unwrap();
        let exec = format!("Exec=\"{}/jagnar\" %u", lib.display());
        assert!(entry.contains(&exec), "{entry}");
        assert!(
            entry.contains("MimeType=x-scheme-handler/jagnar;"),
            "{entry}"
        );
        let link = std::fs::read_link(h.join(".local/bin/jagnar")).unwrap();
        assert_eq!(link, lib.join("jagnar"));
        assert!(
            h.join(".local/share/icons/hicolor/128x128/apps/jagnar.png")
                .is_file()
        );
        assert_eq!(
            std::fs::read_to_string(&started).unwrap(),
            "new app --background\n"
        );
        // A broken tarball: the install stays as it is and the old app starts again.
        std::fs::write(&tar, "not a tarball").unwrap();
        std::fs::remove_file(&started).unwrap();
        run();
        assert!(lib.join("jagnar-master").is_file());
        assert!(!h.join(".local/lib/jagnar.new").exists());
        assert_eq!(
            std::fs::read_to_string(&started).unwrap(),
            "old app --background\n"
        );
    }

    // s18: only an unpacked tarball folder (both programs, not installed, not a source build) is offered the install.
    #[test]
    fn an_unpacked_tarball_is_told_apart_from_installed_copies() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let folder = |p: &Path| {
            std::fs::create_dir_all(p).unwrap();
            std::fs::write(p.join("jagnar"), "app").unwrap();
            std::fs::write(p.join("jagnar-master"), "master").unwrap();
            p.join("jagnar")
        };
        let unpacked = folder(&home.join("Downloads/Jagnar"));
        assert_eq!(
            unpacked_copy(&unpacked, &home),
            Some(home.join("Downloads/Jagnar"))
        );
        let installed = folder(&home.join(".local/lib/jagnar"));
        assert_eq!(unpacked_copy(&installed, &home), None);
        let built = folder(&t.path().join("src/target/release"));
        assert_eq!(unpacked_copy(&built, &home), None);
        let lone = home.join("bin/jagnar");
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::write(&lone, "app").unwrap();
        assert_eq!(unpacked_copy(&lone, &home), None, "no master beside it");
        assert_eq!(unpacked_copy(Path::new("/usr/bin/jagnar"), &home), None);
    }

    // s18, run for real on Linux: the unpacked folder is copied in, with the menu entry, and started from there; the
    // unpacked folder stays.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_helper_copies_an_unpacked_folder_in() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let started = h.join("started.txt");
        let from = h.join("Downloads/Jagnar it's here");
        std::fs::create_dir_all(&from).unwrap();
        for (name, says) in [("jagnar", "installed app"), ("jagnar-master", "master")] {
            let file = from.join(name);
            let text = format!("#!/bin/sh\necho \"{says} $*\" >> '{}'\n", started.display());
            std::fs::write(&file, text).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let app = from.join("jagnar");
        let script = linux_copy_script(&from.join("jagnar-master"), &app, &from, false, h, false);
        let ran = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .status()
            .unwrap();
        assert!(ran.success());
        std::thread::sleep(Duration::from_millis(500));
        let lib = h.join(".local/lib/jagnar");
        assert!(lib.join("jagnar-master").is_file());
        assert!(from.join("jagnar").is_file(), "the unpacked folder stays");
        let entry =
            std::fs::read_to_string(h.join(".local/share/applications/Jagnar.desktop")).unwrap();
        assert!(
            entry.contains(&format!("Exec=\"{}/jagnar\" %u", lib.display())),
            "{entry}"
        );
        assert_eq!(
            std::fs::read_to_string(&started).unwrap(),
            "installed app \n"
        );
    }

    // s5: the service starts with no inherited handles, from a command line its own parser reads back as given.
    #[cfg(windows)]
    #[test]
    fn the_service_command_line_reads_back_as_given() {
        let q = |s: &str| String::from_utf16(&quote_arg(std::ffi::OsStr::new(s))).unwrap();
        assert_eq!(q("serve"), "serve");
        assert_eq!(
            q(r"C:\Program Files\Jagnar\jagnar-master.exe"),
            r#""C:\Program Files\Jagnar\jagnar-master.exe""#
        );
        assert_eq!(q(r"C:\My Data\"), r#""C:\My Data\\""#);
        assert_eq!(q(r#"a "b""#), r#""a \"b\"""#);
        assert_eq!(q(""), r#""""#);
    }

    // s1: the app's launch and its first This PC call each started a master on the same folder; only one may run.
    #[test]
    fn a_second_master_on_the_same_folder_leaves_it_to_the_first() {
        let data = tempfile::tempdir().unwrap();
        let first = take_lock(data.path()).unwrap();
        assert!(first.is_some());
        assert!(held(data.path()));
        std::fs::write(service_file(data.path()), "first").unwrap();
        // The second ends at once, without opening the data or writing its own address.
        serve_core(data.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(service_file(data.path())).unwrap(),
            "first"
        );
        assert!(!data.path().join("jagnar.db").exists());
        // start_this_pc leaves a starting master alone (no second spawn, its address kept).
        start_this_pc(data.path()).unwrap();
        assert!(service_file(data.path()).exists());
        drop(first);
        // ST4: on Unix the lock belongs to the open file, which a child another test is starting at that moment
        // shares until its exec closes it; the lock is free a few milliseconds later (failed 2 of 10 runs on the Mac).
        let freed = (0..200).any(|_| {
            let free = !held(data.path());
            if !free {
                std::thread::sleep(Duration::from_millis(10));
            }
            free
        });
        assert!(freed);
    }

    // M5c part 2: a terminal, pipe or port opened on a server through this master is noted with the connection that
    // asked (by the server's path and its id there), so it is closed there when that connection ends; anything else
    // passed on is not noted.
    #[test]
    fn what_a_passed_on_call_opened_is_noted_with_the_asking_connection() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let opened = Mutex::new(HashSet::new());
        let call = |cmd: &str| json!({"master": "vps", "via": ["box"], "cmd": cmd, "args": {}});
        m.note_forwarded(&call("term_spawn"), &json!("t-1"), &opened);
        m.note_forwarded(&call("pipe_start"), &json!("pipe-2"), &opened);
        m.note_forwarded(&call("projects_list"), &json!("x"), &opened);
        m.note_forwarded(&call("term_spawn"), &json!(null), &opened);
        let mut got: Vec<(String, String)> = opened
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| server_cmds::forwarded(e).map(|(k, i)| (k.to_string(), i.to_string())))
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                ("vps/box".to_string(), "pipe-2".to_string()),
                ("vps/box".to_string(), "t-1".to_string())
            ]
        );
        assert!(server_cmds::forwarded("t-1").is_none());
        // Closing one whose way is gone, or along a connection still there, is no harm.
        m.close_forwarded("vps/box", "t-1");
        m.remotes
            .add_idle("vps", json!({"machineId": "v", "forwards": true}));
        m.close_forwarded("vps/box", "pipe-2");
    }

    // Migration M3b: a master keeps its own server list and answers the window's servers_* and remote_* calls.
    #[test]
    fn keeps_its_own_server_list_and_answers_remote_calls() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let vps = json!({"id": "v1", "name": "VPS", "target": "root@203.0.113.5", "program": "jagnar-master",
            "identity": "", "autoConnect": false});
        call(&m, "servers_save", json!({"server": vps})).unwrap();
        let local = json!({"id": "l1", "name": "", "target": "local", "program": "", "identity": "",
            "autoConnect": true});
        // Kept before the master refused it (an older build, or This PC's list copied in).
        crate::servers::save(&m.db, &local).unwrap();
        let kept = call(&m, "servers_list", json!({})).unwrap();
        assert_eq!(kept["servers"][0]["name"], "VPS");
        assert_eq!(kept["servers"].as_array().unwrap().len(), 2);
        // Nothing connected yet: every server is off, and calls to one say so.
        let states = call(&m, "remote_states", json!({})).unwrap();
        assert_eq!(states["v1"]["state"], "off");
        assert_eq!(call(&m, "remote_list", json!({})).unwrap(), json!([]));
        let e = call(
            &m,
            "remote_call",
            json!({"master": "v1", "cmd": "hello", "args": {}}),
        )
        .unwrap_err();
        assert!(e.contains("Not connected"), "{e}");
        // Migration M3c: a call that already passed this machine is a loop; a path longer than three machines below
        // the window is refused; both before anything is sent on.
        let hello = call(&m, "hello", json!({})).unwrap();
        assert_eq!(hello["forwards"], true);
        let me = hello["machineId"].clone();
        let e = call(
            &m,
            "remote_call",
            json!({"master": "v1", "seen": ["pc", me], "cmd": "hello", "args": {}}),
        )
        .unwrap_err();
        assert_eq!(e, crate::remote::a_loop());
        // Finding n3: a server whose hello is not in yet is connecting, never on with nothing known of it.
        m.remotes.add_idle("v1", Value::Null);
        assert_eq!(
            call(&m, "remote_states", json!({})).unwrap()["v1"],
            json!({"state": "connecting"})
        );
        m.remotes.disconnect("v1");
        let e = call(
            &m,
            "remote_call",
            json!({"master": "v1", "via": ["x", "y"], "seen": ["pc"], "cmd": "hello", "args": {}}),
        )
        .unwrap_err();
        assert_eq!(e, crate::remote::too_deep());
        let e = call(
            &m,
            "remote_call",
            json!({"master": "v1", "via": ["x"], "seen": ["pc"], "cmd": "hello", "args": {}}),
        )
        .unwrap_err();
        assert!(e.contains("Not connected"), "{e}");
        // A desktop's test master next to the app is not a machine a master reaches onward: not kept (finding s1),
        // and one kept before is refused with why.
        let e = call(
            &m,
            "servers_save",
            json!({"server": {"id": "l2", "target": "local"}}),
        )
        .unwrap_err();
        assert!(e.contains("works only in the app"), "{e}");
        let e = call(&m, "remote_connect", local.clone()).unwrap_err();
        assert!(e.contains("over SSH or through the relay"), "{e}");
        let states = call(&m, "remote_watch", json!({})).unwrap();
        assert_eq!(states["l1"]["state"], "error");
        // The start-up connect tries it too, and keeps it away with the same reason.
        m.connect_away_servers();
        assert_eq!(
            call(&m, "remote_states", json!({})).unwrap()["l1"]["state"],
            "error"
        );
        // A relay server without its pairing key here.
        let paired = json!({"id": "p1", "name": "", "target": "relay", "autoConnect": false,
            "relay": {"url": "wss://relay.example", "masterId": "m", "pairing": "abc123"}});
        let e = call(&m, "remote_connect", paired).unwrap_err();
        assert!(e.contains("pairing is missing"), "{e}");
        assert!(call(&m, "remote_unpair", json!({"pairing": "../x"})).is_err());
        // Removed: out of the list, and its reason with it.
        assert_eq!(
            call(&m, "servers_remove", json!({"id": "l1"})).unwrap(),
            json!(true)
        );
        assert_eq!(
            call(&m, "servers_remove", json!({"id": "l1"})).unwrap(),
            json!(false)
        );
        let states = call(&m, "remote_states", json!({})).unwrap();
        assert!(states.get("l1").is_none());
        call(&m, "remote_disconnect", json!({"id": "v1"})).unwrap();
        assert!(
            call(&m, "remote_nothing", json!({}))
                .unwrap_err()
                .contains("does not know the command")
        );
    }

    // Live run 2026-12-07: a chat's sign_in act reached the master as screen_sign_in, which sat in the voice's table
    // but only voice_ commands were sent there ("does not know the command screen_sign_in"). With no site it stops
    // before any look at the screen.
    #[test]
    fn a_chats_sign_in_reaches_the_voices_table() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let e = call(&m, "screen_sign_in", json!({"site": "", "field": "user"})).unwrap_err();
        assert!(!e.contains("does not know the command"), "{e}");
        // A test master is no desktop, so the voice's table answers that; a desktop one wants the site.
        assert!(e.contains("site") || e.contains("only on a desktop"), "{e}");
    }

    // Finding z2: a server disconnected on purpose is not connected again every minute, until a connect asks for it.
    #[test]
    fn a_server_disconnected_on_purpose_stays_off_until_connected_again() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        // A relay server without its pairing key fails at once, so each try leaves its reason.
        let paired = json!({"id": "p1", "name": "", "target": "relay", "autoConnect": true,
            "relay": {"url": "wss://relay.example", "masterId": "m", "pairing": "abc123"}});
        call(&m, "servers_save", json!({"server": paired.clone()})).unwrap();
        let state =
            |m: &Master| call(m, "remote_states", json!({})).unwrap()["p1"]["state"].clone();
        m.connect_away_servers();
        assert_eq!(state(&m), "error");
        // A restart's disconnect (no held): the minute's retry tries it again.
        call(&m, "remote_disconnect", json!({"id": "p1"})).unwrap();
        m.connect_away_servers();
        assert_eq!(state(&m), "error");
        // On purpose: left alone, and its "connect by itself" setting is unchanged.
        call(&m, "remote_disconnect", json!({"id": "p1", "held": true})).unwrap();
        m.connect_away_servers();
        assert_ne!(state(&m), "error");
        let kept = call(&m, "servers_list", json!({})).unwrap();
        assert_eq!(kept["servers"][0]["autoConnect"], true);
        // Connected again on purpose: the hold goes, and the retry tries it again.
        assert!(call(&m, "remote_connect", paired).is_err());
        call(&m, "remote_disconnect", json!({"id": "p1"})).unwrap();
        m.connect_away_servers();
        assert_eq!(state(&m), "error");
    }

    // Migration M3b: the terminal client reaches the running service with the window's own commands.
    #[test]
    fn the_terminal_lists_adds_and_removes_through_the_service() {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path().to_path_buf();
        let master = Master::open(&dir).unwrap().shared();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            service_file(&dir),
            json!({"port": port, "token": "t", "pid": std::process::id()}).to_string(),
        )
        .unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let master = master.clone();
                std::thread::spawn(move || {
                    let w = stream.try_clone().unwrap();
                    let mut r = BufReader::new(stream);
                    let mut first = String::new();
                    r.read_line(&mut first).unwrap();
                    handle_connection(master, r, Arc::new(Mutex::new(Box::new(w))));
                });
            }
        });
        let save = json!({"server": {"id": "a", "name": "Shop", "target": "deploy@shop", "autoConnect": false}});
        cli::call(&dir, "servers_save", save).unwrap();
        servers_cli(&dir, &["list".to_string()]).unwrap();
        let got = cli::call(&dir, "servers_list", json!({})).unwrap();
        assert_eq!(got["servers"][0]["name"], "Shop");
        // A name another machine has is refused before anything is kept.
        let e = servers_cli(
            &dir,
            &["add", "root@other", "--name", "shop"].map(String::from),
        )
        .unwrap_err();
        assert!(e.contains("already named"), "{e}");
        servers_cli(&dir, &["remove".to_string(), "SHOP".to_string()]).unwrap();
        let got = cli::call(&dir, "servers_list", json!({})).unwrap();
        assert_eq!(got["servers"], json!([]));
        assert!(servers_cli(&dir, &["remove".to_string(), "Shop".to_string()]).is_err());
    }

    // 24z3 step 3, f1: the window's "+" on a shown server picks a folder there through this master's folder list.
    #[test]
    fn lists_its_folders_for_the_windows_folder_picker() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("shop")).unwrap();
        std::fs::write(folder.path().join("notes.txt"), "").unwrap();
        let m = Master::open(data.path()).unwrap();
        let found = call(
            &m,
            "dirs_list",
            json!({"path": folder.path().to_string_lossy()}),
        )
        .unwrap();
        assert_eq!(found["dirs"].as_array().unwrap().len(), 1);
        assert_eq!(found["dirs"][0]["name"], "shop");
        let shop = found["dirs"][0]["path"].as_str().unwrap().to_string();
        let p = call(&m, "projects_add", json!({"path": shop})).unwrap();
        assert_eq!(p["name"], "shop");
        assert!(call(&m, "dirs_list", json!({"path": ""})).unwrap()["path"].is_string());
    }

    #[test]
    fn answers_the_same_commands_as_the_window() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join("cart.php"),
            "<?php\nfunction total() {}\n",
        )
        .unwrap();
        let m = Master::open(data.path()).unwrap();
        let hello = call(&m, "hello", json!({})).unwrap();
        assert_eq!(hello["name"], "Jagnar master");
        // Its lasting id: the same after it opens again on the same data folder.
        let id = hello["machineId"].as_str().unwrap().to_string();
        assert_eq!(id, crate::machine::lasting_id(data.path()));
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let list = call(&m, "projects_list", json!({})).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 1);
        let entries = call(&m, "files_list_dir", json!({"projectId": id, "path": ""})).unwrap();
        assert_eq!(entries[0]["name"], "cart.php");
        let file = call(
            &m,
            "files_read",
            json!({"projectId": id, "path": "cart.php"}),
        )
        .unwrap();
        let hash = file["hash"].as_str().unwrap();
        call(
            &m,
            "files_write",
            json!({"projectId": id, "path": "cart.php", "text": "<?php\nfunction sum() {}\n", "expectedHash": hash}),
        )
        .unwrap();
        let found = call(&m, "index_find", json!({"projectId": id, "query": "sum"})).unwrap();
        assert_eq!(found[0]["line"], 2);
        let st = call(&m, "git_status", json!({"projectId": id})).unwrap();
        assert_eq!(st["is_repo"], false);
        assert!(call(&m, "files_read", json!({"projectId": "nope", "path": "x"})).is_err());
        assert!(
            call(&m, "no_such_command", json!({}))
                .unwrap_err()
                .contains("does not know")
        );
    }

    // R2e part 2: the Plan view of a master project found no task list ("does not know the command files_markdown"),
    // and its plan data (holds, picks, run settings) went to this computer, where the master's runner never reads it.
    #[test]
    fn answers_the_plan_views_file_and_plan_data_commands() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join("PLAN-M.md"),
            "## Step 1\n- [ ] 1a. Add cat\n",
        )
        .unwrap();
        std::fs::write(project.path().join("a.js"), "cat catalog\n").unwrap();
        let m = Master::open(data.path()).unwrap();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();

        let md = call(&m, "files_markdown", json!({"projectId": id})).unwrap();
        assert!(
            md.as_array().unwrap().iter().any(|f| f == "PLAN-M.md"),
            "{md}"
        );
        // PLAN-LIVE-VIEW step 5: the plans alone, and a plan read again unchanged comes without its text.
        assert_eq!(
            call(&m, "files_plans", json!({"projectId": id})).unwrap(),
            json!(["PLAN-M.md"])
        );
        let read = call(
            &m,
            "files_read",
            json!({"projectId": id, "path": "PLAN-M.md"}),
        )
        .unwrap();
        let h = read["hash"].as_str().unwrap();
        let again = call(
            &m,
            "files_read",
            json!({"projectId": id, "path": "PLAN-M.md", "unlessHash": h}),
        )
        .unwrap();
        assert_eq!(again, json!({"hash": h, "same": true}));
        let other = call(
            &m,
            "files_read",
            json!({"projectId": id, "path": "PLAN-M.md", "unlessHash": "old"}),
        )
        .unwrap();
        assert!(other["text"].as_str().unwrap().contains("Add cat"));
        for (n, file) in [(1, "PLAN-M.md"), (2, "PLAN-M.md"), (3, "OTHER.md")] {
            call(
                &m,
                "runs_save",
                json!({"projectId": id, "id": format!("r{n}"), "file": file, "status": "done", "data": "{}"}),
            )
            .unwrap();
        }
        let runs = call(
            &m,
            "runs_list",
            json!({"projectId": id, "file": "PLAN-M.md", "limit": 1}),
        )
        .unwrap();
        assert_eq!(runs.as_array().unwrap().len(), 1);
        assert_eq!(runs[0]["file"], "PLAN-M.md");
        assert_eq!(
            call(&m, "runs_list", json!({"projectId": id}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let changed = call(
            &m,
            "files_changed_since",
            json!({"projectId": id, "sinceMs": 0}),
        )
        .unwrap();
        assert!(
            changed.as_array().unwrap().iter().any(|f| f == "a.js"),
            "{changed}"
        );
        call(
            &m,
            "files_log_append",
            json!({"projectId": id, "path": ".jagnar/plan-logs/PLAN-M/1a.md", "text": "tried once\n"}),
        )
        .unwrap();
        let log =
            std::fs::read_to_string(project.path().join(".jagnar/plan-logs/PLAN-M/1a.md")).unwrap();
        assert!(log.contains("tried once"));

        // Search with the window's options (whole words), then replace with them.
        let opts = json!({"regex": false, "caseSensitive": true, "wholeWord": true});
        let found = call(
            &m,
            "files_search",
            json!({"projectId": id, "query": "cat", "regex": false, "caseSensitive": true, "options": opts}),
        )
        .unwrap();
        assert_eq!(
            found["matches"].as_array().unwrap().len(),
            2,
            "whole word 'cat' once in a.js and once in PLAN-M.md: {found}"
        );
        let done = call(
            &m,
            "files_replace",
            json!({"projectId": id, "query": "cat", "options": opts, "replacement": "dog", "paths": ["a.js"]}),
        )
        .unwrap();
        assert_eq!(done["replacements"], 1);
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.js")).unwrap(),
            "dog catalog\n"
        );

        // Plan data lives in the master's own database, where its runner reads it.
        let hold = json!({"holds": {"1a": "wait"}});
        call(
            &m,
            "plan_data_set",
            json!({"projectId": id, "file": "PLAN-M.md", "kind": "run", "value": hold}),
        )
        .unwrap();
        assert_eq!(
            crate::plan_data::get(&m.db, &id, "PLAN-M.md", crate::plan_data::Kind::Run).unwrap(),
            Some(hold.clone())
        );
        let all = call(&m, "plan_data_list", json!({})).unwrap();
        assert_eq!(all[0]["project_id"], id);
        assert_eq!(all[0]["value"], hold);
        call(
            &m,
            "plan_data_set",
            json!({"projectId": id, "file": "PLAN-M.md", "kind": "run", "value": null}),
        )
        .unwrap();
        assert_eq!(call(&m, "plan_data_list", json!({})).unwrap(), json!([]));
    }

    #[test]
    fn says_where_it_keeps_secrets_and_only_for_its_projects() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        assert_eq!(
            call(&m, "secrets_store", json!({})).unwrap(),
            json!(crate::secrets::kind())
        );
        for cmd in [
            "secrets_names",
            "secrets_set",
            "secrets_remove",
            "secrets_copy",
        ] {
            let args = json!({"projectId": "not-a-project", "name": "DB_PASSWORD", "value": "x",
                "fromProjectId": "not-a-project", "fromName": "DB_PASSWORD"});
            assert!(call(&m, cmd, args).is_err(), "{cmd}");
        }
    }

    #[test]
    fn answers_the_machine_and_its_setup() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let info = call(&m, "machine_info", json!({})).unwrap();
        assert!(info["ramGb"].as_f64().is_some(), "{info}");
        call(&m, "machine_room", json!({})).unwrap();
        assert!(call(&m, "setup_tools", json!({})).unwrap()["os"].is_string());
        call(&m, "jagnar_usage", json!({})).unwrap();
        let e = call(&m, "setup_install_plan", json!({"tool": "rm"})).unwrap_err();
        assert_eq!(e, "Jagnar does not install that.");
        let e = call(
            &m,
            "setup_install_start",
            json!({"tool": "rm", "onEvent": "t1"}),
        )
        .unwrap_err();
        assert!(!e.contains("does not know"), "{e}");
    }

    #[test]
    fn answers_its_own_backups_and_shows_its_data_folder() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let d = data.path();
        let loc = call(&m, "data_location_info", json!({})).unwrap();
        assert_eq!(loc["fixed"], true);
        assert_eq!(loc["current"], d.to_string_lossy().as_ref());

        // On by default, in its own default folder (never the desktop app's); nothing is written there here.
        let i = call(&m, "backups_info", json!({})).unwrap();
        let def = backups_default().to_string_lossy().into_owned();
        assert_eq!(
            (i["dir"].as_str(), i["defaultDir"].as_str()),
            (Some(def.as_str()), Some(def.as_str()))
        );
        assert_eq!(
            (i["off"].as_bool(), i["custom"].as_bool()),
            (Some(false), Some(false))
        );
        let expected = if cfg!(any(windows, target_os = "macos")) {
            "Jagnar master backups"
        } else {
            "jagnar-backups"
        };
        assert!(def.contains(expected), "{def}");
        assert_ne!(backups_default(), crate::backups::default_dir(false));
        assert_ne!(backups_default(), crate::backups::default_dir(true));

        let dest = tempfile::tempdir().unwrap();
        let folder = dest.path().join("b").to_string_lossy().into_owned();
        call(&m, "backups_set", json!({"folder": folder, "off": false})).unwrap();
        let made = call(&m, "backups_now", json!({})).unwrap();
        let i = call(&m, "backups_info", json!({})).unwrap();
        assert_eq!(i["backups"].as_array().unwrap().len(), 1, "{i}");
        call(&m, "backups_restore", json!({"path": made})).unwrap();
        assert_eq!(
            call(&m, "backups_info", json!({})).unwrap()["restore"],
            made
        );
        call(&m, "backups_cancel_restore", json!({})).unwrap();
        call(&m, "backups_remove", json!({"path": made})).unwrap();
        let busy = call(&m, "master_busy", json!({})).unwrap();
        assert_eq!(
            (busy["agents"].as_u64(), busy["runs"].as_u64()),
            (Some(0), Some(0))
        );
        assert_eq!(call(&m, "agents_working", json!({})).unwrap(), 0);
        call(&m, "backups_set", json!({"folder": "", "off": false})).unwrap();
    }

    #[test]
    fn answers_the_models_page_with_its_own_keys() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        assert_eq!(
            call(&m, "model_key_store", json!({})).unwrap(),
            json!(crate::model_keys::kind())
        );
        // A key in the master's environment counts (a name no other test uses).
        let name = crate::model_keys::env_name("d1master-env");
        // SAFETY: no other test reads or writes this variable.
        unsafe { std::env::set_var(&name, "k2") };
        assert_eq!(
            call(&m, "model_key_has", json!({"endpoint": "d1master-env"})).unwrap(),
            json!(true)
        );
        unsafe { std::env::remove_var(&name) };
        assert_eq!(
            call(&m, "model_key_has", json!({"endpoint": "d1master-env"})).unwrap(),
            json!(false)
        );
        assert_eq!(
            call(&m, "brain_records", json!({})).unwrap()["models"],
            json!({})
        );
        // Known commands: a bad endpoint is the endpoint's error, never "does not know the command".
        for cmd in [
            "models_list",
            "model_probe",
            "model_key_check",
            "local_server_status",
            "local_server_start",
            "local_server_running",
            "local_server_stop",
            "ollama_pull",
        ] {
            let e = call(&m, cmd, json!({"endpoint": {"id": "x"}})).unwrap_err();
            assert!(!e.contains("does not know"), "{cmd}: {e}");
        }
        #[cfg(not(feature = "desktop"))]
        {
            let e = call(
                &m,
                "model_key_set",
                json!({"endpoint": "openrouter", "key": "k"}),
            )
            .unwrap_err();
            assert!(e.contains("JAGNAR_KEY_OPENROUTER"), "{e}");
        }
    }

    #[test]
    fn answers_memory_disk_and_agent_setup_on_its_own_machine() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        assert!(!m.app_data);
        // Known commands (24z3 D6): any problem is the command's own, never "does not know the command".
        let args = json!({"provider": "claude", "id": "nothing", "sessionId": "none", "days": 0, "keep": []});
        for cmd in [
            "memory_disk_device",
            "memory_disk_status",
            "memory_disk_passphrase_saved",
            "memory_disk_passphrase_set",
            "memory_disk_sync",
            "memory_disk_versions",
            "memory_disk_restore",
            "agent_config_list",
            "agent_config_read",
            "agent_config_write",
            "agent_configure",
            "agent_clean_up",
        ] {
            if let Err(e) = call(&m, cmd, args.clone()) {
                assert!(!e.contains("does not know the command"), "{cmd}: {e}");
            }
        }
        // The master's own disk is the one its settings name: none yet, said by its sync and kept for the window.
        let e = call(&m, "memory_disk_sync", json!({})).unwrap_err();
        assert!(e.contains("Choose where"), "{e}");
        let st = call(&m, "memory_disk_status", json!({})).unwrap();
        assert_eq!(st["error"], json!(e));
        assert_eq!(
            call(&m, "memory_disk_versions", json!({})).unwrap(),
            json!([])
        );
        // Its device id is its own, the same when asked again.
        let a = call(&m, "memory_disk_device", json!({})).unwrap();
        assert_eq!(a, call(&m, "memory_disk_device", json!({})).unwrap());
        assert_eq!(
            call(&m, "agent_clean_up", json!({"days": 0, "keep": []})).unwrap(),
            json!(0)
        );
    }

    #[test]
    fn answers_memory_entries_from_its_own_memory() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        // 24z3 D7: list, save, search, slice and delete work on this master's own memory.
        assert_eq!(
            call(
                &m,
                "memory_list",
                json!({"project": null, "suggested": true})
            )
            .unwrap(),
            json!([])
        );
        let saved = call(
            &m,
            "memory_save",
            json!({"entry": {"kind": "fact", "title": "Master memory test fact", "body": "kept on the master"}}),
        )
        .unwrap();
        let id = saved["id"].as_str().unwrap().to_string();
        assert!(!id.is_empty());
        let listed = call(
            &m,
            "memory_list",
            json!({"project": null, "suggested": false}),
        )
        .unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 1);
        let found = call(
            &m,
            "memory_search",
            json!({"project": null, "query": "master memory"}),
        )
        .unwrap();
        assert_eq!(found[0]["id"], json!(id));
        let slice = call(
            &m,
            "memory_slice",
            json!({"project": null, "query": "master memory", "budget": 4000, "count": false}),
        )
        .unwrap();
        assert!(
            slice.to_string().contains("Master memory test fact"),
            "{slice}"
        );
        // PM a + c: an owner's answer about a project is kept once per title and read back as lines.
        let mut kept = Value::Null;
        for body in [
            "https://shop.example.test/",
            "https://shop.example.test/new/",
        ] {
            kept = call(
                &m,
                "memory_keep",
                json!({"project": "p9", "title": "Test site", "body": body}),
            )
            .unwrap();
        }
        assert_eq!(
            call(&m, "memory_lines", json!({"project": "p9"})).unwrap(),
            json!([
                "[fact] Test site: https://shop.example.test/new/",
                "[fact] Master memory test fact: kept on the master"
            ]),
            "the project's own first, then the account's"
        );
        call(&m, "memory_delete", json!({"id": kept["id"]})).unwrap();
        call(&m, "memory_delete", json!({"id": id})).unwrap();
        assert_eq!(
            call(
                &m,
                "memory_list",
                json!({"project": null, "suggested": true})
            )
            .unwrap(),
            json!([])
        );
    }

    #[test]
    fn a_master_on_the_apps_own_data_is_this_pc() {
        let data = tempfile::tempdir().unwrap();
        assert!(!on_app_data(data.path()));
        mark_app_data(data.path());
        mark_app_data(data.path());
        assert!(on_app_data(data.path()));
        let m = Master::open(data.path()).unwrap().shared();
        assert!(m.app_data);
        // M4b: This PC's start-up list is its master's to start now (the app no longer starts it).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let item = json!({"id": "proxy", "name": "proxy", "command": "no-such-program-xyz", "waitFor": addr, "enabled": true});
        call(&m, "settings_set", json!({"values": {"startup": [item]}})).unwrap();
        m.start_own();
        let st = call(&m, "startup_status", json!({})).unwrap();
        assert_eq!(st[0]["id"], "proxy", "{st}");
        m.startup.stop_all();
        // M5c part 2: This PC's list keeps the window's own test master and remote access ("local", "self"), and
        // its start-up connect never tries them (the window reaches them itself); its other servers it does.
        let local = json!({"id": "l1", "name": "", "target": "local", "program": "", "identity": "",
            "autoConnect": true});
        call(&m, "servers_save", json!({"server": local})).unwrap();
        let vps = json!({"id": "v1", "name": "", "target": "relay", "autoConnect": true,
            "relay": {"url": "wss://relay.example", "masterId": "m", "pairing": "m5c-part2-missing"}});
        call(&m, "servers_save", json!({"server": vps})).unwrap();
        m.connect_away_servers();
        let states = call(&m, "remote_states", json!({})).unwrap();
        assert_eq!(states["l1"]["state"], "off", "{states}");
        assert_eq!(states["v1"]["state"], "error", "{states}");
        // Its backups are the app's: the app's folder (not the master's own), as the app made them before M4b.
        let (_, folder) = backup_place(data.path(), true);
        assert_eq!(
            folder,
            crate::backups::default_dir(crate::data_location::from_source())
        );
        // ba1: Settings → Backups shows and lists that same folder (it showed the master's own).
        let i = call(&m, "backups_info", json!({})).unwrap();
        assert_eq!(i["defaultDir"], folder.to_string_lossy().as_ref(), "{i}");
        let (web, folder) = backup_place(data.path(), false);
        assert_eq!((web, folder), (None, backups_default()));
    }

    #[test]
    fn m4b_the_app_reaches_this_pcs_master_and_hears_its_inbox() {
        let data = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        // Not running: the call says so after its wait instead of starting a second master.
        let missing = tempfile::tempdir().unwrap();
        let started = Instant::now();
        assert!(this_pc_call(missing.path(), "hello", json!({})).is_err());
        assert!(started.elapsed() >= Duration::from_secs(9));
        let m = Master::open(data.path()).unwrap().shared();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = "t0";
        std::fs::write(
            service_file(data.path()),
            json!({"port": port, "token": token, "pid": std::process::id()}).to_string(),
        )
        .unwrap();
        let server = m.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let master = server.clone();
                std::thread::spawn(move || {
                    let write_half = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    let hello: Value = serde_json::from_str(&first).unwrap();
                    assert_eq!(hello["token"], "t0");
                    handle_connection(master, reader, Arc::new(Mutex::new(Box::new(write_half))));
                });
            }
        });
        let st = this_pc_call(data.path(), "startup_status", json!({})).unwrap();
        assert_eq!(st, json!([]));
        assert!(this_pc_call(data.path(), "startup_start", json!({"items": "nonsense"})).is_err());
        // A change the master makes reaches the app's follower, in the app's event payload.
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = data.path().to_path_buf();
        std::thread::spawn(move || {
            follow_this_pc_inbox(
                &dir,
                || true,
                move |v| {
                    let _ = tx.send(v);
                },
            )
        });
        let item = json!({"kind": "test", "title": "Test note"});
        let deadline = Instant::now() + Duration::from_secs(10);
        let got = loop {
            call(&m, "inbox_add", json!({"item": item})).unwrap();
            if let Ok(v) = rx.recv_timeout(Duration::from_millis(300)) {
                break v;
            }
            assert!(Instant::now() < deadline, "no Inbox change heard");
        };
        assert_eq!(got["change"], "add");
    }

    #[test]
    fn m4c_this_pcs_master_reaches_the_apps_windows() {
        // M5b: the tray is the watcher's (it starts the core as its own program, so it is driven live, not here); the
        // core on the app's data answers.
        let data = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let dir = data.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = serve_core(&dir);
        });
        let hello = this_pc_call(data.path(), "hello", json!({})).unwrap();
        assert_eq!(hello["name"], "Jagnar master");
        // The app's link hears the tray's "Open Jagnar" (a running app shows its window, no second app starts).
        let m = Master::open(data.path()).unwrap().shared();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let other = tempfile::tempdir().unwrap();
        mark_app_data(other.path());
        std::fs::write(
            service_file(other.path()),
            json!({"port": port, "token": "t1", "pid": std::process::id()}).to_string(),
        )
        .unwrap();
        let server = m.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let master = server.clone();
                std::thread::spawn(move || {
                    let write_half = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    handle_connection(master, reader, Arc::new(Mutex::new(Box::new(write_half))));
                });
            }
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let link_dir = other.path().to_path_buf();
        std::thread::spawn(move || {
            follow_this_pc_app(
                &link_dir,
                || true,
                move |v| {
                    let _ = tx.send(v);
                },
            );
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while m.app_links.reach(&json!({"do": "wait"})) == 0 {
            assert!(Instant::now() < deadline, "the app's link did not come");
            std::thread::sleep(Duration::from_millis(100));
        }
        m.open_app();
        let mut asked = Vec::new();
        while let Ok(v) = rx.recv_timeout(Duration::from_secs(5)) {
            asked.push(v["do"].as_str().unwrap_or("").to_string());
            if asked.contains(&"show".to_string()) {
                break;
            }
        }
        assert!(asked.contains(&"show".to_string()), "{asked:?}");
        // A link whose connection ended counts no more (Open then starts the app), even before a write fails.
        let ended = Master::open(other.path()).unwrap().shared();
        let input = std::io::Cursor::new(
            format!(
                "{}\n",
                json!({"id": 1, "cmd": "app_follow", "args": {"onEvent": "follow"}})
            )
            .into_bytes(),
        );
        handle_connection(
            ended.clone(),
            input,
            Arc::new(Mutex::new(Box::new(std::io::sink()))),
        );
        assert_eq!(ended.app_links.reach(&json!({"do": "wait"})), 0);
        // Another master never starts at sign-in.
        let plain = tempfile::tempdir().unwrap();
        let pm = Master::open(plain.path()).unwrap().shared();
        assert_eq!(call(&pm, "sign_in_start", json!({})).unwrap(), json!(false));
        assert!(call(&pm, "sign_in_start_set", json!({"on": true})).is_err());
        assert_eq!(call(&pm, "app_follow", json!({})).unwrap()["tray"], false);
    }

    #[test]
    fn m5a_a_master_starting_stops_what_its_last_life_left_running() {
        let status = |dir: &Path| -> String {
            let db = Db::open(&dir.join("jagnar.db")).unwrap();
            db.conn()
                .query_row("SELECT status FROM plan_runs WHERE id = 'r1'", [], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        for app_data in [true, false] {
            let data = tempfile::tempdir().unwrap();
            let project = tempfile::tempdir().unwrap();
            {
                let db = Db::open(&data.path().join("jagnar.db")).unwrap();
                let p = crate::projects::add(&db, &project.path().to_string_lossy()).unwrap();
                runs::save(&db, &p.id, "r1", "PLAN.md", "running", "{\"steps\":[]}").unwrap();
            }
            if app_data {
                mark_app_data(data.path());
            }
            let _m = Master::open(data.path()).unwrap();
            // M5a: This PC's runs are its master's too (no app core runs them any more), so either way what the last
            // life left running is stopped.
            assert_eq!(status(data.path()), "stopped", "app data: {app_data}");
        }
    }

    #[test]
    fn answers_omniroute_on_its_own_machine() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        // Known commands: a bad endpoint gets the endpoint's error, never "does not know the command".
        for cmd in [
            "omniroute_connect",
            "omniroute_connections",
            "omniroute_catalog",
            "omniroute_add_key",
            "omniroute_test",
            "omniroute_remove",
            "omniroute_sign_in",
            "omniroute_make_combo",
        ] {
            let e = call(&m, cmd, json!({"endpoint": {"id": "x"}})).unwrap_err();
            assert!(!e.contains("does not know"), "{cmd}: {e}");
        }
        // Its own settings say Jagnar does not run OmniRoute there: nothing to watch.
        let mut off = serde_json::Map::new();
        off.insert("brain".into(), json!({"omniAssist": false}));
        crate::settings::set_many(&m.db, &off).unwrap();
        assert_eq!(call(&m, "omniroute_look", json!({})).unwrap(), Value::Null);
        #[cfg(not(feature = "desktop"))]
        {
            let ep =
                json!({"id": "omniroute", "kind": "openai", "url": "http://localhost:20128/v1"});
            let e = call(&m, "omniroute_connect", json!({"endpoint": ep})).unwrap_err();
            assert!(e.contains("JAGNAR_KEY_OMNIROUTE"), "{e}");
            let e = call(
                &m,
                "omniroute_sign_in",
                json!({"endpoint": ep, "provider": "antigravity"}),
            )
            .unwrap_err();
            assert_eq!(e, "panel");
        }
    }

    #[test]
    fn starts_its_own_start_up_list_and_answers_its_commands() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        // Something already answers at this address: started with the master, it is left alone.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let item = |id: &str, enabled: bool| json!({"id": id, "name": id, "command": "no-such-program-xyz", "waitFor": addr, "enabled": enabled});
        call(
            &m,
            "settings_set",
            json!({"values": {"startup": [item("proxy", true), item("off", false)]}}),
        )
        .unwrap();
        m.start_own();
        let st = call(&m, "startup_status", json!({})).unwrap();
        assert_eq!(st.as_array().unwrap().len(), 1, "{st}");
        assert_eq!(st[0]["state"], "already running");
        // The window's buttons: restart, stop, start again.
        let st = call(&m, "startup_restart", json!({"item": item("proxy", true)})).unwrap();
        assert_eq!(st[0]["state"], "already running");
        let st = call(&m, "startup_stop", json!({"id": "proxy"})).unwrap();
        assert!(st.as_array().unwrap().is_empty());
        let st = call(&m, "startup_start", json!({"items": [item("proxy", true)]})).unwrap();
        assert_eq!(st[0]["id"], "proxy");
        assert!(call(&m, "startup_start", json!({"items": "nonsense"})).is_err());
        // Answered on the master, never "does not know the command".
        call(&m, "startup_headroom", json!({})).unwrap();
        call(&m, "claude_settings_base_url", json!({})).unwrap();
        m.startup.stop_all();
    }

    #[test]
    fn keeps_its_own_settings_and_refuses_the_windows() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        assert_eq!(call(&m, "settings_get", json!({})).unwrap(), json!({}));
        call(
            &m,
            "settings_set",
            json!({"values": {"approveMinutes": 20}}),
        )
        .unwrap();
        assert_eq!(
            call(&m, "settings_get", json!({})).unwrap(),
            json!({"approveMinutes": 20})
        );
        assert!(call(&m, "settings_set", json!({"values": {"masters": []}})).is_err());
        assert!(call(&m, "settings_set", json!({"values": [1]})).is_err());
    }

    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// O1 (f): the window's connection is refused what goes beyond the editor until this machine is signed in; the
    /// editor, stopping things, and links from other masters are never refused.
    #[test]
    fn the_windows_calls_beyond_the_editor_need_a_sign_in() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Arc::new(Master::open(data.path()).unwrap());
        let p = projects::add(&m.db, &project.path().to_string_lossy()).unwrap();
        *m.signed.lock().unwrap() = Some((Instant::now(), false));
        let send = |gated: bool| {
            let lines = [
                json!({"id": 1, "cmd": "agent_start", "args": {"projectId": "none"}}),
                json!({"id": 2, "cmd": "files_list_dir", "args": {"projectId": p.id, "path": ""}}),
                json!({"id": 3, "cmd": "plan_run_start", "args": {}}),
                json!({"id": 4, "cmd": "remote_call", "args": {"master": "x", "cmd": "agent_stop", "args": {}}}),
                json!({"id": 5, "cmd": "remote_call", "args": {"master": "x", "cmd": "files_read", "args": {}}}),
                json!({"id": 6, "cmd": "gate_state", "args": {}}),
            ]
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join("\n");
            let captured: Arc<Mutex<Vec<u8>>> = Arc::default();
            let out: Out = Arc::new(Mutex::new(Box::new(Captured(captured.clone()))));
            handle_connection_from(
                m.clone(),
                std::io::Cursor::new(lines.into_bytes()),
                out,
                gated,
            );
            let text = String::from_utf8_lossy(&captured.lock().unwrap()).to_string();
            let replies: Vec<Value> = text
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect();
            move |id: i64| -> (bool, Value) {
                let r = replies
                    .iter()
                    .find(|r| r["id"] == id)
                    .expect("an answer")
                    .clone();
                let refused = r["err"].as_str().is_some_and(crate::gate::is_refusal);
                (refused, r)
            }
        };
        let window = send(true);
        assert!(window(1).0, "agent chat refused: {}", window(1).1);
        assert!(
            window(1).1["err"]
                .as_str()
                .unwrap()
                .starts_with("Needs sign-in (agent)")
        );
        assert!(
            !window(2).0 && window(2).1["ok"].is_array(),
            "the editor works: {}",
            window(2).1
        );
        assert!(window(3).0, "plan runs refused");
        assert!(!window(4).0, "stopping on another machine is never refused");
        assert!(window(5).0, "work on another machine refused");
        assert_eq!(window(6).1["ok"]["signedIn"], false);
        // Another master's link is not gated (its own window was checked).
        let link = send(false);
        for id in [1, 3, 5] {
            assert!(!link(id).0, "{id} on a master's link: {}", link(id).1);
        }
        // Signed in: nothing is refused.
        *m.signed.lock().unwrap() = Some((Instant::now(), true));
        let window = send(true);
        for id in 1..=5 {
            assert!(!window(id).0, "{id} signed in: {}", window(id).1);
        }
    }

    /// PLAN-SELF 5: the voice's machine and settings commands answer only this machine's own window or command line:
    /// another device of the account, a paired computer or another master's link is refused before anything runs.
    #[test]
    fn the_voices_machine_and_settings_commands_answer_only_the_own_window() {
        let data = tempfile::tempdir().unwrap();
        let m = Arc::new(Master::open(data.path()).unwrap());
        *m.signed.lock().unwrap() = Some((Instant::now(), true));
        let ask = |gated: bool, peer: Peer, cmd: &str| -> Value {
            let line =
                json!({"id": 1, "cmd": cmd, "args": {"key": "voice.sign", "value": "bubble"}});
            let captured: Arc<Mutex<Vec<u8>>> = Arc::default();
            let out: Out = Arc::new(Mutex::new(Box::new(Captured(captured.clone()))));
            handle_connection_as(
                m.clone(),
                std::io::Cursor::new(line.to_string().into_bytes()),
                out,
                gated,
                peer,
            );
            let text = String::from_utf8_lossy(&captured.lock().unwrap()).to_string();
            serde_json::from_str(text.lines().next().expect("an answer")).unwrap()
        };
        for cmd in ["voice_settings_set", "voice_machine_run", "voice_machines"] {
            for (gated, peer) in [
                (false, Peer::Own),
                (true, Peer::Account("k".into())),
                (false, Peer::Account("k".into())),
            ] {
                let r = ask(gated, peer, cmd);
                assert_eq!(r["err"], crate::gate::OWN_WINDOW_ONLY, "{cmd}: {r}");
            }
            // The own window passes the gate (this test master is no desktop app, which voice_cmd says itself).
            let r = ask(true, Peer::Own, cmd);
            assert_ne!(r["err"], crate::gate::OWN_WINDOW_ONLY, "{cmd}: {r}");
        }
    }

    #[test]
    fn a_connection_answers_each_message_and_streams_events() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Arc::new(Master::open(data.path()).unwrap());
        m.terminals.set_grace(Duration::from_millis(300));
        let p = projects::add(&m.db, &project.path().to_string_lossy()).unwrap();
        let shell = terminal::shells()[0].id.clone();
        let lines = [
            json!({"id": 1, "cmd": "term_spawn", "args": {"projectId": p.id, "shell": shell, "cols": 80, "rows": 24, "onEvent": "t1"}}),
            json!({"id": 2, "cmd": "nope", "args": {}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let captured: Arc<Mutex<Vec<u8>>> = Arc::default();
        let out: Out = Arc::new(Mutex::new(Box::new(Captured(captured.clone()))));
        handle_connection(m.clone(), std::io::Cursor::new(lines.into_bytes()), out);
        let text = String::from_utf8_lossy(&captured.lock().unwrap()).to_string();
        let replies: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let one = replies.iter().find(|r| r["id"] == 1).expect("answer 1");
        assert!(one["ok"].is_string(), "the terminal's id: {one}");
        let two = replies.iter().find(|r| r["id"] == 2).expect("answer 2");
        assert!(two["err"].as_str().unwrap().contains("nope"));
        // c2: the terminal outlives the connection for its grace, then ends.
        let term = one["ok"].as_str().unwrap();
        assert!(m.terminals.write(term, "x").is_ok());
        let deadline = Instant::now() + Duration::from_secs(10);
        while m.terminals.write(term, "x").is_ok() {
            assert!(
                Instant::now() < deadline,
                "the orphaned terminal did not end"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn an_old_connection_noticed_gone_late_leaves_a_taken_over_terminal_alone() {
        // ST1 flow 25 c2 (driven): the master noticed the laptop's old connection gone 80 s after the Wi-Fi drop,
        // when the window had already taken the shell over on a new one; that late end took its output away.
        let project = tempfile::tempdir().unwrap();
        let terms = terminal::Terminals::default();
        let (tx, rx) = std::sync::mpsc::channel::<terminal::TermEvent>();
        let sink = Sink::new(move |e| tx.send(e).is_ok());
        let shell = terminal::shells()[0].id.clone();
        let id = terms
            .spawn("p", project.path(), &shell, 80, 24, sink)
            .unwrap();
        let (old, new) = (1usize, 2usize);
        terms.hold(&id, old);
        // The window comes back on the new connection and takes it over.
        let (tx2, rx2) = std::sync::mpsc::channel::<terminal::TermEvent>();
        terms
            .attach(&id, Sink::new(move |e| tx2.send(e).is_ok()))
            .unwrap();
        terms.hold(&id, new);
        // The old connection's end comes now: nothing changes.
        assert_eq!(terms.orphan(&id, old), None);
        while rx2.try_recv().is_ok() {}
        // Typed again every few seconds until it shows: a shell still starting may drop what is typed before its
        // prompt (PowerShell 7 on the Windows CI runner), and a slow start must not read as no output.
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut typed: Option<Instant> = None;
        let mut seen = String::new();
        while !seen.contains("late-end-check") {
            assert!(
                Instant::now() < deadline,
                "the new connection got no output: {seen}"
            );
            if typed.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                terms.write(&id, "echo late-end-check\r").unwrap();
                typed = Some(Instant::now());
            }
            if let Ok(terminal::TermEvent::Data { data }) =
                rx2.recv_timeout(Duration::from_millis(200))
            {
                seen.push_str(&data);
            }
        }
        // The holder's own end still orphans it.
        assert!(terms.orphan(&id, new).is_some());
        drop(rx);
        terms.kill(&id);
    }

    #[test]
    fn a_terminal_taken_over_by_a_new_connection_outlives_the_old_ones_grace() {
        // ST1 flow 25 c2: a Wi-Fi drop ends the connection; the window comes back on a new one and takes the shell.
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Arc::new(Master::open(data.path()).unwrap());
        m.terminals.set_grace(Duration::from_millis(600));
        let p = projects::add(&m.db, &project.path().to_string_lossy()).unwrap();
        let shell = terminal::shells()[0].id.clone();
        let spawn = json!({"id": 1, "cmd": "term_spawn", "args": {"projectId": p.id, "shell": shell, "cols": 80, "rows": 24, "onEvent": "t1"}});
        let answer = |line: Value| {
            let captured: Arc<Mutex<Vec<u8>>> = Arc::default();
            let out: Out = Arc::new(Mutex::new(Box::new(Captured(captured.clone()))));
            handle_connection(
                m.clone(),
                std::io::Cursor::new(line.to_string().into_bytes()),
                out,
            );
            let text = String::from_utf8_lossy(&captured.lock().unwrap()).to_string();
            text.lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|r| r["id"] == 1)
                .unwrap()
        };
        let first_ended = Instant::now();
        let term = answer(spawn)["ok"].as_str().unwrap().to_string();
        // Halfway through the first grace a second connection takes it over, then ends as well: its own grace starts.
        std::thread::sleep(Duration::from_millis(300));
        let taken =
            answer(json!({"id": 1, "cmd": "term_attach", "args": {"id": term, "onEvent": "t2"}}));
        assert!(taken.get("err").is_none(), "{taken}");
        // The first grace is over now; that one no longer ends it.
        std::thread::sleep(Duration::from_millis(750).saturating_sub(first_ended.elapsed()));
        assert!(
            m.terminals.write(&term, "x").is_ok(),
            "the first grace ended a taken-over terminal"
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while m.terminals.write(&term, "x").is_ok() {
            assert!(Instant::now() < deadline, "the second grace did not end it");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            answer(json!({"id": 1, "cmd": "term_attach", "args": {"id": term, "onEvent": "t3"}}))["err"]
                .is_string()
        );
    }

    #[test]
    fn the_service_starts_answers_through_its_token_and_stops() {
        // The service is started from the test binary itself only when it is the real program; here the parts are
        // tested directly: a private service file, a refused connection without the token.
        let data = tempfile::tempdir().unwrap();
        let dir = data.path().to_path_buf();
        let d2 = dir.clone();
        std::thread::spawn(move || {
            let _ = serve_core(&d2);
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while !is_running(&dir) {
            assert!(Instant::now() < deadline, "the service did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        // Without the token: closed.
        let info: Value =
            serde_json::from_str(&std::fs::read_to_string(service_file(&dir)).unwrap()).unwrap();
        let port = info["port"].as_u64().unwrap() as u16;
        let mut bad = TcpStream::connect(("127.0.0.1", port)).unwrap();
        writeln!(bad, "{}", json!({"token": "wrong"})).unwrap();
        bad.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut answer = String::new();
        let n = BufReader::new(bad).read_line(&mut answer).unwrap_or(0);
        assert_eq!(n, 0, "a wrong token gets no answer");
        // With the token: answers.
        let (s, token) = connect(&dir).unwrap();
        let mut w = s.try_clone().unwrap();
        writeln!(w, "{}", json!({"token": token})).unwrap();
        writeln!(w, "{}", json!({"id": 7, "cmd": "hello", "args": {}})).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], 7);
        assert_eq!(v["ok"]["name"], "Jagnar master");
    }

    #[test]
    fn runs_a_plan_on_the_master_and_streams_its_views_to_a_watching_connection() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        // Every step is done already: the run ends at once and starts no agent.
        std::fs::write(
            project.path().join("PLAN.md"),
            "# Plan\n\n- [x] **1. Done**\n",
        )
        .unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        // The v1 runner's path (kept one release behind the setting since step 33).
        call(&m, "settings_set", json!({"values": {"runner_v2": false}})).unwrap();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let heard: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let h = heard.clone();
        let streams = move |name: &str| {
            let (h, name) = (h.clone(), name.to_string());
            Sink::new(move |v: Value| {
                h.lock().unwrap().push((name.clone(), v));
                true
            })
        };
        let start = json!({"projectId": id, "onEvent": "r1", "start": {"file": "PLAN.md", "projectName": "Shop", "provider": "jagnar"}});
        m.dispatch(
            "plan_run_start",
            &start,
            &streams,
            &Mutex::new(HashSet::new()),
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !call(&m, "plan_run_active", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
        {
            assert!(Instant::now() < until, "the run did not end");
            std::thread::sleep(Duration::from_millis(5));
        }
        let state = call(&m, "plan_run_state", json!({"projectId": id})).unwrap();
        assert_eq!(state["running"], false);
        assert_eq!(state["run"]["status"], "done");
        assert_eq!(state["run"]["message"], "No open steps to run.");
        let heard = heard.lock().unwrap();
        assert!(heard.iter().all(|(n, _)| n == "r1"));
        let last = &heard.last().expect("the views came on the stream").1;
        assert_eq!(last["kind"], "view");
        assert_eq!(last["view"]["run"]["status"], "done");
        // An unknown run command is said plainly, and so is a start that does not read.
        let e = call(&m, "plan_run_nothing", json!({"projectId": id})).unwrap_err();
        assert!(e.contains("does not know the command plan_run_nothing"));
        let bad = call(
            &m,
            "plan_run_start",
            json!({"projectId": id, "start": {"file": 5}}),
        )
        .unwrap_err();
        assert!(bad.contains("start is not valid"));
    }

    /// Pause and Stop are heard at once by every screen watching the run (the phone, other windows), before the
    /// step's turn ends.
    #[test]
    fn pause_and_stop_are_told_to_the_watchers_at_once() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let id = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let h = heard.clone();
        let streams = move |_: &str| {
            let h = h.clone();
            Sink::new(move |v: Value| {
                h.lock().unwrap().push(v);
                true
            })
        };
        let none = Mutex::new(HashSet::new());
        m.dispatch(
            "plan_run_watch",
            &json!({"projectId": id, "onEvent": "w"}),
            &streams,
            &none,
        )
        .unwrap();
        for (cmd, flag) in [("plan_run_pause", "pausing"), ("plan_run_stop", "stopping")] {
            let before = heard.lock().unwrap().len();
            call(&m, cmd, json!({"projectId": id})).unwrap();
            let heard = heard.lock().unwrap();
            assert_eq!(heard.len(), before + 1, "{cmd} was told");
            let last = heard.last().unwrap();
            assert_eq!(last["kind"], "view");
            assert_eq!(last["view"]["projectId"], id.as_str());
            assert!(last["view"][flag].is_boolean(), "{last}");
        }
    }

    /// The phone's start (PLAN-MOBILE step 7): the project's kept start on another plan, from its first open step; a
    /// paused run of that plan goes on in its step's session; a project never run takes the master's newest start
    /// without its rules; nothing kept yet is said plainly.
    #[test]
    fn a_kept_start_runs_another_plan_with_the_same_settings_and_resumes_a_paused_one() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        for f in ["PLAN.md", "OTHER-PLAN.md"] {
            std::fs::write(project.path().join(f), "# Plan\n\n- [x] **1. Done**\n").unwrap();
        }
        let m = Master::open(data.path()).unwrap().shared();
        // Kept starts are the same for both runners; runner v1 here, as a run with no model has no plan's judge.
        call(&m, "settings_set", json!({"values": {"runner_v2": false}})).unwrap();
        let id = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let wait_end = || {
            let until = Instant::now() + Duration::from_secs(10);
            while !call(&m, "plan_run_active", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
            {
                assert!(Instant::now() < until, "the run did not end");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let none = call(
            &m,
            "plan_run_start_kept",
            json!({"projectId": id, "file": "PLAN.md"}),
        )
        .unwrap_err();
        assert!(none.contains("has not run a plan yet"), "{none}");
        assert!(call(&m, "plan_run_start_kept", json!({"projectId": id})).is_err());
        assert!(
            call(
                &m,
                "plan_run_start_kept",
                json!({"projectId": id, "file": "../x/PLAN.md"})
            )
            .is_err()
        );

        let options = json!({"fromLine": 7, "onlyOne": true, "ranges": "1", "mode": "", "budgetUsd": 3.0,
            "attemptsPerModel": 2, "lean": false, "indexTools": false, "packets": false, "replan": false,
            "waitBefore": [{"step": "2", "why": "x"}]});
        call(
            &m,
            "plan_run_start",
            json!({"projectId": id, "start": {"file": "PLAN.md", "projectName": "Shop", "provider": "jagnar",
                "options": options, "checkFirst": true, "rules": {"code": "m-code"}}}),
        )
        .unwrap();
        wait_end();

        let kept_file = data.path().join("run-starts").join(format!("{id}.json"));
        let kept = || {
            serde_json::from_str::<Value>(&std::fs::read_to_string(&kept_file).unwrap()).unwrap()
        };
        call(
            &m,
            "plan_run_start_kept",
            json!({"projectId": id, "file": "OTHER-PLAN.md"}),
        )
        .unwrap();
        wait_end();
        let k = kept();
        assert_eq!(k["file"], "OTHER-PLAN.md");
        assert_ne!(k["projectName"], "Shop", "the project's own name");
        assert_eq!(k["provider"], "jagnar");
        assert_eq!(k["rules"]["code"], "m-code", "this project's rules");
        assert_eq!(k["options"]["fromLine"], 0);
        assert_eq!(k["options"]["onlyOne"], false);
        assert_eq!(k["options"]["ranges"], Value::Null);
        assert_eq!(
            k["options"]["budgetUsd"], 0.0,
            "the last run's budget was made for another plan"
        );
        assert_eq!(k["options"]["waitBefore"], Value::Null, "so were its waits");
        assert_eq!(
            k["options"]["attemptsPerModel"], 2,
            "the rest of the settings stay"
        );
        assert_eq!(k["checkFirst"], Value::Null);
        assert_eq!(k["resume"], Value::Null);
        let state = call(&m, "plan_run_state", json!({"projectId": id})).unwrap();
        assert_eq!(state["run"]["file"], "OTHER-PLAN.md");
        assert_eq!(state["run"]["status"], "done");

        // A run of the plan paused in a step: the next kept start goes on in that step's session.
        let mut paused = state["run"].clone();
        paused["id"] = json!("paused-run");
        paused["status"] = json!("paused");
        paused["pausedSession"] =
            json!({"sessionId": "s-step", "model": "m1", "section": "Plan", "number": "1"});
        paused["startedAt"] = json!(paused["startedAt"].as_i64().unwrap_or(0) + 1);
        // Newer than the run before it (records are kept to the second).
        std::thread::sleep(Duration::from_millis(1100));
        call(
            &m,
            "runs_save",
            json!({"projectId": id, "id": "paused-run", "file": "OTHER-PLAN.md", "status": "paused",
                "data": paused.to_string()}),
        )
        .unwrap();
        call(
            &m,
            "plan_run_start_kept",
            json!({"projectId": id, "file": "OTHER-PLAN.md"}),
        )
        .unwrap();
        wait_end();
        let k = kept();
        assert_eq!(k["resume"]["sessionId"], "s-step");
        assert_eq!(k["resume"]["model"], "m1");
        assert_eq!(k["resume"]["isNote"], true);
        assert_eq!(k["resume"]["base"]["cost"], 0.0);

        // A project never run here takes the master's newest start, without that project's rules.
        let second = tempfile::tempdir().unwrap();
        std::fs::write(
            second.path().join("PLAN.md"),
            "# Plan\n\n- [x] **1. Done**\n",
        )
        .unwrap();
        let id2 = call(
            &m,
            "projects_add",
            json!({"path": second.path().to_string_lossy()}),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        call(
            &m,
            "plan_run_start_kept",
            json!({"projectId": id2, "file": "PLAN.md"}),
        )
        .unwrap();
        wait_end();
        let k2: Value = serde_json::from_str(
            &std::fs::read_to_string(data.path().join("run-starts").join(format!("{id2}.json")))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(k2["provider"], "jagnar");
        assert_eq!(k2["rules"], json!({}));
    }

    /// Copy-first (owner 2026-12-02, an option): the run works on a copy beside the project; with every step done
    /// the copy is applied and removed, the run names its copy, and the Inbox says where the work is.
    #[test]
    fn a_copy_first_run_works_on_a_copy_and_applies_it_when_every_step_is_done() {
        let data = tempfile::tempdir().unwrap();
        let holder = tempfile::tempdir().unwrap();
        let project = holder.path().join("shop");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("PLAN.md"), "# Plan\n\n- [x] **1. Done**\n").unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        // The v1 runner's path (kept one release behind the setting since step 33).
        call(&m, "settings_set", json!({"values": {"runner_v2": false}})).unwrap();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let size = call(&m, "plan_run_copy_size", json!({"projectId": id})).unwrap();
        assert_eq!(size["files"], 1);
        let start = json!({"projectId": id, "start": {"file": "PLAN.md", "projectName": "Shop", "provider": "jagnar",
            "options": {"fromLine": 0, "onlyOne": false, "mode": "auto", "budgetUsd": 0, "attemptsPerModel": 1,
                "lean": true, "indexTools": false, "packets": false, "replan": false, "copyFirst": true}}});
        call(&m, "plan_run_start", start).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !call(&m, "plan_run_active", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
        {
            assert!(Instant::now() < until, "the run did not end");
            std::thread::sleep(Duration::from_millis(5));
        }
        let state = call(&m, "plan_run_state", json!({"projectId": id})).unwrap();
        assert_eq!(state["run"]["status"], "done", "{state}");
        let copy_id = state["run"]["options"]["copyId"]
            .as_str()
            .expect("the run names its copy")
            .to_string();
        let copy = call(
            &m,
            "plan_run_copy",
            json!({"projectId": id, "copyId": copy_id}),
        )
        .unwrap();
        assert_eq!(copy["status"], "applied", "{copy}");
        assert!(
            !holder.path().join("shop-jagnar-copy").exists(),
            "the copy is removed"
        );
        let items = crate::inbox::list(&m.db).unwrap();
        assert!(
            items
                .iter()
                .any(|i| i.title.ends_with("the copy's work is in the project")),
            "{items:?}"
        );
        // A rewind with no return point says so plainly.
        let e = call(
            &m,
            "plan_run_rewind",
            json!({"projectId": id, "runId": "nothing"}),
        )
        .unwrap_err();
        assert!(e.contains("no return point"), "{e}");
    }

    /// Found 2026-12-03: a copy-first run stopped with steps left was resumed on a NEW copy (or, from the window's
    /// Resume with the box not ticked, on the real project) while its done work sat in the first copy. A run of the
    /// same plan goes on in that copy, whether the start asks for a copy or not.
    #[test]
    fn a_copy_first_run_with_steps_left_goes_on_in_the_same_copy() {
        let data = tempfile::tempdir().unwrap();
        let holder = tempfile::tempdir().unwrap();
        let project = holder.path().join("shop");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("PLAN.md"),
            "# Plan\n\n- [x] **1. Done**\n- [!] **2. Blocked**\n  - Blocked: needs the owner.\n",
        )
        .unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let run = |copy_first: bool| {
            let start = json!({"projectId": id, "start": {"file": "PLAN.md", "projectName": "Shop", "provider": "jagnar",
                "options": {"fromLine": 0, "onlyOne": false, "mode": "auto", "budgetUsd": 0, "attemptsPerModel": 1,
                    "lean": true, "indexTools": false, "packets": false, "replan": false, "copyFirst": copy_first}}});
            call(&m, "plan_run_start", start).unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while !call(&m, "plan_run_active", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
            {
                assert!(Instant::now() < until, "the run did not end");
                std::thread::sleep(Duration::from_millis(5));
            }
            let state = call(&m, "plan_run_state", json!({"projectId": id})).unwrap();
            state["run"]["options"]["copyId"]
                .as_str()
                .map(str::to_string)
        };
        let first = run(true).expect("the run names its copy");
        let copy = holder.path().join("shop-jagnar-copy");
        assert!(copy.is_dir(), "a run with a step left keeps its copy");
        std::fs::write(copy.join("done-on-the-copy.txt"), "x").unwrap();
        // The window's Resume (box not ticked) and a start that asks for a copy both go on in the same copy.
        assert_eq!(run(false).as_deref(), Some(first.as_str()));
        assert_eq!(run(true).as_deref(), Some(first.as_str()));
        assert!(
            copy.join("done-on-the-copy.txt").exists(),
            "the copy's work is still there"
        );
        assert!(
            !project.join("done-on-the-copy.txt").exists(),
            "the project is untouched"
        );
        // The window's check before the next run reads the copy: its plan and an agent session inside it.
        let next = call(
            &m,
            "plan_run_copy_next",
            json!({"projectId": id, "file": "PLAN.md"}),
        )
        .unwrap();
        assert_eq!(next["copyId"], json!(first), "{next}");
        assert!(
            next["plan"].as_str().unwrap().contains("**2. Blocked**"),
            "{next}"
        );
        assert!(
            call(
                &m,
                "plan_run_copy_next",
                json!({"projectId": id, "file": "../x.md"})
            )
            .is_err()
        );
        let e = call(
            &m,
            "agent_start",
            json!({"projectId": id, "prompt": "x", "model": "m", "mode": "plan", "inCopy": "not-a-copy"}),
        )
        .unwrap_err();
        assert!(e.contains("not there any more"), "{e}");
        let facts = std::fs::read_to_string(copy.join(".jagnar/plan-logs/PLAN/FACTS.md"))
            .unwrap_or_default();
        assert!(
            facts.matches("This run works on a copy").count() <= 1,
            "{facts}"
        );
        // Thrown away, the next run is on the project again.
        call(
            &m,
            "plan_run_copy_throw",
            json!({"projectId": id, "copyId": first}),
        )
        .unwrap();
        assert_eq!(run(false), None);
        assert_eq!(
            call(
                &m,
                "plan_run_copy_next",
                json!({"projectId": id, "file": "PLAN.md"})
            )
            .unwrap(),
            Value::Null
        );
    }
    /// b8 (Windows split run, 2026-11-29): a terminal run started with --no-follow whose check failed said "Started"
    /// and left no trace (no run in the list, nothing in the Inbox). A run that ends in an error before it runs is
    /// told in the Inbox with its reason.
    #[test]
    fn b8_a_run_that_could_not_start_says_why_in_the_inbox() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        // A plan that is not there (moved since the window read the list, a real start 2026-12-03) is said to the
        // caller at once: no run starts and nothing goes to the Inbox.
        let start = json!({"projectId": id, "start": {"file": "all_plans/MISSING.md", "projectName": "Shop", "provider": "jagnar"}});
        let e = call(&m, "plan_run_start", start).unwrap_err();
        assert!(
            e.contains("all_plans/MISSING.md is not there any more"),
            "{e}"
        );
        assert!(
            call(&m, "plan_run_active", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(crate::inbox::list(&m.db).unwrap().is_empty());
        // A run that ends in an error before its first step (its check, its agent) is told in the Inbox.
        m.tell_not_started(
            &id,
            "MISSING.md",
            "The check before the run did not answer.",
        );
        let items = crate::inbox::list(&m.db).unwrap();
        let said = items
            .iter()
            .find(|i| i.title.contains("did not start"))
            .unwrap_or_else(|| panic!("no Inbox item: {items:?}"));
        let name = p["name"].as_str().unwrap();
        assert!(said.title.contains(name), "{}", said.title);
        assert!(said.text.contains("MISSING.md"), "{}", said.text);
    }

    #[test]
    fn its_inbox_is_read_and_answered_from_the_desktop() {
        use crate::plan::env::RunEnv;
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let h = heard.clone();
        let streams = move |_: &str| {
            let h = h.clone();
            Sink::new(move |v: Value| {
                h.lock().unwrap().push(v);
                true
            })
        };
        let first = m
            .dispatch(
                "inbox_watch",
                &json!({"onEvent": "i1"}),
                &streams,
                &Mutex::new(HashSet::new()),
            )
            .unwrap();
        assert_eq!(first, json!([]));
        // A question a run on the master asks reaches the watching desktop, though it does not watch the run.
        let asked = m
            .run_env(&id)
            .unwrap()
            .inbox_add(&crate::inbox::NewItem {
                kind_of: "answer".into(),
                kind: "run".into(),
                title: "Git cannot see some files".into(),
                text: String::new(),
                key: Some(format!("changes-from:{id}")),
                open: None,
                form: Some(json!({"choices": [{"id": "jagnar", "label": "Use snapshots"}]})),
                source: Some(json!({"kind": "changes-from", "projectId": id})),
            })
            .unwrap();
        {
            let heard = heard.lock().unwrap();
            assert_eq!(heard.len(), 1);
            assert_eq!(heard[0]["change"], "add");
            assert_eq!(heard[0]["item"]["id"], asked.id.as_str());
        }
        let list = call(&m, "inbox_list", json!({})).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 1);
        // "All read" leaves the open question unread, as on the desktop.
        assert_eq!(
            call(&m, "inbox_mark_read", json!({"id": null})).unwrap(),
            false
        );
        // The desktop's answer closes it here, says so to the watchers and is applied to the project.
        let done = call(
            &m,
            "inbox_answer",
            json!({"id": asked.id, "answer": {"choice": "jagnar"}, "by": "main"}),
        )
        .unwrap();
        assert_eq!(done["status"], "answered");
        assert_eq!(done["answeredBy"], "main");
        assert_eq!(
            crate::projects::get(&m.db, &id)
                .unwrap()
                .settings
                .changes_from,
            "jagnar"
        );
        assert_eq!(heard.lock().unwrap().last().unwrap()["change"], "answer");
        // A second answer (another window, the phone) is too late.
        let late = call(
            &m,
            "inbox_answer",
            json!({"id": asked.id, "answer": {"choice": "jagnar"}}),
        )
        .unwrap();
        assert!(late.is_null());
        assert!(
            call(&m, "inbox_answer", json!({}))
                .unwrap_err()
                .contains("Which question")
        );
        assert_eq!(
            call(&m, "inbox_remove", json!({"id": asked.id})).unwrap(),
            true
        );
        assert_eq!(call(&m, "inbox_list", json!({})).unwrap(), json!([]));
        assert_eq!(heard.lock().unwrap().last().unwrap()["change"], "remove");
        // A note the window writes about the master's own work lands in the master's Inbox; the same key replaces it.
        let note = json!({"item": {"kind": "drafts", "title": "Unsaved changes kept", "text": "a", "key": "draft:x"}});
        let first = call(&m, "inbox_add", note.clone()).unwrap();
        assert_eq!(first["kind"], "drafts");
        assert_eq!(heard.lock().unwrap().last().unwrap()["new"], true);
        call(&m, "inbox_add", note).unwrap();
        assert_eq!(heard.lock().unwrap().last().unwrap()["change"], "add");
        assert_eq!(
            call(&m, "inbox_list", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(call(&m, "inbox_add", json!({"item": {}})).is_err());
    }

    /// PLAN-JUDGE-CHAT 4: a chat's question card waiting ten minutes is answered from the Inbox: the answers go to the
    /// waiting agent as the chat card's do, the chat's record shows the card answered, and the Inbox item goes.
    #[test]
    fn a_chat_card_is_answered_from_the_inbox() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let project = projects::add(&m.db, &data.path().to_string_lossy()).unwrap();
        m.db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'First', 'claude-code', 'm', 'default', 'waiting', 1, 1)",
                [&project.id],
            )
            .unwrap();
        let request = json!({"subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": [
            {"question": "Which port?", "multiSelect": false, "options": [{"label": "8080"}, {"label": "3000"}]},
            {"question": "Which checks?", "multiSelect": true, "options": [{"label": "Lint"}, {"label": "Tests"}]},
        ]}});
        m.agents.hold_question_for_test("s1", "q1", &request);
        let told = m
            .agents
            .questions_to_tell(crate::store::now() + crate::agent_exit::QUESTION_TELL_SECS);
        assert_eq!(told.len(), 1);
        let (item, _) =
            crate::inbox::add_new(&m.db, &crate::agent_exit::question_item(&told[0], "First"))
                .unwrap();
        assert_eq!(item.kind_of, "answer");
        assert_eq!(item.form.as_ref().unwrap()["type"], "chat-question");
        // Nothing picked or written: the card still waits.
        assert!(
            call(
                &m,
                "inbox_answer",
                json!({"id": item.id, "answer": {"choice": "go"}})
            )
            .is_err()
        );
        assert_eq!(
            call(&m, "inbox_list", json!({})).unwrap()[0]["status"],
            "open"
        );
        let answers = json!({"Which port?": "8080", "Which checks?": "Lint, Tests"});
        let done = call(
            &m,
            "inbox_answer",
            json!({"id": item.id, "answer": {"choice": "go", "answers": answers}, "by": "main"}),
        )
        .unwrap();
        assert_eq!(done["status"], "answered");
        let lines = agent::session_events(&m.db, "s1").unwrap();
        let note: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
        assert_eq!(
            (note["type"].as_str(), note["request_id"].as_str()),
            (Some("jagnar_permission"), Some("q1"))
        );
        assert_eq!(note["answers"], answers);
        assert_eq!(call(&m, "inbox_list", json!({})).unwrap(), json!([]));
        // The card is answered: a second answer (the chat, the phone) is too late.
        assert!(m.agents.answer(&m.db, "s1", "q1", &answers).is_err());
        m.agents.stop("s1");
    }

    // Migration M1a: the pipes a master lends to a viewer, through its own commands, as a viewer reaches them.
    struct TestLink {
        m: Arc<Master>,
        opened: Arc<Mutex<HashSet<String>>>,
    }

    impl crate::pipes::Link for TestLink {
        fn call(
            &self,
            cmd: &str,
            args: Value,
            events: Option<Sink<Value>>,
        ) -> Result<Value, String> {
            let ev = events.unwrap_or_else(|| Sink::new(|_| true));
            let streams = move |_: &str| ev.clone();
            self.m.dispatch(cmd, &args, &streams, &self.opened)
        }
        fn tell(&self, cmd: &str, args: Value) {
            // Each command on its own thread, as a connection answers them, so writes may arrive out of order.
            let (m, opened, cmd) = (self.m.clone(), self.opened.clone(), cmd.to_string());
            std::thread::spawn(move || {
                let streams = |_: &str| Sink::new(|_: Value| true);
                let _ = m.dispatch(&cmd, &args, &streams, &opened);
            });
        }
    }

    #[test]
    fn lends_a_program_pipe_and_a_port_and_ends_them_with_the_connection() {
        use base64::{Engine, engine::general_purpose::STANDARD as B64};
        use std::io::{Read, Write};
        let data = tempfile::tempdir().unwrap();
        let m = Arc::new(Master::open(data.path()).unwrap());
        let opened: Arc<Mutex<HashSet<String>>> = Arc::default();
        let link = Arc::new(TestLink {
            m: m.clone(),
            opened: opened.clone(),
        });

        // A port: an echo server on this machine, reached through a forward on a free local port.
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in server.incoming().map_while(Result::ok) {
                std::thread::spawn(move || {
                    let mut r = s.try_clone().unwrap();
                    let mut w = s;
                    let _ = std::io::copy(&mut r, &mut w);
                });
            }
        });
        let fwd = crate::pipes::forward(link.clone(), port).unwrap();
        assert_ne!(fwd.local, port);
        let mut c = std::net::TcpStream::connect(("127.0.0.1", fwd.local)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let sent: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut w = c.try_clone().unwrap();
        let to_send = sent.clone();
        std::thread::spawn(move || w.write_all(&to_send).unwrap());
        let mut got = vec![0u8; sent.len()];
        c.read_exact(&mut got).unwrap();
        assert!(got == sent, "the bytes came back changed or out of order");
        assert_eq!(opened.lock().unwrap().len(), 1);
        drop(c);

        // A program: a stand-in that echoes what comes in.
        if let Some(node) = crate::local_servers::find("node") {
            let (tx, rx) = std::sync::mpsc::channel();
            let sink = Sink::new(move |e: Value| tx.send(e).is_ok());
            let streams = move |_: &str| sink.clone();
            let id = m
                .dispatch(
                    "pipe_start",
                    &json!({"program": node.to_string_lossy(), "args": ["-e", "process.stdin.pipe(process.stdout)"]}),
                    &streams,
                    &opened,
                )
                .unwrap();
            let id = id.as_str().unwrap();
            let none = |_: &str| Sink::new(|_: Value| true);
            m.dispatch(
                "pipe_send",
                &json!({"id": id, "seq": 0, "data": B64.encode("Content-Length: 2\r\n\r\n{}")}),
                &none,
                &opened,
            )
            .unwrap();
            let mut out = Vec::new();
            while out.len() < 23 {
                let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                if e["kind"] == "out" {
                    out.extend(B64.decode(e["data"].as_str().unwrap()).unwrap());
                }
            }
            assert_eq!(out, b"Content-Length: 2\r\n\r\n{}");
            // The connection ends: every pipe it opened ends with it.
            for id in opened.lock().unwrap().drain() {
                m.pipes.stop(&id);
            }
            let exit = loop {
                let e = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                if e["kind"] == "exit" {
                    break e;
                }
            };
            assert!(exit.get("code").is_some());
        }
        drop(fwd);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while m.pipes.running() > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(m.pipes.running(), 0);
        let none = |_: &str| Sink::new(|_: Value| true);
        assert!(
            m.dispatch("pipe_start", &json!({"program": ""}), &none, &opened)
                .is_err()
        );
        assert!(
            m.dispatch("port_open", &json!({"port": 70000}), &none, &opened)
                .is_err()
        );
    }

    // Migration M1b: generic questions a viewer's coding tools ask about this machine.
    #[test]
    fn answers_generic_questions_about_its_machine() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let info = call(&m, "host_info", json!({})).unwrap();
        assert!(info["dataDir"].is_string() && info["sep"].is_string());
        assert_eq!(
            call(&m, "host_find", json!({"program": "no-such-program-qz"})).unwrap(),
            Value::Null
        );
        assert_eq!(
            call(
                &m,
                "host_exists",
                json!({"path": data.path().to_string_lossy()})
            )
            .unwrap(),
            json!(true)
        );
        if let Some(node) = crate::local_servers::find("node") {
            let r = call(
                &m,
                "host_run",
                json!({"program": node.to_string_lossy(), "args": ["-e", "console.error('nope'); process.exit(3)"]}),
            )
            .unwrap();
            assert_eq!(r["code"], 3);
            assert_eq!(r["err"], "nope");
            // A caller that listens gets the output lines through its stream (live install output).
            let got = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
            let g = got.clone();
            let streams = move |name: &str| {
                let g = g.clone();
                let name = name.to_string();
                Sink::new(move |e: Value| {
                    g.lock()
                        .unwrap()
                        .push((name.clone(), e["line"].as_str().unwrap_or("").into()));
                    true
                })
            };
            m.dispatch(
                "host_run",
                &json!({"program": node.to_string_lossy(), "onEvent": "s9",
                        "args": ["-e", "console.log('one'); console.error('two')"]}),
                &streams,
                &Mutex::new(HashSet::new()),
            )
            .unwrap();
            let mut lines = got.lock().unwrap().clone();
            lines.sort();
            assert_eq!(
                lines,
                [
                    ("s9".to_string(), "one".to_string()),
                    ("s9".into(), "two".into())
                ]
            );
        }
        let rel = format!("host-test-{}/a/package.json", uuid::Uuid::new_v4());
        call(&m, "host_write_new", json!({"path": rel, "text": "{}"})).unwrap();
        call(
            &m,
            "host_write_new",
            json!({"path": rel, "text": "changed"}),
        )
        .unwrap();
        let file = crate::paths::data_dir().join(&rel);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        // A small file reads back; a missing one is null (M1d: a debugger's version note).
        assert_eq!(
            call(&m, "host_read", json!({"path": rel})).unwrap(),
            json!("{}")
        );
        assert_eq!(
            call(&m, "host_read", json!({"path": format!("{rel}.none")})).unwrap(),
            Value::Null
        );
        let _ =
            std::fs::remove_dir_all(crate::paths::data_dir().join(rel.split('/').next().unwrap()));
        for bad in ["../x.txt", "", "/etc/x", "a/../../x"] {
            assert!(
                call(&m, "host_write_new", json!({"path": bad, "text": ""})).is_err(),
                "{bad}"
            );
            assert!(
                call(&m, "host_read", json!({"path": bad})).is_err(),
                "{bad}"
            );
            assert!(
                call(
                    &m,
                    "host_fetch",
                    json!({"url": "https://github.com/x.zip", "archive": "zip", "into": bad, "expect": "a.js"})
                )
                .is_err(),
                "{bad}"
            );
        }
        // Only https downloads.
        assert!(
            call(
                &m,
                "host_fetch",
                json!({"url": "http://example.com/x.zip", "archive": "zip", "into": "debug-adapters/t", "expect": "a.js"})
            )
            .is_err()
        );
    }

    /// M5a: what would stop is said in words, and a run stopped by an update (or Quit, a restart) says so after the
    /// next master starts; This PC's own master marks its leftovers too (they are its own now).
    #[test]
    fn m5a_a_stop_says_why_and_what_it_stops() {
        assert_eq!(work_text((0, 0)), None);
        assert_eq!(work_text((1, 0)).unwrap(), "1 agent session");
        assert_eq!(
            work_text((2, 1)).unwrap(),
            "2 agent sessions and 1 plan run"
        );
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let pid = {
            let m = Master::open(data.path()).unwrap();
            let p = call(
                &m,
                "projects_add",
                json!({"path": project.path().to_string_lossy()}),
            )
            .unwrap();
            let pid = p["id"].as_str().unwrap().to_string();
            runs::save(
                &m.db,
                &pid,
                "r1",
                "T.md",
                "running",
                r#"{"status":"running"}"#,
            )
            .unwrap();
            assert_eq!(m.work().1, 0, "a record is no live run");
            pid
        };
        std::fs::write(stop_note_file(data.path()), "update").unwrap();
        let m = Master::open(data.path()).unwrap();
        assert!(m.app_data);
        assert!(!stop_note_file(data.path()).exists(), "read once");
        let r = runs::list(&m.db, &pid).unwrap().remove(0);
        assert_eq!(r.status, "stopped");
        assert!(r.data.contains(runs::stop_note("update").unwrap()));
    }

    /// A run that only waited for the owner's answers did not hold the update back: after the restart it still needs
    /// the owner (not stopped) and says it goes on once answered; the last answer to its questions starts it again
    /// (once), and an answer that ends it starts nothing.
    #[test]
    fn a_run_waiting_for_answers_through_an_update_goes_on_once_answered() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let (pid, other) = {
            let m = Master::open(data.path()).unwrap();
            let add = |p: &Path| {
                call(&m, "projects_add", json!({"path": p.to_string_lossy()})).unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            };
            let pid = add(project.path());
            let second = tempfile::tempdir().unwrap();
            let other = add(second.path());
            for (p, id) in [(&pid, "r1"), (&other, "r2")] {
                runs::save(&m.db, p, id, "T.md", "running", r#"{"status":"running"}"#).unwrap();
            }
            // Nothing waits in this master: the list is not written (an old one goes).
            std::fs::write(waiting_runs_file(data.path()), "[]").unwrap();
            m.keep_waiting_runs();
            assert!(!waiting_runs_file(data.path()).exists());
            (pid, other)
        };
        std::fs::write(waiting_runs_file(data.path()), json!([pid]).to_string()).unwrap();
        std::fs::write(stop_note_file(data.path()), "update").unwrap();
        let m = Master::open(data.path()).unwrap();
        assert!(!waiting_runs_file(data.path()).exists(), "read once");
        let r = runs::list(&m.db, &pid).unwrap().remove(0);
        assert_eq!(r.status, "needs-you");
        let d: Value = serde_json::from_str(&r.data).unwrap();
        assert_eq!(d["status"], "needs-you");
        assert_eq!(d["stoppedBy"], runs::UPDATE_WAITING);
        assert_eq!(d["message"], runs::WAITING_THROUGH_UPDATE);
        // A run that was at work is stopped by the update as before.
        assert_eq!(runs::list(&m.db, &other).unwrap()[0].status, "stopped");
        // Two questions of the run; a kept start that is not valid here, so no run starts in a test (its Inbox
        // note shows the start was tried).
        m.keep_start(&pid, &json!({"file": 5}));
        let ask = |step: &str| {
            crate::inbox::add(
                &m.db,
                &crate::inbox::NewItem {
                    kind_of: "answer".into(),
                    kind: "run".into(),
                    title: format!("step {step}"),
                    text: String::new(),
                    key: Some(format!("hold-{step}")),
                    open: None,
                    form: Some(json!({"choices": ["go", "skip", "end"]})),
                    source: Some(json!({"kind": "hold", "projectId": pid, "file": "T.md",
                        "runId": "r1", "step": step})),
                },
            )
            .unwrap()
        };
        let (a, b) = (ask("1"), ask("2"));
        let tried = |m: &Master| {
            crate::inbox::list(&m.db)
                .unwrap()
                .iter()
                .filter(|i| i.title.starts_with("Plan run not resumed"))
                .count()
        };
        let answered = crate::inbox::answer(&m.db, &a.id, &json!({"choice": "go"}), "test")
            .unwrap()
            .unwrap();
        m.go_on_after_answer(&answered);
        assert_eq!(tried(&m), 0, "one question is still open");
        let answered = crate::inbox::answer(&m.db, &b.id, &json!({"choice": "go"}), "test")
            .unwrap()
            .unwrap();
        m.go_on_after_answer(&answered);
        assert_eq!(tried(&m), 1, "the last answer starts the run");
        m.go_on_after_answer(&answered);
        assert_eq!(tried(&m), 1, "only once");
        // An End answer starts nothing.
        runs::save(
            &m.db,
            &pid,
            "r3",
            "T.md",
            "running",
            r#"{"status":"running"}"#,
        )
        .unwrap();
        runs::mark_waiting_for_answers(&m.db, std::slice::from_ref(&pid));
        let c = crate::inbox::add(
            &m.db,
            &crate::inbox::NewItem {
                kind_of: "answer".into(),
                kind: "run".into(),
                title: "step 3".into(),
                text: String::new(),
                key: Some("hold-3".into()),
                open: None,
                form: Some(json!({"choices": ["go", "skip", "end"]})),
                source: Some(json!({"kind": "hold", "projectId": pid, "file": "T.md",
                    "runId": "r3", "step": "3"})),
            },
        )
        .unwrap();
        let answered = crate::inbox::answer(&m.db, &c.id, &json!({"choice": "end"}), "test")
            .unwrap()
            .unwrap();
        m.go_on_after_answer(&answered);
        assert_eq!(tried(&m), 1);
    }

    /// M5b: a master that left no stop note but a state note from before the computer last started was cut off by
    /// a shutdown; its runs say so (stoppedBy for the window's offer) and are kept for a resume. The watcher's crash
    /// report goes into the Inbox once.
    #[test]
    fn m5b_a_shutdown_and_a_crash_report_are_told_at_the_next_start() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let pid = {
            let m = Master::open(data.path()).unwrap();
            let p = call(
                &m,
                "projects_add",
                json!({"path": project.path().to_string_lossy()}),
            )
            .unwrap();
            let pid = p["id"].as_str().unwrap().to_string();
            runs::save(
                &m.db,
                &pid,
                "r1",
                "T.md",
                "running",
                r#"{"status":"running"}"#,
            )
            .unwrap();
            m.keep_start(&pid, &json!({"file": "T.md"}));
            assert!(
                data.path()
                    .join("run-starts")
                    .join(format!("{pid}.json"))
                    .exists()
            );
            pid
        };
        // Its last state note is older than the computer's start.
        std::fs::write(watch::state_file(data.path()), json!({"at": 1}).to_string()).unwrap();
        std::fs::write(
            watch::report_file(data.path()),
            json!({"title": "Jagnar's background part crashed 3 times", "text": "Report"})
                .to_string(),
        )
        .unwrap();
        let m = Master::open(data.path()).unwrap();
        assert!(!watch::state_file(data.path()).exists(), "read once");
        let r = runs::list(&m.db, &pid).unwrap().remove(0);
        let d: Value = serde_json::from_str(&r.data).unwrap();
        assert_eq!(d["stoppedBy"], "shutdown");
        assert_eq!(d["message"], runs::stop_note("shutdown").unwrap());
        assert_eq!(
            *m.cut_off.lock().unwrap(),
            ("shutdown".to_string(), vec![pid.clone()])
        );
        let inbox = crate::inbox::list(&m.db).unwrap();
        assert!(inbox.iter().any(|i| i.title.contains("crashed 3 times")));
        assert!(!watch::report_file(data.path()).exists());
        // A resume that cannot start says so in the Inbox, naming the cut-off run's plan (a start that is not valid
        // here, so no run starts in a test).
        m.keep_start(&pid, &json!({"file": 5}));
        m.resume_one_because(&pid, "shutdown");
        let inbox = crate::inbox::list(&m.db).unwrap();
        let note = inbox
            .iter()
            .find(|i| i.title.starts_with("Plan run not resumed"))
            .unwrap();
        assert!(
            note.text.contains("The run of T.md was cut off"),
            "{}",
            note.text
        );
        assert!(note.text.contains(". Open the plan and choose Resume."));
        // A clean end leaves no state note: the next start finds nothing to tell.
        drop(m);
        let m = Master::open(data.path()).unwrap();
        assert_eq!(m.cut_off.lock().unwrap().0, "");
    }

    /// s10: Quit's "Go on next time" leaves the stop note "quit-later"; the next start keeps the runs for a resume
    /// of their own (whatever "Start Jagnar when Windows starts" says), and a resume that cannot start says why.
    #[test]
    fn go_on_next_time_keeps_the_runs_for_the_next_start() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        mark_app_data(data.path());
        let pid = {
            let m = Master::open(data.path()).unwrap();
            let p = call(
                &m,
                "projects_add",
                json!({"path": project.path().to_string_lossy()}),
            )
            .unwrap();
            let pid = p["id"].as_str().unwrap().to_string();
            runs::save(
                &m.db,
                &pid,
                "r1",
                "T.md",
                "running",
                r#"{"status":"running"}"#,
            )
            .unwrap();
            pid
        };
        std::fs::write(stop_note_file(data.path()), "quit-later").unwrap();
        let m = Master::open(data.path()).unwrap();
        let r = runs::list(&m.db, &pid).unwrap().remove(0);
        let d: Value = serde_json::from_str(&r.data).unwrap();
        assert_eq!(d["stoppedBy"], "quit-later");
        assert_eq!(d["message"], runs::stop_note("quit-later").unwrap());
        assert_eq!(
            *m.cut_off.lock().unwrap(),
            ("quit-later".to_string(), vec![pid.clone()])
        );
        m.keep_start(&pid, &json!({"file": 5}));
        m.resume_one_because(&pid, "quit-later");
        let inbox = crate::inbox::list(&m.db).unwrap();
        let note = inbox
            .iter()
            .find(|i| i.title.starts_with("Plan run not resumed"))
            .unwrap();
        assert!(
            note.text
                .contains("The run of T.md was stopped when Jagnar was quit"),
            "{}",
            note.text
        );
    }

    /// A project added from the master's own terminal (`jagnar-master projects add`), removed or changed reaches the
    /// windows following its list, so an open window shows it without switching machines.
    #[test]
    fn project_list_changes_reach_the_windows_following_it() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let h = heard.clone();
        let streams = move |_: &str| {
            let h = h.clone();
            Sink::new(move |v: Value| {
                h.lock().unwrap().push(v);
                true
            })
        };
        let open = Mutex::new(HashSet::new());
        let first = m
            .dispatch("projects_watch", &json!({"onEvent": "p1"}), &streams, &open)
            .unwrap();
        assert_eq!(first, json!([]));
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        assert_eq!(p["missing"], json!(false));
        call(&m, "projects_redetect", json!({"id": id})).unwrap();
        // g2: moved to a new place, the window hears it like any other change.
        let elsewhere = tempfile::tempdir().unwrap();
        let moved = call(
            &m,
            "projects_move",
            json!({"id": id, "path": elsewhere.path().to_string_lossy()}),
        )
        .unwrap();
        assert_eq!(moved["id"], json!(id));
        call(&m, "projects_remove", json!({"id": id})).unwrap();
        let changes: Vec<Value> = heard
            .lock()
            .unwrap()
            .iter()
            .map(|v| v["change"].clone())
            .collect();
        assert_eq!(
            changes,
            [
                json!("add"),
                json!("update"),
                json!("update"),
                json!("remove")
            ]
        );
        // A failed add tells nobody.
        assert!(
            call(
                &m,
                "projects_add",
                json!({"path": "/no/such/folder/at/all"})
            )
            .is_err()
        );
        assert_eq!(heard.lock().unwrap().len(), 4);
    }

    /// M5a: what the app's core did for This PC's windows, its master does: plan data told to every follower (a
    /// window's write and a run's), the one-time moves out of old window storage, and the chat's attachments.
    #[test]
    fn m5a_plan_data_is_followed_and_the_moved_commands_answer() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let p = call(
            &m,
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
        )
        .unwrap();
        let id = p["id"].as_str().unwrap().to_string();
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let h = heard.clone();
        let streams = move |_: &str| {
            let h = h.clone();
            Sink::new(move |v: Value| {
                h.lock().unwrap().push(v);
                true
            })
        };
        let open = Mutex::new(HashSet::new());
        let first = m
            .dispatch(
                "plan_data_watch",
                &json!({"onEvent": "d1"}),
                &streams,
                &open,
            )
            .unwrap();
        assert_eq!(first, json!([]));
        call(
            &m,
            "plan_data_set",
            json!({"projectId": id, "file": "PLAN.md", "kind": "notes", "value": {"a": 1}}),
        )
        .unwrap();
        assert_eq!(
            heard.lock().unwrap().last().unwrap(),
            &json!({"project_id": id, "file": "PLAN.md", "kind": "notes", "value": {"a": 1}})
        );
        // A run's plan data reaches the followers too, not only the run's watchers.
        let env = m.run_env(&id).unwrap();
        (env.notify)(
            "jagnar-plan-data",
            json!({"project_id": id, "file": "PLAN.md", "kind": "state", "value": 2}),
        );
        assert_eq!(heard.lock().unwrap().last().unwrap()["kind"], "state");

        // The old window copies move in once.
        let n = call(
            &m,
            "plan_data_import",
            json!({"entries": [{"project_id": id, "file": "B.md", "kind": "picks", "value": [1]}]}),
        )
        .unwrap();
        assert_eq!(n, 1);
        let n = call(
            &m,
            "inbox_import",
            json!({"items": [{"id": "old-1", "at": 1, "kind": "info", "title": "An old note"}]}),
        )
        .unwrap();
        assert_eq!(n, 1);
        let list = call(&m, "inbox_list", json!({})).unwrap();
        assert!(
            list.as_array()
                .unwrap()
                .iter()
                .any(|i| i["title"] == "An old note")
        );

        // The chat's attachments and the brain's calls answer here (their own errors, never an unknown command).
        for (cmd, args) in [
            ("attachment_image", json!({"file": "missing.png"})),
            ("attachment_page", json!({"url": "not a page"})),
            (
                "core_decide",
                json!({"setup": "{}", "system": "", "prompt": ""}),
            ),
        ] {
            let e = call(&m, cmd, args).unwrap_err();
            assert!(!e.contains("does not know the command"), "{cmd}: {e}");
        }
    }

    // Migration M0 (docs/MIGRATION-VIEWER.md): every command the app answers is answered by the master too, or it
    // belongs to the interface. M5a/M6 removed the second core: the app answers only INTERFACE (and the links to
    // masters, which a master answers as well), and the window keeps every INTERFACE command on screen.

    /// Commands that stay with the interface (the visual container).
    const INTERFACE: &[&str] = &[
        // The spelling fixes in Jagnar's menu: the pick goes back to this window's own web view.
        "spelling_pick",
        "spelling_suggest",
        "spelling_learn",
        // t1: the tray Quit question in the main window passes the answer on to the master (app_quit_answer).
        "quit_question_answer",
        // Popup notifications, the app itself, this screen's files and data folder.
        "notify_settings",
        "notify_take_start",
        "notify_test",
        "notify_notice",
        // O4: the voice's listening sign (a silent notice, the bubble window).
        "voice_notice",
        "voice_bubble",
        // PLAN-ASSISTANT 7: the face floating on top of everything (its own small window).
        "assistant_float",
        // Owner 2026-12-22: how much of the window other apps cover (the face floats while it is out of sight).
        "window_covered",
        // A chat waiting while another app is in front: this window comes forward or notifies (desktop_notify).
        "chat_front",
        "app_quitting",
        "notify_item",
        "withdraw_items",
        "gate_forget",
        // The window's part of a browser sign-in: this computer's browser and its loopback answer (M2).
        "account_wait",
        "account_cancel",
        "app_info",
        "screen_usage",
        "app_restart",
        "startup_path",
        "data_location_move",
        "data_location_cancel",
        "data_location_remove_old",
        "data_test_build",
        "attachment_file",
        "export_save",
        // The viewer side of the master's port links (M1).
        "port_forward",
        "port_unforward",
        // Coding tools: the interface's, run on the shown machine through the master's pipes (M1, M5).
        "lsp_statuses",
        "lsp_install",
        "lsp_start",
        "lsp_send",
        "lsp_stop",
        "lsp_stop_window",
        "dap_statuses",
        "dap_php",
        "dap_install",
        "dap_start",
        "dap_connect",
        "dap_send",
        "dap_stop",
        "dap_stop_window",
        "inspector_show",
        "inspector_scroll",
        "inspector_pick",
        "inspector_page_text",
        "inspector_close",
        "clipboard_image",
        // The app's own lifecycle (M4c): it stops This PC's master before an update installs.
    ];

    /// The command names of the app's `generate_handler!` list.
    fn window_commands() -> Vec<String> {
        let src = include_str!("desktop.rs");
        // The main window's list is the last one (the small quit-question window, t1, has its own before it).
        let list = &src[src.rfind("generate_handler![").expect("the handler list")..];
        let list = &list[list.find('[').unwrap() + 1..list.find(']').unwrap()];
        list.lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .flat_map(|l| l.split(','))
            .map(|c| c.trim().rsplit("::").next().unwrap_or("").to_string())
            .filter(|c| !c.is_empty())
            .collect()
    }

    /// The commands one master match answers: the string patterns of its top-level arms, from `start` to its
    /// "does not know the command" fallback. Top level = the first arm's indent, so nested matches never count.
    fn arms(src: &str, start: &str, into: &mut HashSet<String>) {
        let from = src
            .find(start)
            .unwrap_or_else(|| panic!("{start} not found"));
        let to = from + src[from..].find("does not know the command").unwrap();
        let mut indent = None;
        for line in src[from..to].lines() {
            let t = line.trim_start();
            let pattern = t.strip_prefix("| ").unwrap_or(t);
            if !pattern.starts_with('"') {
                continue;
            }
            let ind = line.len() - t.len();
            if *indent.get_or_insert(ind) != ind {
                continue;
            }
            let pattern = pattern.split("=>").next().unwrap_or("");
            for name in pattern.split('|') {
                let name = name.trim().trim_matches('"');
                if !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                {
                    into.insert(name.to_string());
                }
            }
        }
    }

    fn master_commands() -> HashSet<String> {
        let mut all = HashSet::new();
        arms(include_str!("master.rs"), "pub fn dispatch(", &mut all);
        arms(include_str!("master_inbox.rs"), "fn inbox(", &mut all);
        arms(include_str!("master_runs.rs"), "fn plan_run(", &mut all);
        arms(include_str!("master_servers.rs"), "fn servers(", &mut all);
        arms(include_str!("master_tasks.rs"), "fn tasks(", &mut all);
        all
    }

    #[test]
    fn answers_every_window_command_or_it_is_the_interfaces() {
        let window = window_commands();
        let master = master_commands();
        assert!(
            window.len() > 30,
            "the handler list was not read ({})",
            window.len()
        );
        assert!(
            master.contains("hello")
                && master.contains("inbox_list")
                && master.contains("plan_run_start")
        );
        let interface: HashSet<&str> = INTERFACE.iter().copied().collect();
        assert_eq!(
            interface.len(),
            INTERFACE.len(),
            "an interface command is listed twice"
        );
        // The links to masters: the app's and a master's own (M3b), so both answer them.
        let links = |c: &str| c.starts_with("remote_");
        let missing: Vec<&String> = window
            .iter()
            .filter(|c| !master.contains(*c) && !interface.contains(c.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "the app answers these but the master does not: {missing:?}. Answer them in the master, or add them to \
             INTERFACE (the screen's own)."
        );
        // M6: no second core. Every command the app answers is the screen's own or a link.
        let core: Vec<&String> = window
            .iter()
            .filter(|c| !interface.contains(c.as_str()) && !links(c))
            .collect();
        assert!(
            core.is_empty(),
            "the app answers these, which are the master's: {core:?}. Remove them from the app."
        );
        let both: Vec<&&str> = INTERFACE.iter().filter(|c| master.contains(**c)).collect();
        assert!(
            both.is_empty(),
            "the master answers these, so they are not the interface's alone: {both:?}"
        );
        let stale: Vec<&str> = INTERFACE
            .iter()
            .copied()
            .filter(|c| !window.iter().any(|w| w == c))
            .collect();
        assert!(
            stale.is_empty(),
            "the app no longer has these, remove them from the list: {stale:?}"
        );
    }

    /// M5a: the window sends a call to This PC's master unless remote.ts keeps it on screen (WINDOW_ONLY). Every
    /// command only the app answers must be kept there, and nothing the app no longer answers.
    #[test]
    fn the_window_keeps_the_interface_commands_on_screen() {
        let src = include_str!("../../src/lib/remote.ts");
        let from = src
            .find("const WINDOW_ONLY")
            .expect("WINDOW_ONLY in remote.ts");
        let list = &src[from..from + src[from..].find("]);").expect("its end")];
        let kept: HashSet<String> = list
            .lines()
            .map(|l| l.split("//").next().unwrap_or("").trim())
            .filter_map(|l| l.strip_prefix('"').and_then(|l| l.split('"').next()))
            .map(str::to_string)
            .collect();
        let window: HashSet<String> = window_commands().into_iter().collect();
        let not_kept: Vec<&&str> = INTERFACE.iter().filter(|c| !kept.contains(**c)).collect();
        assert!(
            not_kept.is_empty(),
            "the window would send these to This PC's master, which does not answer them: {not_kept:?}"
        );
        let gone: Vec<&String> = kept.iter().filter(|c| !window.contains(*c)).collect();
        assert!(
            gone.is_empty(),
            "remote.ts keeps these on screen, but the app no longer answers them: {gone:?}"
        );
    }
}
