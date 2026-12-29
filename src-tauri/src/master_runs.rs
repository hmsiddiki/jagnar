// Plan runs on the master (24z R2d): the same run loop as the desktop, on the master's own projects. A run goes on
// when the desktop disconnects; a connection that wants its news calls `plan_run_watch` (or passes `onEvent` to
// `plan_run_start`) and gets `{"kind": "view", "view": …}` and `{"kind": "agent", "sessionId": …, "event": …}` on
// that stream until it goes away. API keys are the master's own (model_keys.rs), as for agent_start.

use super::{Master, Streams, opt, s, to};
use crate::agent::AgentEvent;
use crate::plan::env::{CoreEnv, Notify};
use crate::plan::finishing::FinishLevel;
use crate::plan::holdask::AnswerChoice;
use crate::plan::live::{RunStart, RunView, Tell, finish_pass, last_run};
use crate::plan::run::run_plan;
use crate::sink::Sink;
use crate::{projects, runs};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The connections that follow each project's run; one that no longer listens is dropped.
#[derive(Default)]
pub struct Watchers(Mutex<HashMap<String, Vec<Sink<Value>>>>);

impl Watchers {
    pub fn add(&self, project_id: &str, sink: Sink<Value>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(project_id.to_string())
            .or_default()
            .push(sink);
    }

    /// PLAN-JUDGE-CHAT step 5: the plan's judge tab has new lines (up to timeline id `last_id`).
    pub(super) fn judge(&self, project_id: &str, plan_id: i64, last_id: i64) {
        self.send(
            project_id,
            json!({"kind": "judge", "planId": plan_id, "lastId": last_id}),
        );
    }

    fn send(&self, project_id: &str, v: Value) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(list) = map.get_mut(project_id) {
            list.retain(|sink| sink.send(v.clone()).is_ok());
        }
    }
}

impl Tell for Watchers {
    fn view(&self, view: &RunView) {
        self.send(&view.project_id, json!({"kind": "view", "view": view}));
    }

    fn agent(&self, project_id: &str, session_id: Option<&str>, event: &AgentEvent) {
        self.send(
            project_id,
            json!({"kind": "agent", "sessionId": session_id, "event": event}),
        );
    }
}

pub(super) fn start_of(args: &Value) -> Result<RunStart, String> {
    let mut start: RunStart = serde_json::from_value(args["start"].clone())
        .map_err(|e| format!("The run's start is not valid: {e}"))?;
    // The master's own keys (its credential store or JAGNAR_KEY_…): the desktop's are never sent to it.
    for setup in start.turns.setups.values_mut() {
        *setup = crate::brain::with_keys(setup, crate::model_keys::get)?;
    }
    Ok(start)
}

/// Where a project's last run start is kept (M5b).
fn start_file(dir: &std::path::Path, project_id: &str) -> Option<std::path::PathBuf> {
    let plain = !project_id.is_empty()
        && project_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    plain.then(|| dir.join("run-starts").join(format!("{project_id}.json")))
}

impl Master {
    pub(super) fn keep_start(&self, project_id: &str, start: &Value) {
        if let Some(f) = start_file(&self.dir, project_id) {
            let _ = std::fs::create_dir_all(f.parent().unwrap_or(&self.dir));
            let _ = std::fs::write(f, start.to_string());
        }
    }

    /// Before an update restarts this master: the runs that only wait for the owner's answers are written down, so
    /// the next master keeps them waiting (not stopped) and starts each again once it is answered.
    pub(super) fn keep_waiting_runs(&self) {
        let waiting = self.runs.waiting_only();
        let file = super::waiting_runs_file(&self.dir);
        if waiting.is_empty() {
            let _ = std::fs::remove_file(file);
        } else {
            let _ = std::fs::write(file, json!(waiting).to_string());
        }
    }

    /// An answer to a question of a run that waited through an update: once none of that run's questions is still
    /// open, the run starts again from its kept start (unless the answer ends it).
    pub(super) fn go_on_after_answer(&self, item: &crate::inbox::InboxItem) {
        let Some(src) = item.source.as_ref() else {
            return;
        };
        let (pid, run_id) = (
            src["projectId"].as_str().unwrap_or(""),
            src["runId"].as_str().unwrap_or(""),
        );
        if pid.is_empty() || run_id.is_empty() || self.runs.busy(pid) {
            return;
        }
        let waited = runs::list(&self.db, pid).ok().is_some_and(|l| {
            l.iter().any(|r| {
                r.id == run_id
                    && r.status == "needs-you"
                    && serde_json::from_str::<Value>(&r.data)
                        .is_ok_and(|d| d["stoppedBy"] == runs::UPDATE_WAITING)
            })
        });
        if !waited {
            return;
        }
        let ends = item
            .answer
            .as_ref()
            .and_then(|a| a.get("choice"))
            .and_then(Value::as_str)
            == Some("end");
        let still_open = crate::inbox::list(&self.db).ok().is_some_and(|all| {
            all.iter().any(|i| {
                i.status == "open"
                    && i.source
                        .as_ref()
                        .is_some_and(|s| s["runId"] == run_id && s["kind"] == "hold")
            })
        });
        if ends || still_open || !runs::take_waiting_through_update(&self.db, run_id) {
            return;
        }
        self.resume_one_because(pid, runs::UPDATE_WAITING);
    }

    /// Runner v2: the start a settled blocker's run goes on with, when no run is going in the project: the project's
    /// kept start (the window's last one), if it is this plan's, from its first open step. None while a run is going
    /// (it picks the reopened step up itself) or when the kept start is another plan's.
    pub(super) fn v2_go_on(&self, project_id: &str, plan_file: &str) -> Option<Value> {
        if self.runs.busy(project_id) {
            return None;
        }
        let mut start = start_file(&self.dir, project_id)
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())?;
        let same = |f: &str| f.replace('\\', "/");
        if start["file"].as_str().map(same) != Some(same(plan_file)) {
            return None;
        }
        start["resume"] = Value::Null;
        Some(start)
    }

    /// M5b: after a shutdown, with "Start Jagnar when Windows starts" on, This PC's runs that were cut off go on by
    /// themselves (half a minute after start, so its start-up commands answer first), each said in the Inbox. With
    /// the setting off, the window shows the stop with Resume and offers the setting. s10: runs stopped by the Quit
    /// question's "Go on next time" go on at this start whatever the setting (10 seconds after it).
    pub fn resume_cut_off(self: &Arc<Self>) {
        let (why, projects) =
            std::mem::take(&mut *self.cut_off.lock().unwrap_or_else(|e| e.into_inner()));
        if projects.is_empty() || !self.app_data {
            return;
        }
        let wait = match why.as_str() {
            "quit-later" => 10,
            "shutdown" if crate::sign_in_start::is_on().unwrap_or(false) => 30,
            _ => return,
        };
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            let Some(m) = me.upgrade() else { return };
            for pid in projects {
                m.resume_one_because(&pid, &why);
            }
        });
    }

    /// Starts a cut-off run again with its kept start and says so in the Inbox, saying why it was cut off: a
    /// shutdown, or Quit's "Go on next time" (`quit-later`).
    pub(super) fn resume_one_because(&self, project_id: &str, why: &str) {
        let answered = why == runs::UPDATE_WAITING;
        let (cut, started) = match why {
            "quit-later" => (
                "stopped when Jagnar was quit, to go on at its next start",
                "Jagnar started again and",
            ),
            runs::UPDATE_WAITING => (
                "waiting for your answer when Jagnar updated",
                "You answered and",
            ),
            _ => (
                "cut off when the computer shut down",
                "Jagnar started with the computer and",
            ),
        };
        let name = projects::get(&self.db, project_id)
            .map(|p| p.name)
            .unwrap_or_else(|_| "a project".into());
        let Some(mut start) = start_file(&self.dir, project_id)
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return;
        };
        // A new start on the plan: its done steps stay done; a step that was cut off starts again.
        start["resume"] = Value::Null;
        // Named by the run that was cut off (its kept start may not say).
        let file = runs::list(&self.db, project_id)
            .ok()
            .and_then(|l| l.into_iter().next())
            .map(|r| r.file)
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| "its plan".into());
        let no_stream = |_: &str| Sink::new(|_: Value| true);
        let args = json!({"projectId": project_id, "start": start});
        let (title, text, kind_of) = match self.plan_run("plan_run_start", &args, &no_stream) {
            // The owner answered and expects it to go on: nothing to tell.
            Ok(_) if answered => return,
            Ok(_) => (
                format!("Plan run resumed on its own: {name}"),
                format!(
                    "The run of {file} was {cut}. {started} the run goes on from where it stopped."
                ),
                "info",
            ),
            Err(e) => (
                format!("Plan run not resumed: {name}"),
                format!(
                    "The run of {file} was {cut} and could not go on by itself: {}. Open the plan and choose Resume.",
                    e.trim_end_matches('.')
                ),
                "problem",
            ),
        };
        let item = crate::inbox::NewItem {
            kind_of: kind_of.into(),
            kind: "run-resumed".into(),
            title,
            text,
            key: None,
            open: None,
            form: None,
            source: None,
        };
        if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
            (self.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
        }
    }

    /// b8: an Inbox item for a plan run that ended in an error before it ran (its check, its plan file, its agent).
    pub(super) fn tell_not_started(&self, project_id: &str, file: &str, why: &str) {
        let name = projects::get(&self.db, project_id)
            .map(|p| p.name)
            .unwrap_or_else(|_| "a project".into());
        let file = if file.is_empty() { "its plan" } else { file };
        let item = crate::inbox::NewItem {
            kind_of: "problem".into(),
            kind: "run-not-started".into(),
            title: format!("Plan run did not start: {name}"),
            text: format!(
                "The run of {file} ended before its first step: {}. Fix that, then start the run again.",
                why.trim_end_matches('.')
            ),
            key: None,
            open: None,
            form: None,
            source: None,
        };
        if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
            (self.inbox_teller())(&json!({"change": "add", "item": added, "new": new}));
        }
    }

    pub(super) fn me(&self) -> Result<Arc<Master>, String> {
        self.me
            .get()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| "The master is not shared yet.".to_string())
    }

    pub(super) fn run_env(&self, project_id: &str) -> Result<CoreEnv<'_>, String> {
        let watchers = self.watchers.clone();
        let tell_inbox = self.inbox_teller();
        let plan_data_watchers = self.plan_data_watchers.clone();
        let pid = project_id.to_string();
        // What the window hears as events on the desktop goes to the watching connections here; Inbox changes also go
        // to the connections that follow the Inbox (a desktop that does not watch this run still sees its questions).
        let notify: Notify = Arc::new(move |event: &str, value: Value| {
            if event == "jagnar-inbox" {
                tell_inbox(&value);
            }
            // The run's plan data reaches every window that follows it, not only those watching this run.
            if event == "jagnar-plan-data" {
                plan_data_watchers.send(&value);
            }
            watchers.send(
                &pid,
                json!({"kind": "event", "event": event, "value": value}),
            );
        });
        Ok(CoreEnv {
            db: self.db.clone(),
            agents: &self.agents,
            indexes: &self.indexes,
            project: projects::get(&self.db, project_id)?,
            notify,
            real_root: None,
            scratch: None,
        })
    }

    fn watch(&self, project_id: &str, args: &Value, stream: Streams) {
        if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
            self.watchers.add(project_id, stream(&name));
        }
    }

    /// The `plan_run_*` commands.
    pub(super) fn plan_run(
        &self,
        cmd: &str,
        args: &Value,
        stream: Streams,
    ) -> Result<Value, String> {
        let pid = s(args, "projectId");
        let sh = || self.runs.shared(&pid);
        match cmd {
            // A start from a handler without the window's settings (the phone, PLAN-MOBILE step 7): the project's
            // kept start (the window's last one: agent, models, Team, rules; else the master's newest without its rules)
            // on `file`, from its first open step. A run of that plan paused in a step goes on in that step's session.
            "plan_run_start_kept" => {
                let file = s(args, "file");
                if file.is_empty() {
                    return Err("Which plan? No plan file was given.".into());
                }
                if file.contains("..") || std::path::Path::new(&file).is_absolute() {
                    return Err("Name the plan file inside the project.".into());
                }
                // As a terminal's `plan run`: this project's kept start, else the master's newest without its rules;
                // the last plan's own waits, checks and budget left out; the agent where the settings send it now.
                let name = projects::get(&self.db, &pid)?.name;
                let kept = super::cli_plan::kept_start(&self.dir, &pid)
                    .map_err(|_| "This computer has not run a plan yet, so the phone does not know which agent, models and permission mode to use. Start one plan run from a Jagnar window on it once; then runs can start from the phone.".to_string())?;
                let settings = Value::Object(crate::settings::get_all(&self.db)?);
                let mut start = super::cli_plan::with_current_agent(
                    super::cli_plan::start_from(kept, &name, &file, None, None),
                    &settings,
                );
                start["checkFirst"] = Value::Null;
                let paused = runs::list(&self.db, &pid)
                    .ok()
                    .and_then(|l| last_run(&l, Some(&file)))
                    .filter(|r| r.status == crate::plan::runner::RunStatus::Paused);
                if let Some(p) = paused.and_then(|r| r.paused_session) {
                    let had = crate::agent::list_sessions(&self.db, &pid)
                        .ok()
                        .and_then(|l| l.into_iter().find(|x| x.id == p.session_id));
                    start["resume"] = json!({
                        "sessionId": p.session_id,
                        "model": p.model,
                        "section": p.section,
                        "base": {
                            "cost": had.as_ref().map_or(0.0, |x| x.cost_usd),
                            "input": had.as_ref().map_or(0, |x| x.input_tokens),
                            "output": had.as_ref().map_or(0, |x| x.output_tokens),
                            "ms": had.as_ref().map_or(0, |x| x.duration_ms),
                        },
                        "text": "You paused this step at the owner's request and the run now resumes: go on from where you stopped (your Progress note is in the step's log).",
                        "isNote": true,
                    });
                }
                let mut again = json!({"projectId": pid, "start": start});
                if let Some(name) = args.get("onEvent") {
                    again["onEvent"] = name.clone();
                }
                self.plan_run("plan_run_start", &again, stream)
            }
            "plan_run_start" => {
                let project = projects::get(&self.db, &pid)?;
                // A real start (2026-12-03): a window still showed a plan's old address after the plan was moved
                // into another folder; four starts each ended as an Inbox problem. Said to the caller at once.
                let wanted = args["start"]["file"].as_str().unwrap_or("");
                if !wanted.is_empty()
                    && !crate::files::resolve(std::path::Path::new(&project.path), wanted)
                        .is_ok_and(|f| f.is_file())
                {
                    return Err(format!(
                        "The plan {wanted} is not there any more (moved or renamed). Pick it again in the plan list."
                    ));
                }
                let setup = start_of(args)?.setup();
                // Said to the caller at once (the window or terminal), not as a run that ends straight away.
                if let Some(why) = crate::agent::missing(&setup.provider) {
                    return Err(why);
                }
                // M5b: kept so a run cut off by a shutdown can go on by itself after the restart (no keys in it).
                self.keep_start(&pid, &args["start"]);
                self.watch(&pid, args, stream);
                let me = self.me()?;
                let p = pid.clone();
                // y9-1: a start without a window (a terminal) asks for the check before the run; the window makes
                // its own in the Run panel and sends what it settled.
                let check_first = args["start"]["checkFirst"].as_bool() == Some(true);
                let file = args["start"]["file"].as_str().unwrap_or("").to_string();
                // PLAN-RUNNER-V2 29a: with the machine's `runner_v2` setting on, the run goes to runner v2 (its start form
                // stands in for v1's check before the run); off, v1 as before.
                let v2 = runner_v2_on(&self.db);
                to(self.runs.start_run(&pid, self.watchers.clone(), move |sh| {
                    let out = (|| {
                        let mut env = me.run_env(&p)?;
                        let mut setup = setup;
                        // PLAN-RUNNER-V2 64: a v2 run works on its own copy unless the owner said otherwise.
                        setup.options.copy_first = copy_first_default(v2, setup.options.copy_first);
                        let copy_id = copy_first_start(&mut env, &mut setup)?;
                        if v2 {
                            let place = v2_place(&env, copy_id);
                            return crate::plan::v2::start::run_v2(&env.db, &env, sh, setup, place);
                        }
                        if check_first {
                            let c = crate::plan::headless_check::check_before_run(&env, &setup).map_err(|e| {
                                format!("The check before the run did not answer ({e}). Start it again, or with --no-check.")
                            })?;
                            let o = &mut setup.options;
                            o.wait_before.get_or_insert_with(Vec::new).extend(c.wait_before);
                            o.extra_checks.get_or_insert_with(Vec::new).extend(c.extra_checks);
                        }
                        let run = run_plan(&env, sh, setup);
                        if let (Some(id), Ok(r)) = (&copy_id, &run) {
                            copy_first_end(&env, id, r);
                        }
                        run
                    })();
                    // b8: a run that ended in an error before it ran is said in the Inbox; a terminal started with
                    // --no-follow (or a window that was closed) would otherwise never hear why.
                    if let Err(e) = &out {
                        me.tell_not_started(&p, &file, e);
                    }
                    out
                }))
            }
            "plan_run_finish" => {
                let start = start_of(args)?;
                if let Some(why) = crate::agent::missing(&start.provider) {
                    return Err(why);
                }
                let level: FinishLevel =
                    serde_json::from_value(args["level"].clone()).map_err(|e| e.to_string())?;
                let run = match sh().run().filter(|r| r.project_id == pid) {
                    Some(r) => r,
                    None => {
                        let file = (!start.file.is_empty()).then_some(start.file.as_str());
                        last_run(&runs::list(&self.db, &pid)?, file)
                            .ok_or("This project has no run to finish.")?
                    }
                };
                self.watch(&pid, args, stream);
                let me = self.me()?;
                let p = pid.clone();
                let setup = start.setup();
                to(self
                    .runs
                    .start_finish(&pid, self.watchers.clone(), move |sh| {
                        Ok(finish_pass(&me.run_env(&p)?, sh, setup, run, level))
                    }))
            }
            "plan_run_watch" | "plan_run_state" => {
                if cmd == "plan_run_watch" {
                    self.watch(&pid, args, stream);
                }
                if sh().run().is_none()
                    && let Some(r) = last_run(&runs::list(&self.db, &pid)?, None)
                {
                    self.runs.show_last(&pid, r);
                }
                to(Ok(self.runs.view(&pid)))
            }
            "plan_run_active" => to(Ok(self.runs.active())),
            // Return points (owner 2026-12-02): what a run kept before it started, and putting it back.
            "plan_run_return_point" => to(Ok(crate::return_points::info(&s(args, "runId")))),
            // Copy-first: the copy's state, and the owner's "Apply anyway" / "Throw the copy away".
            "plan_run_copy" => to(Ok(crate::copy_first::info(&s(args, "copyId")))),
            // The copy a run of this plan goes on in (the window's check then reads the copy, not the project).
            "plan_run_copy_next" => {
                let file = s(args, "file");
                if file.is_empty()
                    || file.contains("..")
                    || std::path::Path::new(&file).is_absolute()
                {
                    return Err("Name the plan file inside the project.".into());
                }
                copy_next(&self.db, &pid, &file)
            }
            "plan_run_copy_size" => {
                let root = std::path::PathBuf::from(projects::get(&self.db, &pid)?.path);
                let (files, bytes) = crate::copy_first::measure(&root);
                to(Ok(json!({"files": files, "bytes": bytes})))
            }
            "plan_run_copy_apply" | "plan_run_copy_throw" => {
                if self.runs.active().contains(&pid) {
                    return Err("A run is going on in this project; wait for it to end.".into());
                }
                let id = s(args, "copyId");
                if cmd == "plan_run_copy_throw" {
                    return to(crate::copy_first::throw_away(&id));
                }
                let said = crate::copy_first::apply(&id)?;
                // The return point learns the project as the apply left it.
                let root = std::path::PathBuf::from(projects::get(&self.db, &pid)?.path);
                let run_id = s(args, "runId");
                if !run_id.is_empty() {
                    let _ = crate::return_points::close(&root, &run_id);
                }
                to(Ok(said))
            }
            "plan_run_rewind" => {
                if self.runs.active().contains(&pid) {
                    return Err(
                        "A run is going on in this project; stop it before rewinding.".into(),
                    );
                }
                let root = std::path::PathBuf::from(projects::get(&self.db, &pid)?.path);
                to(crate::return_points::rewind(
                    &root,
                    &s(args, "runId"),
                    args["force"].as_bool().unwrap_or(false),
                ))
            }
            // Every screen following the run hears at once that it is stopping or pausing (the step's turn ends later).
            "plan_run_stop" => {
                sh().stop();
                self.watchers.view(&self.runs.view(&pid));
                Ok(Value::Null)
            }
            "plan_run_pause" => {
                sh().pause();
                self.watchers.view(&self.runs.view(&pid));
                Ok(Value::Null)
            }
            "plan_run_finish_without" => {
                sh().finish_without();
                Ok(Value::Null)
            }
            "plan_run_answer" => {
                let choice: AnswerChoice =
                    serde_json::from_value(args["choice"].clone()).map_err(|e| e.to_string())?;
                sh().answer(
                    &s(args, "step"),
                    choice,
                    &opt(args, "text").unwrap_or_default(),
                );
                Ok(Value::Null)
            }
            "plan_run_message" => {
                sh().owner_message(&s(args, "text"));
                Ok(Value::Null)
            }
            "plan_run_tell" => {
                sh().controls.tell_agent(&s(args, "text"));
                Ok(Value::Null)
            }
            "plan_run_interrupt" => {
                sh().controls.interrupt();
                Ok(Value::Null)
            }
            "plan_run_model" => {
                sh().controls.switch_model(&s(args, "model"));
                Ok(Value::Null)
            }
            "plan_run_mode" => {
                sh().controls.set_mode(&s(args, "mode"));
                Ok(Value::Null)
            }
            // Y10 d7: what earlier checks in this project missed, for the window's check before the run.
            "plan_run_check_lessons" => {
                let env = self.run_env(&pid)?;
                to(Ok(crate::plan::check_more::lessons(&env)))
            }
            // Y10 d1-d5: the window's "Check and start" hands the check's answer here: what the steps need is tried
            // on this machine (holds for what is missing), and grants, eyes, the end check and promises are kept.
            "plan_run_check_settle" => {
                use crate::plan::env::RunEnv;
                use crate::plan::preflight::{RiskChoice, parse_preflight};
                let env = self.run_env(&pid)?;
                let file = s(args, "file");
                let found = parse_preflight(&s(args, "answer"));
                let choices: HashMap<usize, RiskChoice> = args["risky"]
                    .as_object()
                    .map(|m| {
                        m.iter()
                            .filter_map(|(k, v)| {
                                Some((k.parse().ok()?, serde_json::from_value(v.clone()).ok()?))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let text = env.read(&file)?.text;
                let steps = crate::plan::tasklist::parse_plan(&text).steps;
                let settings = env.project_settings().unwrap_or_default();
                let plan_rules = crate::run_rules::plan_rules(&text);
                let recipe = crate::test_build::plan_test_build(&text)
                    .filter(crate::test_build::TestBuild::is_set)
                    .unwrap_or(settings.test_build);
                let first = s(args, "firstStep");
                let mut holds = crate::plan::check_more::probe(&env, &found, &steps, &first);
                for h in crate::plan::check_more::probe_test_build(&env, &recipe, &steps) {
                    if !holds.iter().any(|x| x.step == h.step) {
                        holds.push(h);
                    }
                }
                // The real end-to-end check the run rules refuse waits for the owner (shown on the card first).
                if let Some(h) = crate::plan::check_more::end_check_hold(
                    &env,
                    &found,
                    &steps,
                    &s(args, "mode"),
                    plan_rules.as_ref(),
                ) {
                    crate::plan::check_more::add_end_check_hold(&mut holds, h);
                }
                // Shown on the card first (apply false: only tried), kept once the owner starts.
                let applied = if args["apply"].as_bool() == Some(false) {
                    crate::plan::check_more::Applied::default()
                } else {
                    crate::plan::check_more::apply(
                        &env,
                        &file,
                        &found,
                        &choices,
                        &s(args, "mode"),
                        plan_rules.as_ref(),
                    )
                };
                Ok(json!({
                    "holds": holds,
                    "notes": applied.notes,
                    "said": applied.said,
                }))
            }
            // Runner v2's start form (plan/v2/startform.rs): the plan's form, if any; the plan agent's question (the
            // window asks it as it asks the v1 check); its answer taken as the form's proposals; the owner's one
            // signature. A plan with no v2 rows answers {"plan": false} and the window shows nothing.
            "plan_run_start_form" => {
                use crate::plan::v2::{db as v2db, startform};
                let file = s(args, "file");
                // With runner v2 on, a Markdown plan becomes a v2 plan here, so its start form shows before the
                // first run (it was imported only when the run started, and that run went without a form). A file
                // that cannot be read stays no plan.
                if runner_v2_on(&self.db) && !file.is_empty() {
                    let env = self.run_env(&pid)?;
                    let _ = crate::plan::v2::start::plan_of(&env.db, &env, &file);
                }
                // With runner v2 off the run goes to v1, so no plan is a v2 plan here (even one imported before).
                if !runner_v2_on(&self.db) {
                    return Ok(json!({"plan": false, "form": null}));
                }
                let Some(plan) =
                    v2db::plan_find(&self.db, &pid, &file).map_err(|e| e.to_string())?
                else {
                    return Ok(json!({"plan": false, "form": null}));
                };
                // The plan's judge reads the plan before the start form is made (owner 2026-12-11).
                let read = crate::plan::v2::judgeread::needs_read(&self.db, plan.id)
                    .map_err(|e| e.to_string())?;
                let form = startform::form_scoped(&self.db, plan.id, &start_scope(args))
                    .map_err(|e| e.to_string())?;
                Ok(json!({"plan": true, "form": form, "needsRead": read}))
            }
            // The plan's judge reads the plan (plan/v2/judgeread.rs): its question, asked by the window as it asks the
            // start form's, then its answer written into the plan's steps.
            "plan_run_judge_read_prompt" => {
                let file = s(args, "file");
                let (plan_id, _) = self.start_form_plan(&pid, &file)?;
                let text = crate::plan::env::RunEnv::read(&self.run_env(&pid)?, &file)?.text;
                crate::plan::v2::judgeread::prompt(&self.db, plan_id, &text)
                    .map(Value::String)
                    .map_err(|e| e.to_string())
            }
            "plan_run_judge_read_take" => {
                let file = s(args, "file");
                let (plan_id, _) = self.start_form_plan(&pid, &file)?;
                let text = crate::plan::env::RunEnv::read(&self.run_env(&pid)?, &file)?.text;
                to(crate::plan::v2::judgeread::take(
                    &self.db,
                    plan_id,
                    &text,
                    &s(args, "answer"),
                ))
            }
            "plan_run_start_form_prompt" => {
                let (plan_id, known) = self.start_form_plan(&pid, &s(args, "file"))?;
                to(crate::plan::v2::startform::prompt(
                    &self.db, plan_id, &known,
                ))
            }
            "plan_run_start_form_propose" => {
                let (plan_id, known) = self.start_form_plan(&pid, &s(args, "file"))?;
                to(crate::plan::v2::startform::take(
                    &self.db,
                    plan_id,
                    &known,
                    &s(args, "answer"),
                ))
            }
            // The start form's chat (step 66): the plan agent's question for the owner's message (the window asks it
            // as it asks for the form), then its answer taken: changes are held until the owner agrees in the chat.
            "plan_run_start_form_chat_prompt" => {
                let (plan_id, known) = self.start_form_plan(&pid, &s(args, "file"))?;
                // What the owner typed in the form and has not signed yet (a secret's value is never in it).
                let draft: Vec<crate::plan::v2::startform::Answer> = match args.get("draft") {
                    Some(d) if !d.is_null() => serde_json::from_value(d.clone())
                        .map_err(|e| format!("The form's answers could not be read: {e}"))?,
                    _ => Vec::new(),
                };
                to(crate::plan::v2::startform::chat_prompt(
                    &self.db,
                    plan_id,
                    &known,
                    &s(args, "said"),
                    &draft,
                ))
            }
            "plan_run_start_form_chat" => {
                let (plan_id, known) = self.start_form_plan(&pid, &s(args, "file"))?;
                to(crate::plan::v2::startform::chat_take(
                    &self.db,
                    plan_id,
                    &known,
                    &s(args, "said"),
                    &s(args, "answer"),
                ))
            }
            // The owner's own words on a choice about a step only he can do: the question for the reader (the window asks
            // the model), then its answer taken: the mode (leave_open / skip / do_it), or null when it is unclear.
            "plan_run_start_form_mode_prompt" => {
                let (plan_id, _) = self.start_form_plan(&pid, &s(args, "file"))?;
                let item = args["itemId"].as_i64().ok_or("Name the item (itemId).")?;
                to(crate::plan::v2::startform::mode_prompt(
                    &self.db,
                    plan_id,
                    item,
                    &s(args, "said"),
                ))
            }
            "plan_run_start_form_mode" => Ok(json!({
                "mode": crate::plan::v2::startform::mode_take(&s(args, "answer")).map(|m| m.as_str())
            })),
            "plan_run_start_form_sign" => {
                use crate::plan::v2::startform::{self, Answer};
                let (plan_id, _) = self.start_form_plan(&pid, &s(args, "file"))?;
                let answers: Vec<Answer> = serde_json::from_value(args["answers"].clone())
                    .map_err(|e| format!("The answers could not be read: {e}"))?;
                let scope = start_scope(args);
                // F58: a run that ended waiting for this form goes on once it is signed, as its words promised.
                let waited = startform::run_waited(&self.db, plan_id).map_err(|e| e.to_string())?;
                // A secret's value goes to the credential store only.
                let mut out = to(startform::sign_scoped(
                    &self.db,
                    plan_id,
                    &answers,
                    &|project, name, value| crate::secrets::set(project, name, value),
                    &scope,
                ))?;
                if waited
                    && startform::waits_for(&self.db, plan_id, &scope)
                        .map_err(|e| e.to_string())?
                        .is_none()
                {
                    let file = s(args, "file");
                    self.v2_run_goes_on(&pid, &file, None, "The run goes on now.", &mut out);
                }
                Ok(out)
            }
            // Runner v2's run screen (plan/v2/screen.rs): doing now, waiting for and spend per step, and the timeline
            // after an id (and before one when paging back; a page size only when the window asks for one). A plan
            // with no v2 rows answers {"plan": false} and the window shows nothing.
            "plan_run_v2_screen" => {
                use crate::plan::v2::{db as v2db, screen};
                let Some(plan) =
                    v2db::plan_find(&self.db, &pid, &s(args, "file")).map_err(|e| e.to_string())?
                else {
                    return Ok(json!({"plan": false, "screen": null}));
                };
                let screen = screen::screen(&self.db, plan.id).map_err(|e| e.to_string())?;
                Ok(json!({"plan": true, "screen": screen}))
            }
            // A remembered owner decision taken back on the run screen (the owner confirmed it there): it holds no
            // longer, also in a step at work.
            "plan_run_v2_forget" => {
                use crate::plan::v2::{blockers, db as v2db};
                let Some(plan) =
                    v2db::plan_find(&self.db, &pid, &s(args, "file")).map_err(|e| e.to_string())?
                else {
                    return Err("This plan is not a v2 plan.".into());
                };
                let id = args["id"].as_i64().ok_or("Name the decision (id).")?;
                let project = v2db::plan_project(&self.db, plan.id).map_err(|e| e.to_string())?;
                let g = blockers::take_back(
                    &self.db,
                    &project,
                    plan.id,
                    None,
                    None,
                    id,
                    "taken back on the run screen",
                )
                .map_err(|e| e.to_string())?
                .ok_or("That decision is not in force in this project.")?;
                Ok(json!({"takenBack": g.reminder()}))
            }
            // The owner's own word on a step from the Plan view (plan/v2/ownerstep.rs): "again" opens a step set
            // aside or skipped, "skip" leaves one. The rows change and the plan file is written again from them.
            "plan_run_v2_step" => {
                use crate::plan::v2::{db as v2db, ownerstep};
                let file = s(args, "file");
                let Some(plan) =
                    v2db::plan_find(&self.db, &pid, &file).map_err(|e| e.to_string())?
                else {
                    return Err("This plan is not a v2 plan.".into());
                };
                let act =
                    ownerstep::Act::parse(&s(args, "act")).ok_or("The act is again or skip.")?;
                let said = self.v2_owner_step(&pid, plan.id, &file, &s(args, "number"), act)?;
                Ok(json!({"said": said}))
            }
            "plan_run_v2_timeline" => {
                use crate::plan::v2::{db as v2db, screen};
                let Some(plan) =
                    v2db::plan_find(&self.db, &pid, &s(args, "file")).map_err(|e| e.to_string())?
                else {
                    return Ok(json!({"lines": [], "moreBefore": false}));
                };
                let after = args["after"].as_i64().unwrap_or(0);
                let before = args["before"].as_i64();
                let size = args["size"].as_u64().map(|n| n as usize);
                to(screen::page(&self.db, plan.id, after, before, size).map_err(|e| e.to_string()))
            }
            // Runner v2's blocker and plan change cards answered so the answer acts on the run (master_v2_answer.rs).
            "plan_run_v2_answer" => self.v2_answer(&pid, args),
            // F54: words typed in a finished run's session go to the plan's chat (master_v2_answer.rs).
            "plan_run_session_say" => self.v2_session_say(&pid, args),
            // A blocker's chat (talk, an answer by meaning, "do it here") on the project's run handle; while a run is
            // going the words are read as an answer only (master_v2_answer.rs).
            "plan_run_v2_chat" => self.v2_chat(&pid, args, stream),
            // Runner v2's end report (plan/v2/report.rs) of the plan's newest run (or `runId`), and the owner's end
            // choice: apply the copy, open a PR (only when the project has a GitHub remote and gh works here) or keep.
            // The choice is written into the run's timeline. A plan with no v2 rows answers {"plan": false}.
            "plan_run_v2_report" => {
                use crate::plan::v2::{db as v2db, report};
                let Some(plan) =
                    v2db::plan_find(&self.db, &pid, &s(args, "file")).map_err(|e| e.to_string())?
                else {
                    return Ok(json!({"plan": false, "report": null}));
                };
                let root = std::path::PathBuf::from(projects::get(&self.db, &pid)?.path);
                let run_id = opt(args, "runId");
                let r = report::report(
                    &self.db,
                    plan.id,
                    run_id.as_deref(),
                    &root,
                    &report::GhForge,
                )
                .map_err(|e| e.to_string())?;
                Ok(json!({"plan": true, "report": r}))
            }
            // Step 52: the owner overturns a question the plan's judge settled alone (`entry`, from the report's
            // "Decided by the judge") with their own word; a step at work hears it at once through the run's controls.
            "plan_run_v2_overturn" => {
                use crate::plan::v2::{db as v2db, runjudge};
                let plan = v2db::plan_find(&self.db, &pid, &s(args, "file"))
                    .map_err(|e| e.to_string())?
                    .ok_or("This plan is not a runner v2 plan here.")?;
                let entry = args["entry"].as_i64().ok_or("Which answer of the judge?")?;
                let shared = self.runs.busy(&pid).then(|| self.runs.shared(&pid));
                let r = runjudge::overturn(
                    &self.db,
                    plan.id,
                    entry,
                    &s(args, "words"),
                    shared.as_ref().map(|h| &h.controls),
                )?;
                self.watchers.view(&self.runs.view(&pid));
                to(Ok::<_, String>(r))
            }
            "plan_run_v2_end" => {
                use crate::plan::v2::{db as v2db, report, screen};
                if self.runs.active().contains(&pid) {
                    return Err("A run is going on in this project; wait for it to end.".into());
                }
                let plan = v2db::plan_find(&self.db, &pid, &s(args, "file"))
                    .map_err(|e| e.to_string())?
                    .ok_or("This plan is not a runner v2 plan here.")?;
                let run_id = match opt(args, "runId").filter(|r| !r.is_empty()) {
                    Some(id) => id,
                    None => {
                        screen::newest_run(&self.db, plan.id)
                            .map_err(|e| e.to_string())?
                            .ok_or("This plan has no run yet.")?
                            .id
                    }
                };
                let root = std::path::PathBuf::from(projects::get(&self.db, &pid)?.path);
                to(report::choose(
                    &self.db,
                    plan.id,
                    &run_id,
                    &s(args, "choice"),
                    &root,
                    &report::GhForge,
                ))
            }
            // Runner v2's retro after a run (plan/v2/retro.rs): the small model's question (null when the run has had
            // its retro), then the retro with the model's answer (null answer: no model answered; `by` says who did).
            // The code's own findings are kept either way; runner mistakes go into the project's DEVELOPMENT-TASKLIST.md.
            "plan_run_v2_retro_prompt" | "plan_run_v2_retro" => {
                use crate::plan::v2::{db as v2db, retro, screen};
                let plan = v2db::plan_find(&self.db, &pid, &s(args, "file"))
                    .map_err(|e| e.to_string())?
                    .ok_or("This plan is not a runner v2 plan here.")?;
                let run_id = match opt(args, "runId").filter(|r| !r.is_empty()) {
                    Some(id) => id,
                    None => {
                        screen::newest_run(&self.db, plan.id)
                            .map_err(|e| e.to_string())?
                            .ok_or("This plan has no run yet.")?
                            .id
                    }
                };
                let root = std::path::PathBuf::from(projects::get(&self.db, &pid)?.path);
                if cmd == "plan_run_v2_retro_prompt" {
                    return Ok(
                        json!({"prompt": retro::window_prompt(&self.db, plan.id, &run_id, &root)?}),
                    );
                }
                let answer = args["answer"].as_str();
                let by = Some(s(args, "by"))
                    .filter(|b| !b.is_empty())
                    .unwrap_or_else(|| "the small model".into());
                to(retro::run(
                    &self.db,
                    &self.db,
                    plan.id,
                    &run_id,
                    &root,
                    &root.join(retro::TASKLIST),
                    answer,
                    &by,
                ))
            }
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }

    /// The v2 plan of `file` in the project and what the start form knows: the project folder, its secrets' names
    /// (never their values) and its memory.
    fn start_form_plan(
        &self,
        project_id: &str,
        file: &str,
    ) -> Result<(i64, crate::plan::v2::startform::Known), String> {
        use crate::plan::env::RunEnv;
        let plan = crate::plan::v2::db::plan_find(&self.db, project_id, file)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{file} is not a runner v2 plan here."))?;
        let root = std::path::PathBuf::from(projects::get(&self.db, project_id)?.path);
        let memory = self.run_env(project_id)?.project_memory();
        Ok((
            plan.id,
            crate::plan::v2::startform::Known {
                root,
                secrets: crate::secrets::names(project_id),
                memory,
            },
        ))
    }
}

/// The steps a run is limited to, as the window sends them with the start form's commands (`ranges`: "1-2, 5";
/// `onlyStep`: the one step of an "Only this one step" run). Neither: the whole plan, as before.
fn start_scope(args: &Value) -> crate::plan::v2::startform::Scope {
    crate::plan::v2::startform::Scope::new(
        args.get("ranges").and_then(Value::as_str),
        args.get("onlyStep").and_then(Value::as_str),
    )
}

/// Whether this machine's settings send plan runs to runner v2 (`runner_v2`, on by default; false: the v1 runner).
pub(super) fn runner_v2_on(db: &crate::store::Db) -> bool {
    crate::settings::get_all(db).is_ok_and(|s| crate::plan::v2::run::on(&s))
}

/// Where a v2 run works: the project (or its copy, with the real project beside it), the master's database file and
/// program for the runner tools, and the project's secrets for the checks.
pub(super) fn v2_place(
    env: &CoreEnv<'_>,
    copy_id: Option<String>,
) -> crate::plan::v2::start::Place {
    let db_file = env
        .db
        .conn()
        .path()
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    crate::plan::v2::start::Place {
        root: std::path::PathBuf::from(&env.project.path),
        real_root: env.real_root.clone(),
        db_file,
        exe: crate::data_location::current_exe().unwrap_or_default(),
        copy_id,
        vars: crate::secrets::env(&env.project.id),
    }
}

/// Copy-first (the run's own option; the default for a runner v2 run since step 64): the copy is made beside the project and the run's world
/// becomes the copy; the real project keeps the return point. Answers the copy's id.
/// Whether a run works on a copy (step 64, owner 2026-12-10): a runner v2 run does unless the owner unticked it, so
/// the owner's folder and database are never changed while it runs; a v1 run only when asked.
pub(super) fn copy_first_default(v2: bool, asked: Option<bool>) -> Option<bool> {
    if v2 {
        Some(asked != Some(false))
    } else {
        asked
    }
}

pub(super) fn copy_first_start(
    env: &mut CoreEnv<'_>,
    setup: &mut crate::plan::run::RunSetup,
) -> Result<Option<String>, String> {
    let real = std::path::PathBuf::from(&env.project.path);
    // A run that goes on (Resume, after an update or a shutdown) goes on in its plan's copy while that copy is still
    // being worked on: a new copy would leave the done steps behind, the real project would miss them (found 2026-12-03).
    let last = setup
        .options
        .copy_id
        .clone()
        .or_else(|| last_copy_id(&env.db, &env.project.id, &setup.file));
    if let Some(st) = last.and_then(|id| crate::copy_first::going_on(&id, &real)) {
        env.real_root = Some(real);
        env.scratch = Some(crate::copy_first::auto_mode_note(&st));
        env.project.path = st.copy.clone();
        setup.options.copy_first = Some(true);
        setup.options.copy_id = Some(st.run_id.clone());
        return Ok(Some(st.run_id));
    }
    if setup.options.copy_first != Some(true) {
        return Ok(None);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let also: Vec<String> = vec![crate::plan::run::folder_of(&setup.file)]
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect();
    let st = crate::copy_first::make(&real, &id, &also).map_err(|e| {
        format!("The copy for this run could not be made ({e}). Untick \"Work on a copy\" (or \"Work on a copy first\") to run in the project itself.")
    })?;
    env.real_root = Some(real);
    env.scratch = Some(crate::copy_first::auto_mode_note(&st));
    env.project.path = st.copy.clone();
    setup.options.copy_id = Some(id.clone());
    Ok(Some(id))
}

/// The copy-first run ended: with every step done its work is applied to the project (and the return point learns
/// the project as the apply left it); otherwise the copy is kept. Said in the Inbox either way.
fn copy_first_end(env: &CoreEnv<'_>, id: &str, run: &crate::plan::runner::PlanRun) {
    use crate::plan::env::RunEnv;
    use crate::plan::runner::{RunStatus, RunStepStatus};
    // Every step of the plan, not only the ones this run took: a run with nothing open ("No open steps to run") while
    // a step is still blocked or open in the copy's plan is not done (found 2026-12-03).
    let all_done = run.status == RunStatus::Done
        && run.steps.iter().all(|s| s.status == RunStepStatus::Done)
        && env
            .read(&run.file)
            .is_ok_and(|f| crate::copy_first::every_step_ticked(&f.text));
    let said = match crate::copy_first::finish(id, all_done) {
        Ok(said) => {
            if all_done && let Some(real) = &env.real_root {
                let _ = crate::return_points::close(real, &run.id);
            }
            said
        }
        Err(e) => format!(
            "The copy's work could not be applied ({e}). What did not reach the project is still on the copy; \"Rewind to before this run\" puts the project back."
        ),
    };
    let _ = env.inbox_add(&crate::inbox::NewItem {
        kind_of: "info".into(),
        kind: "run".into(),
        title: format!(
            "{}: {}",
            env.project.name,
            if said.starts_with("Applied") {
                "the copy's work is in the project"
            } else {
                "the work is on the copy"
            }
        ),
        text: said,
        key: Some(format!("copy:{id}")),
        open: Some(json!({"label": "Open the plan", "view": "plan", "projectId": env.project.id})),
        form: None,
        source: None,
    });
}

impl Master {
    /// The owner's own word on one step of a v2 plan (the Plan view's buttons, or the answer to a step's "waits for
    /// you" alert in the Inbox): the rows change, the plan file the window shows is written again, and a step that no
    /// longer waits for the owner loses its alert.
    pub(super) fn v2_owner_step(
        &self,
        pid: &str,
        plan_id: i64,
        file: &str,
        number: &str,
        act: crate::plan::v2::ownerstep::Act,
    ) -> Result<String, String> {
        use crate::plan::v2::ownerstep;
        // The plan file the window shows: the run's copy while one waits for Apply, else the owner's file.
        let root = projects::get(&self.db, pid)?.path;
        let path = last_copy_id(&self.db, pid, file)
            .and_then(|id| crate::copy_first::unfinished(&id, std::path::Path::new(&root)))
            .map(|st| crate::copy_first::plain(&std::path::PathBuf::from(&st.copy)))
            .unwrap_or_else(|| std::path::PathBuf::from(&root))
            .join(file);
        let said = ownerstep::apply(&self.db, plan_id, number, act, &path)?;
        let resolve = |k: &str| crate::inbox::resolve(&self.db, k);
        if ownerstep::clear_alerts(&self.db, plan_id, &resolve).unwrap_or(0) > 0 {
            (self.inbox_teller())(&json!({"change": "remove", "item": null}));
        }
        Ok(said)
    }
}

/// The copy the last run of `file` in this project worked on, if it named one.
pub(super) fn last_copy_id(db: &crate::store::Db, project_id: &str, file: &str) -> Option<String> {
    runs::list(db, project_id)
        .ok()?
        .into_iter()
        .find(|r| r.file == file)
        .and_then(|r| serde_json::from_str::<Value>(&r.data).ok())
        .and_then(|d| d["options"]["copyId"].as_str().map(str::to_string))
}

/// Where a v2 plan's view (its plan file) is written outside a run: in the copy that holds the plan's unfinished
/// copy-first work, else in the project `real`. The run goes on in that copy and checks its view there; the real
/// project gets the plan file only when the copy's work is applied (Zorin 2026-12-10, F20: an answer written to the
/// real PLAN.md made the run that went on find the copy's PLAN.md "changed outside Jagnar").
pub(super) fn v2_view_root(
    db: &crate::store::Db,
    project_id: &str,
    file: &str,
    real: &std::path::Path,
) -> std::path::PathBuf {
    last_copy_id(db, project_id, file)
        .and_then(|id| crate::copy_first::unfinished(&id, real))
        .map(|st| crate::copy_first::plain(std::path::Path::new(&st.copy)))
        .unwrap_or_else(|| real.to_path_buf())
}

/// The copy a run of `file` would go on in (its unfinished work), for the window's check before the run: the copy,
/// its address, what is said about it and the plan file as it is on the copy. None when the run would start fresh.
pub(super) fn copy_next(
    db: &crate::store::Db,
    project_id: &str,
    file: &str,
) -> Result<Value, String> {
    let project = projects::get(db, project_id)?;
    let Some(st) = last_copy_id(db, project_id, file)
        .and_then(|id| crate::copy_first::unfinished(&id, std::path::Path::new(&project.path)))
    else {
        return Ok(Value::Null);
    };
    let rel = crate::copy_first::plain(&std::path::PathBuf::from(&st.copy)).join(file);
    let plan = std::fs::read_to_string(&rel).unwrap_or_default();
    Ok(
        json!({"copyId": st.run_id, "copy": st.copy, "url": st.url_copy, "said": st.said, "plan": plan, "note": crate::copy_first::step_note(&st)}),
    )
}

#[cfg(test)]
mod tests {
    //! PLAN-RUNNER-V2 29a on the master: the machine's `runner_v2` setting sends a plan run start to runner v2 on the
    //! master's own run handles (the same thread, view stream and Stop/Pause commands as v1). The agent is the scripted
    //! one of the v1 fake world, so no real agent runs.
    use super::*;
    use crate::plan::runner::RunStatus;
    use crate::plan::runner::fake::FakeEnv;
    use crate::plan::v2::start::{Place, run_v2, tests as v2t};
    use crate::plan::v2::{db as v2db, screen};
    use std::path::{Path, PathBuf};

    fn no_stream(_: &str) -> Sink<Value> {
        Sink::new(|_: Value| true)
    }

    /// Step 64: a v2 run works on a copy unless the owner unticked it; a v1 run only when asked.
    #[test]
    fn a_v2_run_works_on_a_copy_unless_the_owner_said_no() {
        assert_eq!(copy_first_default(true, None), Some(true));
        assert_eq!(copy_first_default(true, Some(true)), Some(true));
        assert_eq!(copy_first_default(true, Some(false)), Some(false));
        assert_eq!(copy_first_default(false, None), None);
        assert_eq!(copy_first_default(false, Some(true)), Some(true));
    }

    fn set_v2(m: &Master, on: bool) {
        let mut map = serde_json::Map::new();
        map.insert(crate::plan::v2::run::SETTING.into(), json!(on));
        crate::settings::set_many(&m.db, &map).unwrap();
    }

    /// Starts a run of project "p1" (the fake world's project) on the master's run handles, routed as
    /// `plan_run_start` routes it, and waits for its thread to end.
    fn start(m: &Arc<Master>, env: &Arc<FakeEnv>, place: Place) {
        assert!(
            runner_v2_on(&m.db),
            "the setting routes the start to runner v2"
        );
        let (db, env) = (m.db.clone(), env.clone());
        m.runs
            .start_run("p1", m.watchers.clone(), move |sh| {
                run_v2(&db, env.as_ref(), sh, v2t::setup(), place)
            })
            .unwrap();
        let t0 = Instant::now();
        while m.runs.busy("p1") {
            assert!(t0.elapsed() < Duration::from_secs(120), "the run ends");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn master() -> (tempfile::TempDir, Arc<Master>) {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        (data, m)
    }

    use std::time::{Duration, Instant};

    /// F27 (b8, Windows 2026-12-10): a step the import took as set aside is tried again from the Plan view through
    /// the run's rows, and the plan file follows them; a step skipped there is left by the run.
    #[test]
    fn the_owners_try_again_and_skip_on_a_step_change_the_rows_and_the_file() {
        let (_data, m) = master();
        let folder = tempfile::tempdir().unwrap();
        let plan_text = "# Auth\n\n## A\n\n- [!] **1. Port the plugin**\n- [ ] **2. Settings**\n";
        std::fs::write(folder.path().join("PLAN.md"), plan_text).unwrap();
        let p = projects::add(&m.db, &folder.path().to_string_lossy()).unwrap();
        let plan =
            crate::plan::v2::import::import_v1(&m.db, &p.id, "PLAN.md", plan_text, None).unwrap();
        let call = |number: &str, act: &str| {
            m.plan_run(
                "plan_run_v2_step",
                &json!({"projectId": p.id, "file": "PLAN.md", "number": number, "act": act}),
                &no_stream,
            )
        };
        let r = call("1", "again").unwrap();
        assert!(r["said"].as_str().unwrap().contains("try again"), "{r}");
        let status = |n: &str| {
            v2db::steps(&m.db, plan.id)
                .unwrap()
                .into_iter()
                .find(|s| s.number == n)
                .unwrap()
                .status
        };
        assert_eq!(status("1"), v2db::Status::Open);
        let text = std::fs::read_to_string(folder.path().join("PLAN.md")).unwrap();
        assert!(text.contains("- [ ] **1. Port the plugin**"), "{text}");
        call("2", "skip").unwrap();
        assert_eq!(status("2"), v2db::Status::Dropped);
        assert!(call("1", "sideways").is_err());
        assert!(
            m.plan_run(
                "plan_run_v2_step",
                &json!({"projectId": p.id, "file": "OTHER.md", "number": "1", "act": "again"}),
                &no_stream,
            )
            .unwrap_err()
            .contains("not a v2 plan")
        );
    }

    #[test]
    fn with_runner_v2_on_a_plan_run_goes_to_v2_once_imported_and_its_copy_waits_for_the_owner() {
        let (_data, m) = master();
        assert!(runner_v2_on(&m.db), "on by default (step 33)");
        set_v2(&m, false);
        assert!(!runner_v2_on(&m.db), "false sends runs to v1");
        set_v2(&m, true);

        let holder = tempfile::tempdir().unwrap();
        let real = holder.path().canonicalize().unwrap().join("shop");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("README.txt"), "A test project.\n").unwrap();
        let copy_id = format!("c{}", uuid::Uuid::new_v4().simple());
        let st = crate::copy_first::make(&real, &copy_id, &[]).unwrap();
        let copy = PathBuf::from(&st.copy);
        let env = Arc::new(FakeEnv::new());
        env.put("PLAN.md", v2t::PLAN);
        v2t::agent(&m.db, &copy, &env, |_| {});
        let views: Arc<Mutex<Vec<Value>>> = Arc::default();
        let v = views.clone();
        m.watchers.add(
            "p1",
            Sink::new(move |x: Value| {
                if x["kind"] == "view" {
                    v.lock().unwrap().push(x["view"].clone());
                }
                true
            }),
        );
        let place = Place {
            root: copy.clone(),
            real_root: Some(real.clone()),
            db_file: m.dir.join("jagnar.db"),
            exe: PathBuf::from("/bin/jagnar"),
            copy_id: Some(copy_id.clone()),
            vars: vec![],
        };
        start(&m, &env, place.clone());

        // The window's stream saw the run at work and then its end; plan_run_state reads the end.
        let views = views.lock().unwrap().clone();
        assert!(
            views
                .iter()
                .any(|v| v["running"] == true && v["run"]["status"] == "running"),
            "{views:?}"
        );
        let state = m
            .plan_run("plan_run_state", &json!({"projectId": "p1"}), &no_stream)
            .unwrap();
        assert_eq!(state["running"], false);
        assert_eq!(state["run"]["status"], "done", "{state}");
        // The v2 rows are in the master's database: the run screen command reads the run.
        let plan = v2db::plan_find(&m.db, "p1", "PLAN.md")
            .unwrap()
            .expect("imported");
        let run_id = state["run"]["id"].as_str().unwrap().to_string();
        assert_eq!(
            screen::newest_run(&m.db, plan.id).unwrap().unwrap().id,
            run_id
        );
        let scr = m
            .plan_run(
                "plan_run_v2_screen",
                &json!({"projectId": "p1", "file": "PLAN.md"}),
                &no_stream,
            )
            .unwrap();
        assert_eq!(scr["plan"], true);
        // The copy is not applied by itself: the project is untouched and the copy stays open for the report's choice.
        assert!(copy.join("1.txt").exists() && copy.join("2.txt").exists());
        assert!(!real.join("1.txt").exists());
        assert_eq!(crate::copy_first::load(&copy_id).unwrap().status, "working");

        // A second start takes the v2 plan as it is: imported once.
        start(&m, &env, place);
        let imported = v2db::timeline(&m.db, plan.id, 0)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == crate::plan::v2::start::IMPORTED_EVENT)
            .count();
        assert_eq!(imported, 1);
        assert!(!real.join("1.txt").exists());
        let _ = crate::copy_first::throw_away(&copy_id);
    }

    #[test]
    fn the_masters_stop_command_stops_a_v2_run() {
        let (_data, m) = master();
        set_v2(&m, true);
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let env = Arc::new(FakeEnv::new());
        env.put("PLAN.md", v2t::PLAN);
        let mm = Arc::downgrade(&m);
        v2t::agent(&m.db, &root, &env, move |_| {
            let m = mm.upgrade().unwrap();
            m.plan_run("plan_run_stop", &json!({"projectId": "p1"}), &no_stream)
                .unwrap();
            assert!(m.runs.view("p1").stopping, "the view says it is stopping");
        });
        let place = Place {
            root: root.clone(),
            db_file: m.dir.join("jagnar.db"),
            ..Default::default()
        };
        start(&m, &env, place);
        let run = m.runs.shared("p1").run().unwrap();
        assert_eq!(run.status, RunStatus::Stopped, "{}", run.message);
        assert!(
            !Path::new(&root.join("2.txt")).exists(),
            "the step after the stop did not run"
        );
    }

    /// dirova run 2026-12-17 (Windows, 0.1.102, 2 agents): Pause and Stop sent to the master while steps worked were
    /// not heeded; new steps and new sessions kept starting until the master was closed. With two agents at a time,
    /// the owner's Pause or Stop pressed while step 1 works ends the run with step 3 never started.
    #[test]
    fn pause_and_stop_through_the_master_end_a_run_with_two_agents() {
        for cmd in ["plan_run_pause", "plan_run_stop"] {
            let (_data, m) = master();
            set_v2(&m, true);
            let project = tempfile::tempdir().unwrap();
            let root = project.path().canonicalize().unwrap();
            let env = Arc::new(FakeEnv::new());
            env.put(
                "PLAN.md",
                "# Test plan\n\n- [ ] **1. Write one**\n  - Done when: file `1.txt` exists\n- [ ] **2. Write two**\n  - Done when: file `2.txt` exists\n- [ ] **3. Write three**\n  - Done when: file `3.txt` exists\n",
            );
            let mm = Arc::downgrade(&m);
            let pressed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let p = pressed.clone();
            v2t::agent(&m.db, &root, &env, move |step| {
                if step.number == "1" && !p.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let m = mm.upgrade().unwrap();
                    m.plan_run(cmd, &json!({"projectId": "p1"}), &no_stream)
                        .unwrap();
                }
                // The step keeps its agent a while, as a real one does.
                std::thread::sleep(Duration::from_millis(300));
            });
            let place = Place {
                root: root.clone(),
                db_file: m.dir.join("jagnar.db"),
                ..Default::default()
            };
            let (db, e2) = (m.db.clone(), env.clone());
            m.runs
                .start_run("p1", m.watchers.clone(), move |sh| {
                    let mut setup = v2t::setup();
                    setup.options.lanes = 2;
                    run_v2(&db, e2.as_ref(), sh, setup, place)
                })
                .unwrap();
            let t0 = Instant::now();
            while m.runs.busy("p1") {
                assert!(t0.elapsed() < Duration::from_secs(120), "the run ends");
                std::thread::sleep(Duration::from_millis(20));
            }
            let run = m.runs.shared("p1").run().unwrap();
            let want = if cmd == "plan_run_pause" {
                RunStatus::Paused
            } else {
                RunStatus::Stopped
            };
            assert_eq!(run.status, want, "{cmd}: {}", run.message);
            assert!(
                !root.join("3.txt").exists(),
                "{cmd}: no step starts after it"
            );
            let plan = v2db::plan_find(&m.db, "p1", "PLAN.md").unwrap().unwrap();
            let heard = if cmd == "plan_run_pause" {
                "pause_heard"
            } else {
                "stop_heard"
            };
            assert!(
                v2db::timeline(&m.db, plan.id, 0)
                    .unwrap()
                    .iter()
                    .any(|e| e.event == heard),
                "{cmd}: the timeline says the run heard it"
            );
        }
    }
}
