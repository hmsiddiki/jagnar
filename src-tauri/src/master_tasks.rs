// Tasks and reminders on a master (T1, T2; docs/PLAN-TASKS.md). The master keeps its own tasks and runs them with no
// window: a timer looks for due ones every few seconds, and each run takes its own slot (a thread of its own), so it
// never waits for, or blocks, a plan run in the same project, and a task never runs twice at once. A reminder asks a
// highlighted Inbox question (Done / Snooze); a task leaves one Inbox note per task (the newest), its full history
// stays in the Tasks view. The Inbox carries both to every window that follows this master, banners included.

use super::{Master, Streams, opt, s, to};
use crate::tasks::{self, Job, Task, Turn};
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

impl Master {
    fn tasks_changed(&self) {
        self.task_watchers.send(&json!({"change": "tasks"}));
    }

    /// The list with what runs now marked.
    fn tasks_listed(&self) -> Result<Vec<Task>, String> {
        let running = self
            .task_slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut all = tasks::list(&self.db)?;
        for t in &mut all {
            t.running = running.contains(&t.id);
        }
        Ok(all)
    }

    /// The `tasks_*` commands.
    pub(super) fn tasks(&self, cmd: &str, args: &Value, stream: Streams) -> Result<Value, String> {
        let db = &self.db;
        let new_task = || -> Result<tasks::NewTask, String> {
            serde_json::from_value(args["task"].clone()).map_err(|e| format!("Not a task: {e}"))
        };
        match cmd {
            "tasks_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.task_watchers.add(stream(&name));
                }
                to(self.tasks_listed())
            }
            "tasks_list" => to(self.tasks_listed()),
            "tasks_add" => {
                let t = new_task()?;
                if let Some(p) = &t.project_id {
                    crate::projects::get(db, p)?;
                }
                let added = tasks::add(db, &t)?;
                self.tasks_changed();
                to(Ok(added))
            }
            "tasks_update" => {
                let t = new_task()?;
                let changed = tasks::update(db, &s(args, "id"), &t)?;
                self.tasks_changed();
                to(Ok(changed))
            }
            "tasks_pause" | "tasks_resume" => {
                let t = tasks::set_on(db, &s(args, "id"), cmd == "tasks_resume")?;
                self.tasks_changed();
                to(Ok(t))
            }
            "tasks_remove" => {
                let id = s(args, "id");
                let gone = tasks::remove(db, &id)?;
                // Its off-screen browser profile (kept sign-ins) goes with it.
                crate::browser_hands::forget(&self.dir, &format!("task-{id}"));
                // Its waiting reminder or last report goes with it.
                let a = crate::inbox::resolve(db, &format!("reminder:{id}"))?;
                let b = crate::inbox::resolve(db, &format!("task:{id}"))?;
                if a || b {
                    self.inbox_teller()(&json!({"change": "remove"}));
                }
                self.tasks_changed();
                to(Ok(gone))
            }
            "tasks_runs" => to(tasks::runs(
                db,
                &s(args, "id"),
                args["limit"].as_i64().unwrap_or(20),
            )),
            "tasks_run_now" => {
                let t = tasks::get(db, &s(args, "id"))?.ok_or("That task is gone.")?;
                let me = self
                    .me
                    .get()
                    .and_then(std::sync::Weak::upgrade)
                    .ok_or("The master is ending.")?;
                to(Ok(me.task_run(t, false, "now")))
            }
            // T4: stops a running task: its current job ends (a plan run is stopped, a command ended) and the jobs
            // after it do not run. False when it was not running.
            "tasks_stop" => {
                let id = s(args, "id");
                let running = self
                    .task_slots
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&id);
                if running {
                    self.task_stops
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(id);
                }
                to(Ok(running))
            }
            // Email and SMS on this machine (notify_send.rs): the set-up is kept here; secrets never go back.
            "tasks_sending_get" => Ok(crate::notify_send::shown(db, &self.dir)),
            "tasks_sending_set" => {
                let sending: crate::notify_send::Sending =
                    serde_json::from_value(args["sending"].clone())
                        .map_err(|e| format!("Not a set-up: {e}"))?;
                let secrets: std::collections::BTreeMap<String, String> =
                    serde_json::from_value(args["secrets"].clone()).unwrap_or_default();
                let forget: Vec<String> =
                    serde_json::from_value(args["forget"].clone()).unwrap_or_default();
                crate::notify_send::set(db, &self.dir, sending, &secrets, &forget)
            }
            "tasks_sending_test" => {
                let host = super::hostname();
                let text = format!(
                    "Jagnar test message from {host}: email and SMS for tasks and reminders work."
                );
                to(match s(args, "way").as_str() {
                    "email" => {
                        crate::notify_send::email(db, &self.dir, "Jagnar test message", &text)
                    }
                    _ => crate::notify_send::sms(db, &self.dir, &text),
                })
            }
            // T4: whether this master starts by itself when its machine starts (a VPS: with nobody signed in).
            "tasks_service_get" => Ok(super::service::status(&self.dir)),
            "tasks_service_set" => super::service::set(&self.dir, args["on"] == true),
            // A Mac from afar: the password goes to sudo and FileVault on their input, and is never kept.
            "tasks_restart" => super::service::restart(&self.dir, &s(args, "password")),
            "tasks_snooze" => {
                let id = s(args, "id");
                let at = tasks::parse_time(&s(args, "when"), tasks::now_ms(), &TimeZone::system())
                    .ok_or("That is not a time I can read. Try 18:30, 45m, 2h or 1d.")?;
                let t = tasks::snooze(db, &id, at)?;
                crate::inbox::resolve(db, &format!("reminder:{id}"))?;
                self.inbox_teller()(&json!({"change": "remove"}));
                self.tasks_changed();
                to(Ok(t))
            }
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }

    /// Starts the timer: due tasks are looked for every few seconds for as long as the master runs. Runs a restart
    /// cut off are closed first.
    pub(super) fn start_task_timer(self: &Arc<Self>) {
        self.remove_old_task_plans();
        if let Ok(n) = tasks::end_cut_off(&self.db)
            && n > 0
        {
            eprintln!("{n} task run(s) were cut off by the last stop.");
        }
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                let Some(m) = me.upgrade() else { return };
                m.tasks_tick();
                drop(m);
                std::thread::sleep(tasks::TICK);
            }
        });
    }

    /// One look for due tasks: each takes its turn (its next time moves on) and runs in its own slot.
    pub(crate) fn tasks_tick(self: &Arc<Self>) {
        let now = tasks::now_ms();
        let zone = TimeZone::system();
        let Ok(due) = tasks::due(&self.db, now) else {
            return;
        };
        if due.is_empty() {
            return;
        }
        // Tasks need this machine signed in to a Jagnar account (gate.rs): signed out, due tasks keep their turn and
        // run once it signs in again (a repeat missed meanwhile runs once, or skips as it is set). One note says why.
        let key = "tasks:signed-out";
        if !self.signed_in() {
            let item = crate::inbox::NewItem {
                kind_of: "problem".into(),
                kind: "task".into(),
                title: "Tasks are waiting: this machine is signed out".into(),
                text: "Tasks and timers need this machine signed in to your Jagnar account (free). The tasks that \
                       are due run as soon as it is signed in again. From a terminal: jagnar-master login."
                    .into(),
                key: Some(key.into()),
                open: Some(json!({"label": "Open Tasks", "view": "tasks"})),
                form: None,
                source: Some(json!({"kind": "task"})),
            };
            if let Ok((added, true)) = crate::inbox::add_new(&self.db, &item) {
                self.inbox_teller()(&json!({"change": "add", "item": added, "new": true}));
            }
            return;
        }
        if crate::inbox::resolve(&self.db, key).unwrap_or(false) {
            self.inbox_teller()(&json!({"change": "remove"}));
        }
        for t in due {
            match tasks::take_turn(&self.db, &t, now, &zone) {
                Ok(Turn::Run { late }) => {
                    self.task_run(t, late, "timer");
                }
                Ok(Turn::Skip) => {}
                Err(e) => eprintln!("Task {} could not take its turn: {e}", t.title),
            }
        }
        self.tasks_changed();
    }

    /// Runs a task in its own slot. Returns false when it is still running from before (a repeat never overlaps
    /// itself; the skipped turn is noted in its history).
    pub(crate) fn task_run(self: &Arc<Self>, t: Task, late: bool, by: &str) -> bool {
        {
            let mut slots = self.task_slots.lock().unwrap_or_else(|e| e.into_inner());
            if !slots.insert(t.id.clone()) {
                drop(slots);
                let note = "Skipped: the last run was still going.";
                if let Ok(run) = tasks::start_run(&self.db, &t.id, tasks::now_ms(), late, "skipped")
                {
                    let _ = tasks::end_run(
                        &self.db,
                        &run,
                        None,
                        &json!([{"job": "", "ok": true, "text": note}]),
                        note,
                    );
                }
                return false;
            }
        }
        self.tasks_changed();
        let me = Arc::downgrade(self);
        let by = by.to_string();
        std::thread::spawn(move || {
            let Some(m) = me.upgrade() else { return };
            let id = t.id.clone();
            m.task_work(&t, late, &by);
            m.task_slots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            m.task_stops
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            m.tasks_changed();
        });
        true
    }

    /// Whether the owner asked this task to stop (T4).
    pub(super) fn task_stopped(&self, id: &str) -> bool {
        self.task_stops
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(id)
    }

    /// The jobs in order, stopping at the first that fails; the run's report goes to the history and the Inbox.
    fn task_work(&self, t: &Task, late: bool, by: &str) {
        // K5: a task with a screen job, due while the owner is at the computer, asks first (the screen is theirs).
        // Off-screen jobs never ask: they are in Jagnar's own browser.
        if by == "timer"
            && t.jobs.iter().any(|j| {
                matches!(
                    j,
                    Job::Screen {
                        offscreen: false,
                        ..
                    }
                )
            })
            && owner_at_computer()
        {
            self.ask_to_start(t, late);
            return;
        }
        let started = tasks::now_ms();
        let Ok(run) = tasks::start_run(&self.db, &t.id, started, late, by) else {
            return;
        };
        let zone = TimeZone::system();
        let mut report = Vec::new();
        let mut ok = true;
        // Email and SMS sent for this run: their own lines in the report; a failed one does not fail the task.
        let mut sent: Vec<Value> = Vec::new();
        let stopped = || self.task_stopped(&t.id);
        // An answered agent-job question: the run goes on from that job, in its session (the jobs before it ran).
        let mut resume = self.take_resume(t);
        let first = resume.as_ref().map_or(0, |r| r.job);
        for (i, job) in t.jobs.iter().enumerate().skip(first) {
            if stopped() {
                break;
            }
            let (good, label, text) = match job {
                Job::Remind { text } => {
                    let due = t.next_at.filter(|_| by == "timer").unwrap_or(started);
                    let item = tasks::reminder_item(t, text, due.min(started), late, &zone);
                    match crate::inbox::add_new(&self.db, &item) {
                        Ok((added, new)) => {
                            self.inbox_teller()(
                                &json!({"change": "add", "item": added, "new": new}),
                            );
                            let host = super::hostname();
                            sent.extend(crate::notify_send::tell(
                                &self.db,
                                &self.dir,
                                &t.tell,
                                &format!("Reminder: {}", t.title),
                                &format!("{text}\n\n{}\nFrom Jagnar on {host}.", item.text),
                                &format!("Reminder: {text}"),
                            ));
                            (true, "remind".to_string(), "Told.".to_string())
                        }
                        Err(e) => (false, "remind".to_string(), e),
                    }
                }
                Job::Command { command, minutes } => {
                    let dir = t
                        .project_id
                        .as_deref()
                        .and_then(|p| crate::projects::get(&self.db, p).ok())
                        .map(|p| std::path::PathBuf::from(p.path))
                        .or_else(crate::agent_config::home_dir)
                        .unwrap_or_else(std::env::temp_dir);
                    let limit = Duration::from_secs(
                        u64::from(minutes.unwrap_or(tasks::COMMAND_MINUTES)) * 60,
                    );
                    match crate::agent_tools::run_command_until(&dir, command, limit, &stopped) {
                        Ok(out) => (!out.is_error, command.clone(), out.text),
                        Err(e) => (false, command.clone(), e),
                    }
                }
                Job::Plan {
                    project_id,
                    file,
                    steps,
                    budget,
                    check,
                } => {
                    let label = format!("plan {file}");
                    match self.task_plan(t, project_id, file, steps.as_deref(), *budget, *check) {
                        Ok((good, text)) => (good, label, text),
                        Err(e) => (false, label, e),
                    }
                }
                Job::Screen {
                    goal,
                    skill,
                    steps,
                    offscreen,
                } => {
                    let label = if *offscreen {
                        "off-screen job"
                    } else {
                        "screen job"
                    }
                    .to_string();
                    match self.task_screen(t, goal, skill, steps, *offscreen) {
                        Ok((good, text)) => (good, label, text),
                        Err(e) => (false, label, e),
                    }
                }
                Job::Agent {
                    project_id,
                    prompt,
                    budget,
                } => {
                    let label = "agent work".to_string();
                    let resume = resume.take().filter(|r| r.job == i);
                    match self.task_agent(t, i, project_id, prompt, *budget, resume) {
                        Ok((good, text)) => (good, label, text),
                        Err(e) => (false, label, e),
                    }
                }
            };
            report.push(json!({"job": label, "ok": good, "text": text}));
            if !good {
                ok = false;
                break;
            }
        }
        // A stop is the owner's choice, not a failure: the run ends with no verdict and says what did not run.
        let by_owner = stopped();
        let summary = if by_owner {
            let done = report.iter().filter(|r| r["ok"] == true).count();
            format!(
                "Stopped by you after {done} of {} jobs; the rest did not run.\n{}",
                t.jobs.len(),
                report
                    .last()
                    .and_then(|r| r["text"].as_str())
                    .unwrap_or("")
                    .trim()
            )
            .trim_end()
            .to_string()
        } else {
            summary_of(&report, t.jobs.len())
        };
        let verdict = (!by_owner).then_some(ok);
        if t.kind == "task" {
            let host = super::hostname();
            let how = if by_owner {
                "stopped"
            } else if ok {
                "done"
            } else {
                "FAILED"
            };
            let last = summary.lines().last().unwrap_or("");
            sent.extend(crate::notify_send::tell(
                &self.db,
                &self.dir,
                &t.tell,
                &format!("{}: {how}", t.title),
                &format!("{summary}\n\nFrom Jagnar on {host}."),
                &format!("{} {how} on {host}: {last}", t.title),
            ));
        }
        report.extend(sent);
        let _ = tasks::end_run(&self.db, &run, verdict, &Value::Array(report), &summary);
        // A reminder's question is its report; a task tells how it went.
        if t.kind == "task" {
            let item = tasks::report_item(t, verdict, late, &summary);
            if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
                self.inbox_teller()(&json!({"change": "add", "item": added, "new": new}));
            }
        }
    }

    /// An answer to a reminder's question (Done, Snooze, or a typed time): a snooze brings it back then; a time it
    /// cannot read asks again, saying so. True when the item was a reminder's.
    pub(super) fn reminder_answered(&self, item: &crate::inbox::InboxItem) -> bool {
        let Some(src) = item.source.as_ref().filter(|s| s["kind"] == "reminder") else {
            return false;
        };
        let Some(id) = src["taskId"].as_str() else {
            return true;
        };
        let answer = item.answer.clone().unwrap_or(Value::Null);
        let zone = TimeZone::system();
        match tasks::reminder_answer(&answer, tasks::now_ms(), &zone) {
            Ok(None) => {}
            Ok(Some(at)) => {
                if tasks::snooze(&self.db, id, at).is_ok() {
                    self.tasks_changed();
                }
            }
            Err(why) => {
                // Asked again (a closed copy would not come back): the same question, saying what was not read.
                let _ = crate::inbox::resolve(&self.db, item.key.as_deref().unwrap_or(""));
                if let Ok(Some(t)) = tasks::get(&self.db, id) {
                    let mut again =
                        tasks::reminder_item(&t, &item.title, tasks::now_ms(), false, &zone);
                    again.text = why;
                    if let Ok((added, _)) = crate::inbox::add_new(&self.db, &again) {
                        self.inbox_teller()(&json!({"change": "add", "item": added, "new": false}));
                    }
                }
            }
        }
        true
    }
}

/// K5: the owner used the mouse or keys in the last 2 minutes (a screen task asks before it takes the screen).
fn owner_at_computer() -> bool {
    crate::screen::run("input", &json!({}))
        .ok()
        .and_then(|v| v["idleMs"].as_i64())
        .is_some_and(|ms| ms < 120_000)
}

impl Master {
    /// K5: the Inbox question a due screen task asks while the owner is at the computer.
    fn ask_to_start(&self, t: &Task, late: bool) {
        let item = crate::inbox::NewItem {
            kind_of: "answer".into(),
            kind: "task".into(),
            title: format!("Time for: {}", t.title),
            text: format!(
                "{}This task works on the screen, and you are using the computer. Start it now (hands off the mouse while it works), in 10 minutes, or skip it this time.",
                if late {
                    "Late (the machine was off at its time). "
                } else {
                    ""
                }
            ),
            key: Some(format!("task-start:{}", t.id)),
            open: Some(json!({"label": "Open Tasks", "view": "tasks"})),
            form: Some(json!({"choices": [
                {"id": "start", "label": "Start now"},
                {"id": "snooze10", "label": "In 10 minutes"},
                {"id": "skip", "label": "Skip this time"},
            ]})),
            source: Some(json!({"kind": "task-start", "taskId": t.id})),
        };
        if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
            self.inbox_teller()(&json!({"change": "add", "item": added, "new": new}));
        }
        if let Ok(run) = tasks::start_run(&self.db, &t.id, tasks::now_ms(), late, "timer") {
            let note = "Asked you first: you were using the computer.";
            let _ = tasks::end_run(
                &self.db,
                &run,
                None,
                &json!([{"job": "", "ok": true, "text": note}]),
                note,
            );
        }
    }

    /// The owner's answer to "Time for ...": start now, in 10 minutes, or skip. True when the item was one.
    pub(super) fn task_start_answered(&self, item: &crate::inbox::InboxItem) -> bool {
        let Some(src) = item.source.as_ref().filter(|s| s["kind"] == "task-start") else {
            return false;
        };
        let Some(id) = src["taskId"].as_str() else {
            return true;
        };
        let Ok(Some(t)) = tasks::get(&self.db, id) else {
            return true;
        };
        let choice = item
            .answer
            .as_ref()
            .and_then(|a| a["choice"].as_str())
            .unwrap_or("");
        match choice {
            "start" => {
                if let Some(me) = self.me.get().and_then(std::sync::Weak::upgrade) {
                    me.task_run(t, false, "owner");
                }
            }
            "snooze10" if tasks::snooze(&self.db, id, tasks::now_ms() + 10 * 60_000).is_ok() => {
                self.tasks_changed();
            }
            _ => {}
        }
        true
    }

    /// K5: a screen job of a task: the screen loop with the skill (or the task's own steps), waited for to its end.
    fn task_screen(
        &self,
        t: &Task,
        goal: &str,
        skill: &str,
        steps: &str,
        offscreen: bool,
    ) -> Result<(bool, String), String> {
        let skill = if !skill.trim().is_empty() {
            Some(crate::skills::find(&self.db, skill)?.ok_or_else(|| {
                format!(
                    "There is no active skill named \"{}\" any more.",
                    skill.trim()
                )
            })?)
        } else if !steps.trim().is_empty() {
            // Task-bound training: used for this task only, never offered to the voice.
            Some(crate::skills::Skill {
                id: String::new(),
                name: t.title.clone(),
                steps: steps.to_string(),
                allow: vec![],
                runs: 0,
                proven: 0,
                status: "active".into(),
                source: "user".into(),
                updated_at: 0,
            })
        } else {
            None
        };
        let thinker = crate::screen_loop::Thinker::from_args(&self.screen_reader_args())?;
        let language = self.voice_settings()["speak_lang"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let end = if offscreen {
            self.offscreen_job(t, goal, &language, &thinker, skill)
        } else {
            self.onscreen_job(t, goal, &language, thinker, skill)?
        };
        let say = end["say"].as_str().unwrap_or("").to_string();
        let story: Vec<String> = end["story"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let text = if story.is_empty() {
            say.clone()
        } else {
            format!("{say}\n\nWhat it did:\n{}", story.join("\n"))
        };
        Ok((end["state"] == "done", text))
    }

    /// A screen job on the owner's screen (the voice's one job at a time), waited for; how it ended.
    fn onscreen_job(
        &self,
        t: &Task,
        goal: &str,
        language: &str,
        thinker: crate::screen_loop::Thinker,
        skill: Option<crate::skills::Skill>,
    ) -> Result<Value, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        let tx = std::sync::Mutex::new(tx);
        self.screen_job(
            goal,
            language,
            thinker,
            skill,
            false,
            Box::new(move |st| {
                let _ = tx
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .send(st.clone());
            }),
        )?;
        let end = loop {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(v) => break v,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if self.task_stopped(&t.id) {
                        crate::screen_loop::stop();
                    }
                }
                Err(_) => return Err("The screen job ended without a word.".into()),
            }
        };
        Ok(end)
    }

    /// An off-screen job in Jagnar's own headless browser (owner 2026-12-04: most tasks run off-screen and never
    /// wait), in this task's thread: never the voice's job, never a question (it ends and says what it needs). Its
    /// browser profile is kept per skill (or per task), so sign-ins stay between runs.
    fn offscreen_job(
        &self,
        t: &Task,
        goal: &str,
        language: &str,
        thinker: &crate::screen_loop::Thinker,
        skill: Option<crate::skills::Skill>,
    ) -> Value {
        let key = match skill.as_ref().filter(|s| !s.id.is_empty()) {
            Some(s) => format!("skill-{}", s.id),
            None => format!("task-{}", t.id),
        };
        let hands = crate::screen_loop::Hands {
            screen: crate::browser_hands::screen(crate::browser_hands::profile_for(
                &self.dir, &key,
            )),
            speak: Box::new(|_, _| {}),
            tell: Box::new(|_| {}),
            admin_on: Box::new(|| Err("Off-screen jobs use no windows.".into())),
            ended: Box::new(|_| {}),
        };
        let sign_ins: Vec<String> = crate::skills::logins()
            .iter()
            .filter_map(|l| l["site"].as_str().map(str::to_string))
            .collect();
        let me = self.me.get().cloned();
        let id = t.id.clone();
        let end = crate::screen_loop::run_alone(
            &self.dir,
            goal,
            language,
            thinker,
            &hands,
            skill.clone(),
            sign_ins,
            Box::new(move || {
                me.as_ref()
                    .and_then(|w| w.upgrade())
                    .is_some_and(|m| m.task_stopped(&id))
            }),
        );
        if end["state"] == "done"
            && let Some(s) = skill.filter(|s| !s.id.is_empty())
        {
            let _ = crate::skills::ran(&self.db, &s.id);
        }
        end
    }

    /// Who reads the screen for jobs started with no window (Settings, Voice, "Who reads the screen").
    pub(super) fn screen_reader_args(&self) -> Value {
        let choice = self.voice_settings()["screen_reader"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if let Some(m) = choice.strip_prefix("claude:") {
            json!({"via": "claude", "model": m})
        } else if let Some(m) = choice.strip_prefix("local:") {
            json!({"via": "local", "model": m})
        } else if choice.starts_with("online:") && !choice.starts_with("online:nvidia/") {
            // An online model's address lives with the window's settings: a task started with no window cannot reach it.
            json!({"via": "online-without-window"})
        } else {
            // PLAN-ASSISTANT 1: the automatic chain (NVIDIA never reads the screen).
            json!({"via": "auto"})
        }
    }
}

/// How long a plan job waits for a run already going in its project before it gives up.
const WAIT_FOR_RUN: Duration = Duration::from_secs(24 * 3600);
/// How often a plan job looks whether its run (or the one before it) is still going.
const RUN_LOOK: Duration = Duration::from_secs(5);

impl Master {
    /// T3: runs a project's plan as `jagnar-master plan run` does and waits for it to end: (finished, what it said).
    fn task_plan(
        &self,
        t: &Task,
        project_id: &str,
        file: &str,
        steps: Option<&str>,
        budget: Option<f64>,
        check: bool,
    ) -> Result<(bool, String), String> {
        let project = crate::projects::get(&self.db, project_id)
            .map_err(|_| "Its project is not on this machine any more.".to_string())?;
        // A path from the project's root, as the plan list gives it (an absolute one inside the project is made so).
        let rel = std::path::Path::new(file)
            .strip_prefix(&project.path)
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| file.to_string());
        let list =
            serde_json::to_value(crate::projects::list(&self.db)?).map_err(|e| e.to_string())?;
        let shown = super::cli_plan::shown_name(
            list.as_array().map(Vec::as_slice).unwrap_or(&[]),
            project_id,
        );
        let busy = || self.runs.active().iter().any(|a| a == project_id);
        // A plan list's next plan, or the owner's own run: this job waits its turn.
        let waited = std::time::Instant::now();
        while busy() {
            if self.task_stopped(&t.id) {
                return Err(format!(
                    "Stopped by you while waiting; {rel} did not start."
                ));
            }
            if waited.elapsed() > WAIT_FOR_RUN
                || tasks::get(&self.db, &t.id).ok().flatten().is_none()
            {
                return Err(format!(
                    "A plan run in {shown} was still going; {rel} did not start."
                ));
            }
            std::thread::sleep(RUN_LOOK);
        }
        let kept = super::cli_plan::kept_start(&self.dir, project_id)?;
        let start = super::cli_plan::start_from(kept, &shown, &rel, steps, budget);
        let settings =
            serde_json::to_value(crate::settings::get_all(&self.db)?).map_err(|e| e.to_string())?;
        let mut start = super::cli_plan::with_current_agent(start, &settings);
        start["checkFirst"] = json!(check);
        let no_stream = |_: &str| crate::sink::Sink::new(|_: Value| true);
        self.plan_run(
            "plan_run_start",
            &json!({"projectId": project_id, "start": start}),
            &no_stream,
        )?;
        // T4: a stop of the task stops its plan run, once; the run ends as any stopped run does.
        let mut asked = false;
        while busy() {
            if !asked && self.task_stopped(&t.id) {
                asked = true;
                let _ = self.plan_run(
                    "plan_run_stop",
                    &json!({"projectId": project_id}),
                    &no_stream,
                );
            }
            std::thread::sleep(RUN_LOOK);
        }
        let view = serde_json::to_value(self.runs.view(project_id)).map_err(|e| e.to_string())?;
        let done =
            view["run"]["status"] == "done" && view["error"].as_str().is_none_or(str::is_empty);
        Ok((
            done,
            format!("{rel} in {shown}: {}", super::cli_plan::end_line(&view)),
        ))
    }
}

/// "2 of 3 jobs done; failed: <command>: <its end>", or the one job's own output.
fn summary_of(report: &[Value], jobs: usize) -> String {
    let tail = |t: &str| {
        let t = t.trim();
        let n = t.chars().count();
        if n <= 1500 {
            t.to_string()
        } else {
            format!("…{}", t.chars().skip(n - 1500).collect::<String>())
        }
    };
    let done = report.iter().filter(|r| r["ok"] == true).count();
    let last = report.last();
    match (jobs, last) {
        (_, None) => "Nothing ran.".into(),
        (1, Some(r)) => tail(r["text"].as_str().unwrap_or("")),
        (_, Some(r)) if r["ok"] == true => format!(
            "All {jobs} jobs done.\n{}",
            tail(r["text"].as_str().unwrap_or(""))
        ),
        (_, Some(r)) => format!(
            "{done} of {jobs} jobs done; this one failed: {}\n{}",
            r["job"].as_str().unwrap_or(""),
            tail(r["text"].as_str().unwrap_or(""))
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::summary_of;
    use crate::master::Master;
    use crate::sink::Sink;
    use serde_json::{Value, json};
    use std::collections::HashSet;
    use std::sync::Mutex;

    fn call(m: &Master, cmd: &str, args: Value) -> Result<Value, String> {
        let streams = |_: &str| Sink::new(|_: Value| true);
        m.dispatch(cmd, &args, &streams, &Mutex::new(HashSet::new()))
    }

    fn wait_for(what: impl Fn() -> bool) {
        for _ in 0..200 {
            if what() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("waited 10 s");
    }

    /// Tasks need sign-in (gate.rs): a test master counts as signed in for the next hour.
    fn signed_in(m: &Master) {
        *m.signed.lock().unwrap() = Some((
            std::time::Instant::now() + std::time::Duration::from_secs(3600),
            true,
        ));
    }

    /// Signed out, a due task keeps its turn and one Inbox note says why; signed in again, it runs and the note goes.
    #[test]
    fn a_signed_out_master_holds_its_due_tasks_until_sign_in() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let now = crate::tasks::now_ms();
        let t = call(&m, "tasks_add", json!({"task": {"title": "held",
            "jobs": [{"kind": "command", "command": "echo ran"}], "schedule": {"kind": "once", "at": now}}}))
        .unwrap();
        *m.signed.lock().unwrap() = Some((
            std::time::Instant::now() + std::time::Duration::from_secs(3600),
            false,
        ));
        let note = |m: &Master| {
            call(m, "inbox_list", json!({}))
                .unwrap()
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|i| i["key"] == "tasks:signed-out")
                .count()
        };
        m.tasks_tick();
        m.tasks_tick();
        assert_eq!(note(&m), 1, "one note");
        assert!(
            call(&m, "tasks_runs", json!({"id": t["id"]}))
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            "held"
        );
        signed_in(&m);
        m.tasks_tick();
        wait_for(|| {
            call(&m, "tasks_runs", json!({"id": t["id"]}))
                .unwrap()
                .as_array()
                .is_some_and(|r| r.first().is_some_and(|r| r["endedAt"].is_i64()))
        });
        assert_eq!(note(&m), 0, "the note goes");
    }

    /// A task that asks for email and SMS on a machine with neither set up still runs; its report says why they did not
    /// go, and the task's own result is not changed by it. The set-up's secrets never come back to the window.
    #[test]
    fn email_and_sms_not_set_up_are_reported_not_failed() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let t = call(
            &m,
            "tasks_add",
            json!({"task": {"title": "tell me", "tell": ["sms", "email", "pigeon"],
            "jobs": [{"kind": "command", "command": "echo hi"}], "schedule": {"kind": "manual"}}}),
        )
        .unwrap();
        assert_eq!(t["tell"], json!(["banner", "email", "sms"]));
        call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap();
        let last = || call(&m, "tasks_list", json!({})).unwrap()[0].clone();
        wait_for(|| last()["lastOk"] == true && last()["running"] == false);
        let runs = call(&m, "tasks_runs", json!({"id": t["id"]})).unwrap();
        let report = runs[0]["report"].as_array().unwrap().clone();
        let ways: Vec<&str> = report.iter().map(|r| r["job"].as_str().unwrap()).collect();
        assert_eq!(ways, ["echo hi", "email", "sms"]);
        assert!(report[1]["text"].as_str().unwrap().contains("not set up"));
        let shown = call(&m, "tasks_sending_get", json!({})).unwrap();
        assert_eq!(
            (shown["emailReady"].as_bool(), shown["smsReady"].as_bool()),
            (Some(false), Some(false))
        );
        assert!(
            call(&m, "tasks_sending_test", json!({"way": "sms"}))
                .unwrap_err()
                .contains("not set up")
        );
    }

    /// T4: a stopped task ends its running command at once, the jobs after it do not run, and the run is "stopped"
    /// (no verdict: not counted as failed); stopping a task that is not running says so.
    #[test]
    fn a_stopped_task_ends_its_job_and_runs_no_more() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let t = call(
            &m,
            "tasks_add",
            json!({"task": {"title": "long one",
            "jobs": [{"kind": "command", "command": "echo started && sleep 60"},
                     {"kind": "command", "command": "echo second"}],
            "schedule": {"kind": "manual"}}}),
        )
        .unwrap();
        assert_eq!(
            call(&m, "tasks_stop", json!({"id": t["id"]})).unwrap(),
            false
        );
        call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(800));
        let began = std::time::Instant::now();
        assert_eq!(
            call(&m, "tasks_stop", json!({"id": t["id"]})).unwrap(),
            true
        );
        let last = || call(&m, "tasks_list", json!({})).unwrap()[0].clone();
        wait_for(|| last()["running"] == false);
        assert!(
            began.elapsed().as_secs() < 10,
            "the command was ended, not waited out"
        );
        let t2 = last();
        assert_eq!(t2["lastOk"], Value::Null);
        assert!(
            t2["lastText"]
                .as_str()
                .unwrap()
                .starts_with("Stopped by you after 0 of 2 jobs")
        );
        let runs = call(&m, "tasks_runs", json!({"id": t["id"]})).unwrap();
        let report = runs[0]["report"].as_array().unwrap();
        assert_eq!(report.len(), 1, "the second job did not run: {report:?}");
        let item = call(&m, "inbox_list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == "task")
            .cloned()
            .unwrap();
        assert_eq!(item["title"], "long one: stopped");
        // The next run is not stopped by the last stop.
        call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap();
        wait_for(|| last()["running"] == true || last()["lastOk"] != Value::Null);
        call(&m, "tasks_stop", json!({"id": t["id"]})).unwrap();
        wait_for(|| last()["running"] == false);
    }

    /// Stage K on a real master: a skill is kept and told to the voice, earns nothing before a proven run; a screen
    /// task due while the owner is at the computer asks first, and "In 10 minutes" moves its time.
    #[test]
    fn skills_and_a_screen_tasks_question() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let s = call(
            &m,
            "skills_save",
            json!({"name": "Weekly order", "steps": "1. Open the shop."}),
        )
        .unwrap();
        assert_eq!(s["status"], "active");
        assert_eq!(
            call(&m, "skills_voice", json!({})).unwrap(),
            json!(["\"Weekly order\": 1. Open the shop."])
        );
        assert!(
            call(
                &m,
                "skills_allow",
                json!({"id": s["id"], "allow": ["send"]})
            )
            .unwrap_err()
            .contains("proven")
        );
        let t = call(
            &m,
            "tasks_add",
            json!({"task": {"title": "weekly order",
            "jobs": [{"kind": "screen", "goal": "order the list", "skill": "Weekly order"}],
            "schedule": {"kind": "manual"}}}),
        )
        .unwrap();
        let task = crate::tasks::get(&m.db, t["id"].as_str().unwrap())
            .unwrap()
            .unwrap();
        m.ask_to_start(&task, false);
        let item = call(&m, "inbox_list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Time for: weekly order")
            .cloned()
            .unwrap();
        assert_eq!(item["type"], "answer");
        let before = crate::tasks::now_ms();
        call(
            &m,
            "inbox_answer",
            json!({"id": item["id"], "answer": {"choice": "snooze10"}}),
        )
        .unwrap();
        let back = crate::tasks::get(&m.db, t["id"].as_str().unwrap())
            .unwrap()
            .unwrap();
        assert!(back.next_at.unwrap() >= before + 9 * 60_000);
        let runs = call(&m, "tasks_runs", json!({"id": t["id"]})).unwrap();
        assert!(
            runs[0]["summary"]
                .as_str()
                .unwrap_or("")
                .contains("Asked you first")
                || runs[0].to_string().contains("Asked you first")
        );

        // A written lesson's "read and approve" note goes once its skill is approved, or deleted.
        for how in ["skills_approve", "skills_remove"] {
            let sk =
                crate::skills::save(&m.db, "", &format!("Lesson {how}"), "1. Look.", true).unwrap();
            let note = crate::inbox::NewItem {
                kind_of: "info".into(),
                kind: "skill".into(),
                title: "Jagnar wrote a skill from your lesson".into(),
                text: "read it".into(),
                key: Some(format!("skill-written:{}", sk.id)),
                open: None,
                form: None,
                source: None,
            };
            crate::inbox::add_new(&m.db, &note).unwrap();
            let open = || {
                call(&m, "inbox_list", json!({}))
                    .unwrap()
                    .to_string()
                    .contains("Jagnar wrote a skill")
            };
            assert!(open());
            call(&m, how, json!({"id": sk.id})).unwrap();
            assert!(!open(), "{how} left the note open");
        }
    }

    /// T1 + T2 on a real master: a due reminder asks in the Inbox and a snooze brings it back; a command task runs in
    /// its own slot (never twice at once), reports, and keeps its history; a missed repeat set to skip does not run.
    #[test]
    fn reminders_and_tasks_run_on_the_master() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let now = crate::tasks::now_ms();
        let r = call(&m, "tasks_add", json!({"task": {"kind": "reminder",
            "jobs": [{"kind": "remind", "text": "call the bank"}], "schedule": {"kind": "once", "at": now}}}))
        .unwrap();
        m.tasks_tick();
        let inbox = || {
            call(&m, "inbox_list", json!({}))
                .unwrap()
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        wait_for(|| inbox().iter().any(|i| i["kind"] == "reminder"));
        let item = inbox()
            .into_iter()
            .find(|i| i["kind"] == "reminder")
            .unwrap();
        assert_eq!(
            (item["type"].as_str(), item["title"].as_str()),
            (Some("answer"), Some("call the bank"))
        );
        let task = |id: &Value| {
            call(&m, "tasks_list", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["id"] == *id)
                .cloned()
                .unwrap()
        };
        assert_eq!(task(&r["id"])["state"], "done");
        call(
            &m,
            "inbox_answer",
            json!({"id": item["id"], "answer": {"choice": "snooze10"}}),
        )
        .unwrap();
        let back = task(&r["id"]);
        assert_eq!(back["state"], "on");
        assert!(back["nextAt"].as_i64().unwrap() >= now + 9 * 60_000);
        // A typed time it cannot read asks again, saying so.
        call(&m, "tasks_snooze", json!({"id": r["id"], "when": "1m"})).unwrap();
        assert!(call(&m, "tasks_snooze", json!({"id": r["id"], "when": "later"})).is_err());

        // A command task, run when asked: one slot, a report, a history.
        let t = call(&m, "tasks_add", json!({"task": {"title": "say hi",
            "jobs": [{"kind": "command", "command": "echo hi && sleep 1"}], "schedule": {"kind": "manual"}}}))
        .unwrap();
        assert_eq!(
            call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap(),
            true
        );
        assert_eq!(
            call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap(),
            false,
            "never twice at once"
        );
        wait_for(|| task(&t["id"])["lastOk"] == true && task(&t["id"])["running"] == false);
        let runs = call(&m, "tasks_runs", json!({"id": t["id"]})).unwrap();
        let runs = runs.as_array().unwrap();
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().any(|r| r["by"] == "skipped"));
        assert!(runs.iter().any(|r| r["ok"] == true && r["report"][0]["text"].as_str().unwrap().contains("hi")));
        let note = inbox().into_iter().find(|i| i["kind"] == "task").unwrap();
        assert_eq!(
            (note["type"].as_str(), note["title"].as_str()),
            (Some("info"), Some("say hi: done"))
        );

        // Missed while the machine was off, set to skip: nothing runs, the next time moves on.
        let skip = call(&m, "tasks_add", json!({"task": {"title": "skip me", "missed": "skip",
            "jobs": [{"kind": "command", "command": "exit 3"}], "schedule": {"kind": "every", "minutes": 60, "from": 0}}}))
        .unwrap();
        m.db.conn()
            .execute(
                "UPDATE tasks SET next_at = ?1 WHERE id = ?2",
                rusqlite::params![now - 3 * 3_600_000, skip["id"].as_str()],
            )
            .unwrap();
        m.tasks_tick();
        let s = task(&skip["id"]);
        assert!(s["nextAt"].as_i64().unwrap() > now);
        assert!(s["lastOk"].is_null(), "skipped, not run");
        // Removed: its Inbox note goes with it.
        call(&m, "tasks_remove", json!({"id": t["id"]})).unwrap();
        assert!(!inbox().iter().any(|i| i["kind"] == "task"));
    }

    /// An agent job is no plan (owner, 2026-12-04): with no project it works in the task's own folder, writes no
    /// plan file, and the project row it works under never shows in the project list. With no agent setup on this
    /// master yet it fails with a plain reason.
    #[test]
    fn an_agent_job_needs_no_project_and_writes_no_plan() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let t = call(
            &m,
            "tasks_add",
            json!({"task": {"jobs": [
            {"kind": "agent", "prompt": "Say hello"}
        ], "schedule": {"kind": "manual"}}}),
        )
        .unwrap();
        assert_eq!(t["jobs"][0]["projectId"], "");
        call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap();
        let last = || call(&m, "tasks_list", json!({})).unwrap()[0].clone();
        wait_for(|| last()["lastOk"] == false && last()["running"] == false);
        assert!(
            last()["lastText"]
                .as_str()
                .unwrap()
                .contains("has not run a plan yet"),
            "{}",
            last()["lastText"]
        );
        let own = data.path().join("tasks").join(t["id"].as_str().unwrap());
        assert!(own.is_dir(), "the task's own folder");
        assert_eq!(std::fs::read_dir(&own).unwrap().count(), 0, "no plan file");
        assert!(crate::projects::list(&m.db).unwrap().is_empty());
    }

    /// Plan files the old agent jobs wrote into projects are removed once; the owner's own files stay.
    #[test]
    fn old_task_plan_files_are_removed_once() {
        let data = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        let p = crate::projects::add(&m.db, &proj.path().to_string_lossy()).unwrap();
        let dir = std::path::Path::new(&p.path).join(".jagnar").join("tasks");
        std::fs::create_dir_all(&dir).unwrap();
        let old = "# Task: Tidy

Written by Jagnar for this task and written again before each run; change the task, not this file.
";
        std::fs::write(dir.join("a.md"), old).unwrap();
        m.remove_old_task_plans();
        assert!(!dir.exists(), "the emptied folder goes too");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.md"), old).unwrap();
        std::fs::write(
            dir.join("mine.md"),
            "# Task: my notes
",
        )
        .unwrap();
        m.remove_old_task_plans();
        assert!(dir.join("b.md").exists(), "once only");
        std::fs::remove_file(data.path().join("tasks").join(".old-task-plans-removed")).unwrap();
        m.remove_old_task_plans();
        assert!(!dir.join("b.md").exists() && dir.join("mine.md").exists());
    }

    /// T3: plan and agent jobs are checked like the others; a plan job in a project this master does not have fails
    /// with a plain reason, and the task goes on to report it.
    #[test]
    fn plan_and_agent_jobs_are_checked_and_report_a_missing_project() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let bad = |job: Value| {
            call(
                &m,
                "tasks_add",
                json!({"task": {"jobs": [job], "schedule": {"kind": "manual"}}}),
            )
            .unwrap_err()
        };
        assert!(
            bad(json!({"kind": "plan", "projectId": "", "file": "PLAN.md"}))
                .contains("project and plan file")
        );
        assert!(
            bad(json!({"kind": "agent", "projectId": "p", "prompt": " "})).contains("Say what")
        );
        assert!(
            bad(json!({"kind": "plan", "projectId": "p", "file": "A.md", "budget": -1}))
                .contains("dollars")
        );
        let t = call(&m, "tasks_add", json!({"task": {"jobs": [
            {"kind": "plan", "projectId": "gone", "file": "PLAN-A.md"},
            {"kind": "plan", "projectId": "gone", "file": "PLAN-B.md", "steps": " 2-3 ", "check": false}
        ], "schedule": {"kind": "manual"}}}))
        .unwrap();
        assert_eq!(t["title"], "Run PLAN-A.md");
        assert_eq!(t["jobs"][1]["steps"], "2-3");
        assert_eq!(
            t["jobs"][0]["check"], true,
            "the check before the run is on unless turned off"
        );
        call(&m, "tasks_run_now", json!({"id": t["id"]})).unwrap();
        let last = || call(&m, "tasks_list", json!({})).unwrap()[0].clone();
        wait_for(|| last()["lastOk"] == false && last()["running"] == false);
        assert!(
            last()["lastText"]
                .as_str()
                .unwrap()
                .contains("not on this machine"),
            "{}",
            last()["lastText"]
        );
        assert!(
            last()["lastText"]
                .as_str()
                .unwrap()
                .starts_with("0 of 2 jobs done")
        );
    }

    /// Live, with this machine's real agent (a few cents): a project-less agent job does its work in the task's own
    /// folder and reports; one that asks gets its question into the Inbox, and the answer carries the same session
    /// on. Needs a kept plan-run start: JAGNAR_LIVE_STARTS=<a data folder's run-starts>
    /// `cargo test --lib live_agent_job -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_agent_job() {
        let from = std::path::PathBuf::from(std::env::var("JAGNAR_LIVE_STARTS").unwrap());
        let data = tempfile::tempdir().unwrap();
        let starts = data.path().join("run-starts");
        std::fs::create_dir_all(&starts).unwrap();
        for e in std::fs::read_dir(&from).unwrap().flatten() {
            std::fs::copy(e.path(), starts.join(e.file_name())).unwrap();
        }
        let m = Master::open(data.path()).unwrap().shared();
        signed_in(&m);
        let list = || call(&m, "tasks_list", json!({})).unwrap();
        let task = |id: &Value| {
            list()
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["id"] == *id)
                .cloned()
                .unwrap()
        };
        let ended = |id: &Value, runs: usize| {
            for _ in 0..600 {
                let h = call(&m, "tasks_runs", json!({"id": id})).unwrap();
                let done = h
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|r| !r["endedAt"].is_null())
                    .count();
                if done >= runs && task(id)["running"] == false {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            panic!("waited 10 minutes");
        };

        let a = call(&m, "tasks_add", json!({"task": {"title": "Live hello", "jobs": [{"kind": "agent", "budget": 0.5,
            "prompt": "Make a file named hello.txt in your folder holding the words: live test. Then list the files in the folder and report them."}],
            "schedule": {"kind": "manual"}}}))
        .unwrap();
        call(&m, "tasks_run_now", json!({"id": a["id"]})).unwrap();
        ended(&a["id"], 1);
        println!("hello job: {}", task(&a["id"])["lastText"]);
        assert_eq!(task(&a["id"])["lastOk"], true);
        let own = data.path().join("tasks").join(a["id"].as_str().unwrap());
        let hello = std::fs::read_to_string(own.join("hello.txt")).unwrap();
        assert!(hello.contains("live test"), "{hello}");

        let b = call(&m, "tasks_add", json!({"task": {"title": "Live colour", "jobs": [{"kind": "agent", "budget": 0.5,
            "prompt": "Before doing anything else, ask the owner which colour to write. Then write that colour into colour.txt in your folder and report."}],
            "schedule": {"kind": "manual"}}}))
        .unwrap();
        call(&m, "tasks_run_now", json!({"id": b["id"]})).unwrap();
        ended(&b["id"], 1);
        println!("colour job, first run: {}", task(&b["id"])["lastText"]);
        assert!(
            task(&b["id"])["lastText"]
                .as_str()
                .unwrap()
                .starts_with("Waiting for you")
        );
        let key = format!("task-question:{}", b["id"].as_str().unwrap());
        call(
            &m,
            "inbox_answer",
            json!({"key": key, "answer": {"text": "green"}}),
        )
        .unwrap();
        ended(&b["id"], 2);
        println!(
            "colour job, after the answer: {}",
            task(&b["id"])["lastText"]
        );
        assert_eq!(task(&b["id"])["lastOk"], true);
        let own = data.path().join("tasks").join(b["id"].as_str().unwrap());
        let colour = std::fs::read_to_string(own.join("colour.txt")).unwrap();
        assert!(colour.to_lowercase().contains("green"), "{colour}");
        assert!(crate::projects::list(&m.db).unwrap().is_empty());
    }

    #[test]
    fn a_batch_report_says_where_it_stopped() {
        let r = [
            json!({"job": "a", "ok": true, "text": "fine"}),
            json!({"job": "b", "ok": false, "text": "Exit code 1."}),
        ];
        assert_eq!(
            summary_of(&r, 3),
            "1 of 3 jobs done; this one failed: b\nExit code 1."
        );
        assert_eq!(summary_of(&r[..1], 1), "fine");
        assert_eq!(summary_of(&r[..1], 2), "All 2 jobs done.\nfine");
    }
}
