//! Tasks and reminders (T1, T2; docs/PLAN-TASKS.md). A task is work a machine does on its own, once, on a timer or
//! when asked; a reminder is a task that tells the owner something at a time. Both belong to the machine (its master
//! keeps and runs them), not to a project; a task may point at a project it works in. A task holds an ordered list of
//! jobs, run one after another (a batch), stopping at the first that fails.
//!
//! This file is the store and the time sums. Running the jobs, the timer and the commands are the master's
//! (master_tasks.rs).

use crate::store::Db;
use jiff::tz::TimeZone;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// How often each master looks for due tasks.
pub const TICK: std::time::Duration = std::time::Duration::from_secs(15);
/// Due longer ago than this: missed while the machine was off (or asleep), so the task's "missed" setting applies.
pub const LATE_MS: i64 = 2 * 60_000;
/// A command job's time limit when the task gives none, and the most it may give.
pub const COMMAND_MINUTES: u32 = 10;
pub const COMMAND_MINUTES_MAX: u32 = 24 * 60;
/// Past runs kept per task (its history in the Tasks view).
pub const KEEP_RUNS: i64 = 50;
const MAX_JOBS: usize = 20;
const MAX_TITLE: usize = 200;
const MAX_TEXT: usize = 8000;
const MINUTE: i64 = 60_000;

/// One job of a task, run in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Job {
    /// Tells the owner `text` (a reminder): a highlighted Inbox question with Done and Snooze, and a banner.
    #[serde(rename = "remind")]
    Remind { text: String },
    /// Runs a shell command on the task's machine (in its project's folder, else the home folder). `minutes`: its
    /// time limit.
    #[serde(rename = "command")]
    Command {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minutes: Option<u32>,
    },
    /// T3: runs a plan of a project on this machine, as `jagnar-master plan run` does (the project's last start
    /// settings: agent, models, run rules), and waits for it to end. Several plan jobs in a row are a plan list. A run
    /// already going in that project is waited for first. `steps`: only these ("2-4"); `budget`: its dollars;
    /// `check`: the read-only check before the run.
    #[serde(rename = "plan")]
    Plan {
        #[serde(rename = "projectId")]
        project_id: String,
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steps: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget: Option<f64>,
        #[serde(default = "yes")]
        check: bool,
    },
    /// T3: one piece of agent work said in words, done by the working agent itself, unattended (no plan, no runner):
    /// in its project when it names one, else in the task's own folder. The run rules decide what it may do with
    /// nobody there; what truly needs the owner asks in the Inbox.
    #[serde(rename = "agent")]
    Agent {
        /// Empty: no project.
        #[serde(rename = "projectId", default)]
        project_id: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget: Option<f64>,
    },
    /// K5: a job on this machine's screen (V3), said in words. `skill`: a skill the owner taught (by name);
    /// `steps`: this task's own training (task-bound: not a voice skill). When it is due and the owner is at the
    /// computer, Jagnar asks first (start now, in 10 minutes, or skip this time). `offscreen`: in Jagnar's own
    /// headless browser instead (web pages only, its own kept sign-ins): never asks first, never waits.
    #[serde(rename = "screen")]
    Screen {
        goal: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        skill: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        steps: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offscreen: bool,
    },
}

fn yes() -> bool {
    true
}

/// When a task runs by itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Schedule {
    /// Once, at `at` (milliseconds since 1970).
    #[serde(rename = "once")]
    Once { at: i64 },
    /// Every `minutes`, counted from `from`.
    #[serde(rename = "every")]
    Every { minutes: u32, from: i64 },
    /// At `time` ("HH:MM", the machine's local time) on `days` (1 Monday … 7 Sunday; none: every day).
    #[serde(rename = "daily")]
    Daily {
        time: String,
        #[serde(default)]
        days: Vec<u8>,
    },
    /// Only when asked ("Run now", `jagnar-master task run`).
    #[serde(rename = "manual")]
    Manual,
}

impl Schedule {
    fn repeats(&self) -> bool {
        matches!(self, Schedule::Every { .. } | Schedule::Daily { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    /// "task" or "reminder".
    pub kind: String,
    pub title: String,
    pub project_id: Option<String>,
    pub jobs: Vec<Job>,
    pub schedule: Schedule,
    /// A time missed while the machine was off: "once" (run once when it is back) or "skip" (to the next time).
    pub missed: String,
    /// How the owner is told: "banner" always, "email" and "sms" when asked (sent by the master, notify_send.rs).
    pub tell: Vec<String>,
    /// "on", "paused" or "done" (a one-off that ran).
    pub state: String,
    pub next_at: Option<i64>,
    pub last_at: Option<i64>,
    pub last_ok: Option<bool>,
    pub last_text: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Where it came from: "voice" when the voice added it, "" otherwise and for old records
    /// (PLAN-VOICE-HANDS 29, owner 2026-12-22).
    #[serde(default)]
    pub from: String,
    /// Running now (the master fills this in; never stored).
    #[serde(default)]
    pub running: bool,
}

/// A task as the window, the terminal or an agent sends it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    #[serde(default = "task_kind")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub jobs: Vec<Job>,
    pub schedule: Schedule,
    #[serde(default)]
    pub missed: Option<String>,
    #[serde(default)]
    pub tell: Option<Vec<String>>,
    /// "voice" when the voice adds it; empty otherwise (PLAN-VOICE-HANDS 29).
    #[serde(default)]
    pub from: String,
}

fn task_kind() -> String {
    "task".into()
}

/// One past run, newest first in the history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRun {
    pub id: String,
    pub task_id: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// None while running, or when it was skipped.
    pub ok: Option<bool>,
    /// Started after its time (the machine was off).
    pub late: bool,
    /// "timer", "now" (asked), "skipped".
    pub by: String,
    /// Per job: `{"job": "…", "ok": bool, "text": "…"}`.
    pub report: Value,
}

pub fn now_ms() -> i64 {
    crate::inbox::now_ms()
}

fn bad(why: &str) -> String {
    why.to_string()
}

/// Checks and tidies a new task. A reminder is one Remind job; a task's jobs are commands (agent work and plan lists
/// come with T3).
fn checked(t: &NewTask, now: i64) -> Result<NewTask, String> {
    let mut t = t.clone();
    if !matches!(t.kind.as_str(), "task" | "reminder") {
        return Err(bad("A task is a task or a reminder."));
    }
    if t.jobs.is_empty() || t.jobs.len() > MAX_JOBS {
        return Err(format!("A task has 1 to {MAX_JOBS} jobs."));
    }
    for j in &mut t.jobs {
        match j {
            Job::Remind { text } => {
                *text = text.trim().to_string();
                if text.is_empty() {
                    return Err(bad("What should the reminder say?"));
                }
                if text.len() > MAX_TEXT {
                    return Err(bad("The reminder's text is too long."));
                }
            }
            Job::Command { command, minutes } => {
                *command = command.trim().to_string();
                if command.is_empty() {
                    return Err(bad("A command job needs its command."));
                }
                if command.len() > MAX_TEXT {
                    return Err(bad("The command is too long."));
                }
                if let Some(m) = minutes {
                    *m = (*m).clamp(1, COMMAND_MINUTES_MAX);
                }
            }
            Job::Plan {
                project_id,
                file,
                steps,
                budget,
                ..
            } => {
                *file = file.trim().to_string();
                if project_id.trim().is_empty() || file.is_empty() {
                    return Err(bad("A plan job needs its project and plan file."));
                }
                *steps = steps
                    .take()
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty());
                if budget.is_some_and(|b| !b.is_finite() || b < 0.0) {
                    return Err(bad("A budget is an amount of dollars."));
                }
            }
            Job::Screen {
                goal, skill, steps, ..
            } => {
                *goal = goal.trim().to_string();
                *skill = skill.trim().to_string();
                *steps = steps.trim().to_string();
                if goal.is_empty() || goal.len() > MAX_TEXT {
                    return Err(bad("Say what to do on the screen (up to 8000 characters)."));
                }
                if steps.chars().count() > crate::skills::MAX_STEPS {
                    return Err(bad("The task's own steps are too long."));
                }
            }
            Job::Agent {
                project_id,
                prompt,
                budget,
            } => {
                *prompt = prompt.trim().to_string();
                *project_id = project_id.trim().to_string();
                if prompt.is_empty() || prompt.len() > MAX_TEXT {
                    return Err(bad("Say what the agent should do (up to 8000 characters)."));
                }
                if budget.is_some_and(|b| !b.is_finite() || b < 0.0) {
                    return Err(bad("A budget is an amount of dollars."));
                }
            }
        }
    }
    let reminds = t
        .jobs
        .iter()
        .filter(|j| matches!(j, Job::Remind { .. }))
        .count();
    if t.kind == "reminder" && (t.jobs.len() != 1 || reminds != 1) {
        return Err(bad("A reminder is one message."));
    }
    if t.kind == "task" && reminds > 0 {
        return Err(bad(
            "A task's jobs are commands, plans, agent work and screen jobs; a message at a time is a reminder.",
        ));
    }
    if t.title.trim().is_empty() {
        t.title = match &t.jobs[0] {
            Job::Remind { text } => text.clone(),
            Job::Command { command, .. } => command.clone(),
            Job::Plan { file, .. } => format!("Run {file}"),
            Job::Screen { goal, .. } => {
                goal.lines().next().unwrap_or("").chars().take(80).collect()
            }
            Job::Agent { prompt, .. } => prompt
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect(),
        };
    }
    t.title = t.title.trim().chars().take(MAX_TITLE).collect();
    t.project_id = t.project_id.filter(|p| !p.trim().is_empty());
    let missed = t.missed.clone().unwrap_or_else(|| "once".into());
    if !matches!(missed.as_str(), "once" | "skip") {
        return Err(bad("A missed time is run once or skipped."));
    }
    t.missed = Some(missed);
    let mut tell = t.tell.clone().unwrap_or_else(|| vec!["banner".into()]);
    // The banner (the Inbox item) always comes; email and SMS when asked (notify_send.rs).
    tell.retain(|w| matches!(w.as_str(), "email" | "sms"));
    tell.sort();
    tell.dedup();
    tell.insert(0, "banner".into());
    t.tell = Some(tell);
    match &mut t.schedule {
        Schedule::Once { at } => {
            if *at < now - MINUTE {
                return Err(bad("That time has passed."));
            }
        }
        Schedule::Every { minutes, from } => {
            if *minutes == 0 {
                return Err(bad("Every how many minutes?"));
            }
            if *from <= 0 {
                *from = now;
            }
        }
        Schedule::Daily { time, days } => {
            if hh_mm(time).is_none() {
                return Err(bad("A daily time is HH:MM (24-hour)."));
            }
            days.sort_unstable();
            days.dedup();
            if days.iter().any(|d| !(1..=7).contains(d)) {
                return Err(bad("Days are 1 (Monday) to 7 (Sunday)."));
            }
            if days.len() == 7 {
                days.clear();
            }
        }
        Schedule::Manual => {
            if t.kind == "reminder" {
                return Err(bad("A reminder needs a time."));
            }
        }
    }
    Ok(t)
}

fn hh_mm(s: &str) -> Option<(i8, i8)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (i8, i8) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
}

/// The first time the schedule falls strictly after `after`; none for a one-off or manual task.
pub fn next_after(s: &Schedule, after: i64, zone: &TimeZone) -> Option<i64> {
    match s {
        Schedule::Once { .. } | Schedule::Manual => None,
        Schedule::Every { minutes, from } => {
            let period = i64::from(*minutes).max(1) * MINUTE;
            if after < *from {
                return Some(*from);
            }
            Some(from + ((after - from) / period + 1) * period)
        }
        Schedule::Daily { time, days } => {
            let (h, m) = hh_mm(time)?;
            let mut date = jiff::Timestamp::from_millisecond(after)
                .ok()?
                .to_zoned(zone.clone())
                .date();
            for _ in 0..9 {
                let wd = date.weekday().to_monday_one_offset() as u8;
                if days.is_empty() || days.contains(&wd) {
                    let at = date
                        .at(h, m, 0, 0)
                        .to_zoned(zone.clone())
                        .ok()?
                        .timestamp()
                        .as_millisecond();
                    if at > after {
                        return Some(at);
                    }
                }
                date = date.tomorrow().ok()?;
            }
            None
        }
    }
}

/// When a new (or changed, or turned back on) task runs first.
fn first_due(s: &Schedule, now: i64, zone: &TimeZone) -> Option<i64> {
    match s {
        Schedule::Once { at } => Some(*at),
        Schedule::Every { from, .. } if *from > now => Some(*from),
        _ => next_after(s, now, zone),
    }
}

const COLUMNS: &str = "id, kind, title, project_id, jobs, schedule, missed, tell, state, next_at, last_at, last_ok, \
                       last_text, created_at, updated_at, from_where";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Task> {
    let json_of = |i: usize| -> rusqlite::Result<Value> {
        let s: String = r.get(i)?;
        Ok(serde_json::from_str(&s).unwrap_or(Value::Null))
    };
    Ok(Task {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        project_id: r.get(3)?,
        jobs: serde_json::from_value(json_of(4)?).unwrap_or_default(),
        schedule: serde_json::from_value(json_of(5)?).unwrap_or(Schedule::Manual),
        missed: r.get(6)?,
        tell: serde_json::from_value(json_of(7)?).unwrap_or_default(),
        state: r.get(8)?,
        next_at: r.get(9)?,
        last_at: r.get(10)?,
        last_ok: r.get::<_, Option<i64>>(11)?.map(|v| v != 0),
        last_text: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
        from: r.get(15)?,
        running: false,
    })
}

pub fn get(db: &Db, id: &str) -> Result<Option<Task>, String> {
    db.conn()
        .query_row(
            &format!("SELECT {COLUMNS} FROM tasks WHERE id = ?1"),
            [id],
            row,
        )
        .optional()
        .map_err(|e| e.to_string())
}

/// Reminders first, then by the next time (none last), then newest.
pub fn list(db: &Db) -> Result<Vec<Task>, String> {
    let conn = db.conn();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM tasks
             ORDER BY state = 'done', next_at IS NULL, next_at, created_at DESC"
        ))
        .map_err(|e| e.to_string())?;
    stmt.query_map([], row)
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())
}

pub fn add(db: &Db, t: &NewTask) -> Result<Task, String> {
    add_in(db, t, now_ms(), &TimeZone::system())
}

pub fn add_in(db: &Db, t: &NewTask, now: i64, zone: &TimeZone) -> Result<Task, String> {
    let t = checked(t, now)?;
    let task = Task {
        id: uuid::Uuid::new_v4().to_string(),
        kind: t.kind.clone(),
        title: t.title.clone(),
        project_id: t.project_id.clone(),
        next_at: first_due(&t.schedule, now, zone),
        jobs: t.jobs,
        schedule: t.schedule,
        missed: t.missed.unwrap_or_default(),
        tell: t.tell.unwrap_or_default(),
        state: "on".into(),
        last_at: None,
        last_ok: None,
        last_text: String::new(),
        created_at: now,
        updated_at: now,
        from: t.from.clone(),
        running: false,
    };
    db.conn()
        .execute(
            &format!("INSERT INTO tasks ({COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)"),
            params![
                task.id,
                task.kind,
                task.title,
                task.project_id,
                json!(task.jobs).to_string(),
                json!(task.schedule).to_string(),
                task.missed,
                json!(task.tell).to_string(),
                task.state,
                task.next_at,
                task.last_at,
                Option::<i64>::None,
                task.last_text,
                task.created_at,
                task.updated_at,
                task.from,
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(task)
}

/// Changes what a task does and when; its history stays. A finished one-off given a new time is on again.
pub fn update(db: &Db, id: &str, t: &NewTask) -> Result<Task, String> {
    update_in(db, id, t, now_ms(), &TimeZone::system())
}

pub fn update_in(
    db: &Db,
    id: &str,
    t: &NewTask,
    now: i64,
    zone: &TimeZone,
) -> Result<Task, String> {
    let old = get(db, id)?.ok_or("That task is gone.")?;
    let mut t = checked(t, now)?;
    t.kind = old.kind.clone();
    let next = first_due(&t.schedule, now, zone);
    let state = match old.state.as_str() {
        "paused" => "paused",
        _ if next.is_some() => "on",
        s => s,
    };
    db.conn()
        .execute(
            "UPDATE tasks SET title = ?2, project_id = ?3, jobs = ?4, schedule = ?5, missed = ?6, tell = ?7,
                 state = ?8, next_at = ?9, updated_at = ?10 WHERE id = ?1",
            params![
                id,
                t.title,
                t.project_id,
                json!(t.jobs).to_string(),
                json!(t.schedule).to_string(),
                t.missed,
                json!(t.tell).to_string(),
                state,
                next,
                now,
            ],
        )
        .map_err(|e| e.to_string())?;
    get(db, id)?.ok_or_else(|| "That task is gone.".into())
}

/// Pauses a task, or turns it back on (its next time counted from now; a one-off whose time passed runs at once).
pub fn set_on(db: &Db, id: &str, on: bool) -> Result<Task, String> {
    set_on_in(db, id, on, now_ms(), &TimeZone::system())
}

pub fn set_on_in(db: &Db, id: &str, on: bool, now: i64, zone: &TimeZone) -> Result<Task, String> {
    let t = get(db, id)?.ok_or("That task is gone.")?;
    let (state, next) = if on {
        let next = match &t.schedule {
            Schedule::Once { at } if t.state == "done" => Some((*at).max(now)),
            s => first_due(s, now, zone),
        };
        ("on", next)
    } else {
        ("paused", t.next_at)
    };
    db.conn()
        .execute(
            "UPDATE tasks SET state = ?2, next_at = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, state, next, now],
        )
        .map_err(|e| e.to_string())?;
    get(db, id)?.ok_or_else(|| "That task is gone.".into())
}

pub fn remove(db: &Db, id: &str) -> Result<bool, String> {
    let conn = db.conn();
    conn.execute("DELETE FROM task_runs WHERE task_id = ?1", [id])
        .map_err(|e| e.to_string())?;
    let n = conn
        .execute("DELETE FROM tasks WHERE id = ?1", [id])
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

/// Tasks that are on and due by `now`.
pub fn due(db: &Db, now: i64) -> Result<Vec<Task>, String> {
    let conn = db.conn();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM tasks WHERE state = 'on' AND next_at IS NOT NULL AND next_at <= ?1 ORDER BY next_at"
        ))
        .map_err(|e| e.to_string())?;
    stmt.query_map([now], row)
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())
}

/// What to do with a due task.
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    /// Run it; `late`: its time was missed (the machine was off) and it runs once now.
    Run { late: bool },
    /// Missed while the machine was off and set to skip: nothing runs, it waits for its next time.
    Skip,
}

/// Takes a due task's turn: moves its next time on (a repeat never runs once per missed time) and says whether it
/// runs. A one-off is done after its turn.
pub fn take_turn(db: &Db, t: &Task, now: i64, zone: &TimeZone) -> Result<Turn, String> {
    let late = t.next_at.is_some_and(|at| now - at > LATE_MS);
    let next = if t.schedule.repeats() {
        next_after(&t.schedule, now, zone)
    } else {
        None
    };
    let state = if next.is_some() { "on" } else { "done" };
    db.conn()
        .execute(
            "UPDATE tasks SET state = ?2, next_at = ?3, updated_at = ?4 WHERE id = ?1",
            params![t.id, state, next, now],
        )
        .map_err(|e| e.to_string())?;
    if late && t.missed == "skip" {
        let run = start_run(db, &t.id, now, true, "skipped")?;
        let note = "Missed while the machine was off; skipped to the next time.";
        end_run(
            db,
            &run,
            None,
            &json!([{"job": "", "ok": true, "text": note}]),
            note,
        )?;
        return Ok(Turn::Skip);
    }
    Ok(Turn::Run { late })
}

/// Snoozes a reminder (or moves any task's next time): it is on again and runs at `at`.
pub fn snooze(db: &Db, id: &str, at: i64) -> Result<Task, String> {
    db.conn()
        .execute(
            "UPDATE tasks SET state = 'on', next_at = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, at, now_ms()],
        )
        .map_err(|e| e.to_string())?;
    get(db, id)?.ok_or_else(|| "That reminder is gone.".into())
}

/// Notes a run's start; returns its id.
pub fn start_run(db: &Db, task: &str, now: i64, late: bool, by: &str) -> Result<String, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let conn = db.conn();
    conn.execute(
        "INSERT INTO task_runs (id, task_id, started_at, ended_at, ok, late, by, report)
         VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, '[]')",
        params![id, task, now, late as i64, by],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM task_runs WHERE task_id = ?1 AND id NOT IN (
             SELECT id FROM task_runs WHERE task_id = ?1 ORDER BY started_at DESC LIMIT ?2)",
        params![task, KEEP_RUNS],
    )
    .map_err(|e| e.to_string())?;
    Ok(id)
}

/// Notes a run's end, and the task's last result. `ok` None: skipped.
pub fn end_run(
    db: &Db,
    run: &str,
    ok: Option<bool>,
    report: &Value,
    summary: &str,
) -> Result<(), String> {
    let now = now_ms();
    let conn = db.conn();
    conn.execute(
        "UPDATE task_runs SET ended_at = ?2, ok = ?3, report = ?4 WHERE id = ?1",
        params![run, now, ok.map(|b| b as i64), report.to_string()],
    )
    .map_err(|e| e.to_string())?;
    let summary: String = summary.chars().take(2000).collect();
    conn.execute(
        "UPDATE tasks SET last_at = ?2, last_ok = ?3, last_text = ?4
         WHERE id = (SELECT task_id FROM task_runs WHERE id = ?1)",
        params![run, now, ok.map(|b| b as i64), summary],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn runs(db: &Db, task: &str, limit: i64) -> Result<Vec<TaskRun>, String> {
    let conn = db.conn();
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, started_at, ended_at, ok, late, by, report FROM task_runs
             WHERE task_id = ?1 ORDER BY started_at DESC LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;
    stmt.query_map(params![task, limit.clamp(1, KEEP_RUNS)], |r| {
        let report: String = r.get(7)?;
        Ok(TaskRun {
            id: r.get(0)?,
            task_id: r.get(1)?,
            started_at: r.get(2)?,
            ended_at: r.get(3)?,
            ok: r.get::<_, Option<i64>>(4)?.map(|v| v != 0),
            late: r.get::<_, i64>(5)? != 0,
            by: r.get(6)?,
            report: serde_json::from_str(&report).unwrap_or(Value::Null),
        })
    })
    .map_err(|e| e.to_string())?
    .collect::<Result<_, _>>()
    .map_err(|e| e.to_string())
}

/// Runs left as running by a master that ended (a restart, a crash): ended now, marked as cut off.
pub fn end_cut_off(db: &Db) -> Result<usize, String> {
    let conn = db.conn();
    let n = conn
        .execute(
            "UPDATE task_runs SET ended_at = ?1, ok = 0,
                 report = '[{\"job\":\"\",\"ok\":false,\"text\":\"Cut off: Jagnar stopped while it ran.\"}]'
             WHERE ended_at IS NULL",
            [now_ms()],
        )
        .map_err(|e| e.to_string())?;
    Ok(n)
}

/// A time the owner typed: "18:30" (the next time the clock shows it), "45m", "2h", "1d", or "2026-12-04 09:00".
/// Numbers and units only (meaning in words is the voice and chat models' part); None when it is not one of these.
pub fn parse_time(text: &str, now: i64, zone: &TimeZone) -> Option<i64> {
    let t = text.trim().to_ascii_lowercase();
    if t.is_empty() {
        return None;
    }
    if let Some((num, unit)) = t
        .find(|c: char| !c.is_ascii_digit())
        .map(|i| t.split_at(i))
        .filter(|(n, _)| !n.is_empty())
    {
        let n: i64 = num.parse().ok()?;
        let per = match unit.trim() {
            "m" | "min" | "mins" => MINUTE,
            "h" | "hr" | "hrs" => 60 * MINUTE,
            "d" => 24 * 60 * MINUTE,
            _ => 0,
        };
        if per > 0 {
            return (n > 0 && n <= 366 * 24 * 60).then(|| now + n * per);
        }
    }
    if let Some((h, m)) = hh_mm(&t) {
        let at = next_after(
            &Schedule::Daily {
                time: format!("{h:02}:{m:02}"),
                days: vec![],
            },
            now,
            zone,
        )?;
        return Some(at);
    }
    let (date, time) = t.split_once([' ', 't'])?;
    let date: jiff::civil::Date = date.parse().ok()?;
    let (h, m) = hh_mm(time)?;
    let at = date
        .at(h, m, 0, 0)
        .to_zoned(zone.clone())
        .ok()?
        .timestamp()
        .as_millisecond();
    (at > now - MINUTE).then_some(at)
}

/// The Inbox question a due reminder asks (T2): highlighted, with Done and Snooze; `late` when its time passed while
/// the machine was off.
pub fn reminder_item(
    t: &Task,
    text: &str,
    due_at: i64,
    late: bool,
    zone: &TimeZone,
) -> crate::inbox::NewItem {
    let when = clock(due_at, zone);
    crate::inbox::NewItem {
        kind_of: "answer".into(),
        kind: "reminder".into(),
        title: text.chars().take(MAX_TITLE).collect(),
        text: if late {
            format!("Late: it was due at {when}, while the machine was off.")
        } else {
            format!("Reminder for {when}.")
        },
        key: Some(format!("reminder:{}", t.id)),
        open: Some(json!({"label": "Open Reminders", "view": "reminders"})),
        form: Some(json!({
            "choices": [
                {"id": "done", "label": "Done"},
                {"id": "snooze10", "label": "In 10 minutes"},
                {"id": "snooze60", "label": "In 1 hour"},
                {"id": "tomorrow", "label": "Tomorrow"},
            ],
            "text": "Or another time: 18:30, 45m, 2h, 1d",
        })),
        source: Some(json!({"kind": "reminder", "taskId": t.id})),
    }
}

/// The Inbox note a task run leaves (T1): one per task, the newest replacing the last, so a repeat every few hours
/// does not fill the Inbox (its history is in the Tasks view). `ok` None: the owner stopped it (T4).
pub fn report_item(t: &Task, ok: Option<bool>, late: bool, summary: &str) -> crate::inbox::NewItem {
    let lead = if late {
        "Ran late (the machine was off). "
    } else {
        ""
    };
    crate::inbox::NewItem {
        kind_of: if ok == Some(false) { "problem" } else { "info" }.into(),
        kind: "task".into(),
        title: format!(
            "{}: {}",
            t.title,
            match ok {
                Some(true) => "done",
                Some(false) => "failed",
                None => "stopped",
            }
        ),
        text: format!("{lead}{}", summary.chars().take(3000).collect::<String>()),
        key: Some(format!("task:{}", t.id)),
        open: Some(json!({"label": "Open Tasks", "view": "tasks"})),
        form: None,
        source: Some(json!({"kind": "task", "taskId": t.id})),
    }
}

/// "17:00", or "Thu 4 Dec 17:00" when it is not today.
pub fn clock(ms: i64, zone: &TimeZone) -> String {
    let Ok(ts) = jiff::Timestamp::from_millisecond(ms) else {
        return String::new();
    };
    let z = ts.to_zoned(zone.clone());
    let today = jiff::Timestamp::now().to_zoned(zone.clone()).date();
    if z.date() == today {
        z.strftime("%H:%M").to_string()
    } else {
        z.strftime("%a %-d %b %H:%M").to_string()
    }
}

/// What an answer to a reminder asks: done (None), or the time it comes back.
pub fn reminder_answer(answer: &Value, now: i64, zone: &TimeZone) -> Result<Option<i64>, String> {
    let text = answer["text"].as_str().unwrap_or("").trim();
    if !text.is_empty() {
        return parse_time(text, now, zone).map(Some).ok_or_else(|| {
            format!("\"{text}\" is not a time I can read. Try 18:30, 45m, 2h or 1d.")
        });
    }
    Ok(match answer["choice"].as_str().unwrap_or("") {
        "snooze10" => Some(now + 10 * MINUTE),
        "snooze60" => Some(now + 60 * MINUTE),
        "tomorrow" => Some(now + 24 * 60 * MINUTE),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc() -> TimeZone {
        TimeZone::UTC
    }

    // 2026-12-03 10:00:00 UTC, a Thursday.
    const NOW: i64 = 1_796_292_000_000;

    fn reminder(text: &str, schedule: Schedule) -> NewTask {
        NewTask {
            kind: "reminder".into(),
            title: String::new(),
            project_id: None,
            jobs: vec![Job::Remind { text: text.into() }],
            schedule,
            missed: None,
            tell: None,
            from: String::new(),
        }
    }

    fn command(cmd: &str, schedule: Schedule, missed: &str) -> NewTask {
        NewTask {
            kind: "task".into(),
            title: "mail check".into(),
            project_id: None,
            jobs: vec![Job::Command {
                command: cmd.into(),
                minutes: None,
            }],
            schedule,
            missed: Some(missed.into()),
            tell: None,
            from: String::new(),
        }
    }

    #[test]
    fn the_clock_check_is_a_thursday_at_ten() {
        let z = jiff::Timestamp::from_millisecond(NOW)
            .unwrap()
            .to_zoned(utc());
        assert_eq!(
            z.strftime("%Y-%m-%d %H:%M %a").to_string(),
            "2026-12-03 10:00 Thu"
        );
    }

    #[test]
    fn schedules_find_their_next_time() {
        let z = utc();
        let every = Schedule::Every {
            minutes: 720,
            from: NOW,
        };
        assert_eq!(next_after(&every, NOW, &z), Some(NOW + 720 * MINUTE));
        // Many missed times: the next one only, never one per missed time.
        assert_eq!(
            next_after(&every, NOW + 10 * 720 * MINUTE + 5, &z),
            Some(NOW + 11 * 720 * MINUTE)
        );
        let daily = Schedule::Daily {
            time: "09:00".into(),
            days: vec![],
        };
        assert_eq!(next_after(&daily, NOW, &z), Some(NOW + 23 * 60 * MINUTE));
        let later_today = Schedule::Daily {
            time: "17:30".into(),
            days: vec![],
        };
        assert_eq!(next_after(&later_today, NOW, &z), Some(NOW + 450 * MINUTE));
        // Mondays only: from Thursday 10:00 to Monday 09:00.
        let monday = Schedule::Daily {
            time: "09:00".into(),
            days: vec![1],
        };
        assert_eq!(
            next_after(&monday, NOW, &z),
            Some(NOW + (3 * 24 + 23) * 60 * MINUTE)
        );
        assert_eq!(next_after(&Schedule::Once { at: NOW }, NOW - 1, &z), None);
    }

    #[test]
    fn a_reminder_is_one_message_at_a_time() {
        let db = Db::open_in_memory().unwrap();
        let z = utc();
        let r = add_in(
            &db,
            &reminder(
                "call the bank",
                Schedule::Once {
                    at: NOW + 7 * 3_600_000,
                },
            ),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(r.title, "call the bank");
        assert_eq!(r.next_at, Some(NOW + 7 * 3_600_000));
        assert_eq!(r.missed, "once");
        assert!(add_in(&db, &reminder(" ", Schedule::Once { at: NOW }), NOW, &z).is_err());
        assert!(add_in(&db, &reminder("x", Schedule::Manual), NOW, &z).is_err());
        assert!(
            add_in(
                &db,
                &reminder(
                    "x",
                    Schedule::Once {
                        at: NOW - 3_600_000
                    }
                ),
                NOW,
                &z
            )
            .is_err()
        );
        let mut two = reminder("x", Schedule::Once { at: NOW });
        two.jobs.push(Job::Command {
            command: "ls".into(),
            minutes: None,
        });
        assert!(add_in(&db, &two, NOW, &z).is_err());
        let mut wrong = command("ls", Schedule::Manual, "once");
        wrong.jobs.push(Job::Remind { text: "x".into() });
        assert!(add_in(&db, &wrong, NOW, &z).is_err());
    }

    #[test]
    fn a_due_one_off_runs_once_and_is_done() {
        let db = Db::open_in_memory().unwrap();
        let z = utc();
        let r = add_in(
            &db,
            &reminder("tea", Schedule::Once { at: NOW + MINUTE }),
            NOW,
            &z,
        )
        .unwrap();
        assert!(due(&db, NOW).unwrap().is_empty());
        let d = due(&db, NOW + MINUTE).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(
            take_turn(&db, &d[0], NOW + MINUTE, &z).unwrap(),
            Turn::Run { late: false }
        );
        let after = get(&db, &r.id).unwrap().unwrap();
        assert_eq!(after.state, "done");
        assert_eq!(after.next_at, None);
        assert!(due(&db, NOW + 10 * MINUTE).unwrap().is_empty());
        // Snoozed: on again at the new time.
        let s = snooze(&db, &r.id, NOW + 20 * MINUTE).unwrap();
        assert_eq!(
            (s.state.as_str(), s.next_at),
            ("on", Some(NOW + 20 * MINUTE))
        );
    }

    #[test]
    fn a_missed_time_runs_once_or_is_skipped_as_set() {
        let db = Db::open_in_memory().unwrap();
        let z = utc();
        let every = Schedule::Every {
            minutes: 720,
            from: NOW,
        };
        let once = add_in(&db, &command("true", every.clone(), "once"), NOW, &z).unwrap();
        let skip = add_in(&db, &command("true", every, "skip"), NOW, &z).unwrap();
        // The machine was off for three days.
        let back = NOW + 3 * 24 * 3_600_000 + 5 * MINUTE;
        let d = due(&db, back).unwrap();
        assert_eq!(d.len(), 2);
        for t in &d {
            let turn = take_turn(&db, t, back, &z).unwrap();
            if t.id == once.id {
                assert_eq!(turn, Turn::Run { late: true });
            } else {
                assert_eq!(turn, Turn::Skip);
            }
            let t = get(&db, &t.id).unwrap().unwrap();
            assert_eq!(t.next_at, Some(NOW + 7 * 720 * MINUTE));
            assert_eq!(t.state, "on");
        }
        assert!(due(&db, back).unwrap().is_empty());
        let skipped = runs(&db, &skip.id, 10).unwrap();
        assert_eq!(skipped.len(), 1);
        assert_eq!(
            (skipped[0].by.as_str(), skipped[0].ok, skipped[0].late),
            ("skipped", None, true)
        );
    }

    #[test]
    fn pause_edit_and_history() {
        let db = Db::open_in_memory().unwrap();
        let z = utc();
        let t = add_in(
            &db,
            &command(
                "true",
                Schedule::Daily {
                    time: "09:00".into(),
                    days: vec![],
                },
                "once",
            ),
            NOW,
            &z,
        )
        .unwrap();
        let p = set_on_in(&db, &t.id, false, NOW, &z).unwrap();
        assert_eq!(p.state, "paused");
        assert!(due(&db, NOW + 48 * 3_600_000).unwrap().is_empty());
        let on = set_on_in(&db, &t.id, true, NOW + 48 * 3_600_000, &z).unwrap();
        assert_eq!(on.next_at, Some(NOW + (48 + 23) * 3_600_000));
        let changed = update_in(
            &db,
            &t.id,
            &command(
                "echo hi",
                Schedule::Every {
                    minutes: 30,
                    from: 0,
                },
                "skip",
            ),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(changed.next_at, Some(NOW + 30 * MINUTE));
        assert_eq!(changed.missed, "skip");
        for i in 0..(KEEP_RUNS + 3) {
            let run = start_run(&db, &t.id, NOW + i, false, "now").unwrap();
            end_run(&db, &run, Some(true), &json!([]), "fine").unwrap();
        }
        assert_eq!(runs(&db, &t.id, 100).unwrap().len() as i64, KEEP_RUNS);
        let t = get(&db, &t.id).unwrap().unwrap();
        assert_eq!((t.last_ok, t.last_text.as_str()), (Some(true), "fine"));
        let open = start_run(&db, &t.id, NOW + 100, false, "timer").unwrap();
        assert_eq!(end_cut_off(&db).unwrap(), 1);
        assert_eq!(runs(&db, &t.id, 1).unwrap()[0].id, open);
        assert!(remove(&db, &t.id).unwrap());
        assert!(runs(&db, &t.id, 10).unwrap().is_empty());
    }

    #[test]
    fn typed_times_are_read_or_refused() {
        let z = utc();
        assert_eq!(parse_time("45m", NOW, &z), Some(NOW + 45 * MINUTE));
        assert_eq!(parse_time("2h", NOW, &z), Some(NOW + 120 * MINUTE));
        assert_eq!(parse_time("1 d", NOW, &z), Some(NOW + 24 * 60 * MINUTE));
        assert_eq!(parse_time("18:30", NOW, &z), Some(NOW + 510 * MINUTE));
        // Earlier than now: tomorrow.
        assert_eq!(parse_time("09:00", NOW, &z), Some(NOW + 23 * 60 * MINUTE));
        assert_eq!(
            parse_time("2026-12-04 09:00", NOW, &z),
            Some(NOW + 23 * 60 * MINUTE)
        );
        for bad in ["", "soon", "25:00", "0m", "2026-12-01 09:00", "12x"] {
            assert_eq!(parse_time(bad, NOW, &z), None, "{bad}");
        }
        assert_eq!(
            reminder_answer(&json!({"choice": "done"}), NOW, &z),
            Ok(None)
        );
        assert_eq!(
            reminder_answer(&json!({"choice": "snooze10"}), NOW, &z),
            Ok(Some(NOW + 10 * MINUTE))
        );
        assert_eq!(
            reminder_answer(&json!({"choice": "done", "text": "2h"}), NOW, &z),
            Ok(Some(NOW + 120 * MINUTE))
        );
        assert!(reminder_answer(&json!({"choice": "done", "text": "later"}), NOW, &z).is_err());
    }

    #[test]
    fn the_reminder_question_and_task_report_read_well() {
        let db = Db::open_in_memory().unwrap();
        let z = utc();
        let r = add_in(
            &db,
            &reminder("call the bank", Schedule::Once { at: NOW + MINUTE }),
            NOW,
            &z,
        )
        .unwrap();
        let item = reminder_item(&r, "call the bank", NOW + MINUTE, true, &z);
        assert_eq!(
            (item.kind_of.as_str(), item.kind.as_str()),
            ("answer", "reminder")
        );
        assert!(item.text.starts_with("Late:"));
        assert!(crate::inbox::add(&db, &item).is_ok());
        let t = add_in(&db, &command("true", Schedule::Manual, "once"), NOW, &z).unwrap();
        let rep = report_item(&t, Some(false), false, "Exit code 1.");
        assert_eq!(
            report_item(&t, None, false, "x").title,
            "mail check: stopped"
        );
        assert_eq!(
            (rep.kind_of.as_str(), rep.title.as_str()),
            ("problem", "mail check: failed")
        );
        assert!(crate::inbox::add(&db, &rep).is_ok());
    }

    // PLAN-VOICE-HANDS 29: where a task came from is kept; old records and old senders read as "".
    #[test]
    fn where_a_task_came_from_is_kept_and_old_ones_read_as_empty() {
        let old: NewTask = serde_json::from_value(json!({
            "kind": "reminder",
            "jobs": [{"kind": "remind", "text": "test reminder"}],
            "schedule": {"kind": "manual"}
        }))
        .unwrap();
        assert_eq!(old.from, "");
        let old_task: Task = serde_json::from_value(json!({
            "id": "t1", "kind": "reminder", "title": "test", "projectId": null,
            "jobs": [{"kind": "remind", "text": "test reminder"}], "schedule": {"kind": "manual"},
            "missed": "once", "tell": ["banner"], "state": "on", "nextAt": null, "lastAt": null,
            "lastOk": null, "lastText": "", "createdAt": 1, "updatedAt": 1
        }))
        .unwrap();
        assert_eq!(old_task.from, "");

        let db = Db::open_in_memory().unwrap();
        let z = utc();
        // A row written before the column was there reads as "".
        db.conn()
            .execute(
                "INSERT INTO tasks (id, kind, title, project_id, jobs, schedule, missed, tell, state, created_at,
                                    updated_at)
                 VALUES ('old', 'reminder', 'test', NULL, '[]', '{\"kind\":\"manual\"}', 'once',
                         '[]', 'on', 1, 1)",
                [],
            )
            .unwrap();
        assert_eq!(get(&db, "old").unwrap().unwrap().from, "");

        let mut new = reminder("test reminder", Schedule::Once { at: NOW + MINUTE });
        new.from = "voice".into();
        let added = add_in(&db, &new, NOW, &z).unwrap();
        assert_eq!(added.from, "voice");
        assert_eq!(get(&db, &added.id).unwrap().unwrap().from, "voice");
        let back: Task = serde_json::from_value(json!(added)).unwrap();
        assert_eq!(back, added);
        // An edit keeps where it came from.
        let mut edit = reminder(
            "test reminder, moved",
            Schedule::Once {
                at: NOW + 2 * MINUTE,
            },
        );
        edit.from = String::new();
        let changed = update_in(&db, &added.id, &edit, NOW, &z).unwrap();
        assert_eq!(changed.from, "voice");
    }
}
