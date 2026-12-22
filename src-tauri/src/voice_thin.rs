//! The voice's thin layer (PLAN-VOICE-HANDS 22, owner 2026-12-22): what every voice turn carries about the user,
//! kept small so the voice stays fast. Two parts:
//! - About me as a short summary (at most SUMMARY_MAX characters). The window makes it in the background on a free
//!   or local model when About me changes, never during a turn, and saves it here with a fingerprint of the entries
//!   it was made from; a summary whose fingerprint no longer matches is not used (the raw lines, trimmed, go instead
//!   until a new one is made).
//! - The user's regular things, worked out here in code once a day from what the user does: the projects used most
//!   lately (1 to 3), tasks that run daily or very often, reminders due today or within 24 hours. Read-only and
//!   never memory entries: nothing waits for Keep.
//!
//! Anything else (a project, a plan, a task by name) is found on the spot when the user names it (steps 23-24).

use crate::memory::Entry;
use crate::store::Db;
use crate::tasks::{Schedule, Task};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The kept summary and regular things, in the data folder.
const FILE: &str = "voice-thin.json";
/// The longest About me summary the voice gets.
pub const SUMMARY_MAX: usize = 600;
/// About me entries the summary is made from, and the length of each.
pub const ABOUT_LINES: usize = 40;
const ABOUT_LINE_MAX: usize = 300;
/// Until a summary exists: this many raw lines at most, and this many characters in all.
pub const RAW_LINES: usize = 12;
pub const RAW_MAX: usize = 1200;
/// Projects, frequent tasks and near reminders shown at most, and the length of one line.
pub const TOP_PROJECTS: usize = 3;
pub const TOP_TASKS: usize = 3;
pub const TOP_REMINDERS: usize = 5;
pub const LINE_MAX: usize = 120;
/// How far back "lately" looks for project use (seconds, as projects and chats keep their times).
pub const LATELY_SECS: i64 = 14 * 24 * 3600;
/// A task running at least this often counts as very often: every day, or this many days a week.
const OFTEN_MINUTES: u32 = 24 * 60;
const OFTEN_DAYS: usize = 3;
const DAY_MS: i64 = 24 * 3600 * 1000;

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
struct Kept {
    #[serde(default)]
    summary: String,
    /// The fingerprint of the About me lines the summary was made from.
    #[serde(default)]
    fp: String,
    #[serde(default)]
    regular: Regular,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
struct Regular {
    /// The local day they were worked out on ("2026-12-22").
    #[serde(default)]
    day: String,
    /// The tasks' stamp then: a reminder added or done today is seen the same day.
    #[serde(default)]
    stamp: String,
    #[serde(default)]
    lines: Vec<String>,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn read(dir: &Path) -> Kept {
    std::fs::read_to_string(path(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write(dir: &Path, k: &Kept) -> Result<(), String> {
    let text = serde_json::to_string(k).map_err(|e| e.to_string())?;
    std::fs::write(path(dir), text).map_err(|e| e.to_string())
}

/// Cuts `text` to at most `max` characters, at the end of a word when there is one near.
pub fn cut(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let head: String = text.chars().take(max.saturating_sub(1)).collect();
    let at = head
        .rfind(' ')
        .filter(|&i| i > head.len() / 2)
        .unwrap_or(head.len());
    format!("{}…", head[..at].trim_end_matches([',', ';', ':', ' ']))
}

/// About me as lines (kept entries, no skills: those are jobs, not the user), what the summary is made from.
pub fn about_lines(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e.part() == "me" && e.kind != "skill" && e.status == "active")
        .map(|e| {
            if e.body.is_empty() {
                e.title.clone()
            } else {
                format!("{}: {}", e.title, e.body)
            }
        })
        .map(|l| cut(&l, ABOUT_LINE_MAX))
        .take(ABOUT_LINES)
        .collect()
}

/// Which About me lines a summary was made from: the same entries in any order give the same fingerprint, any edit a
/// new one.
pub fn fingerprint(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut sorted: Vec<&str> = lines.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let h = Sha256::digest(sorted.join("\n").as_bytes());
    h.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// The raw lines the voice gets while no summary fits: the first RAW_LINES, RAW_MAX characters in all.
pub fn raw_lines(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut size = 0;
    for l in lines.iter().take(RAW_LINES) {
        let l = cut(l, 200);
        size += l.chars().count();
        if size > RAW_MAX {
            break;
        }
        out.push(l);
    }
    out
}

/// Keeps a summary the window made, cut to SUMMARY_MAX, with the fingerprint of the lines it was made from.
pub fn save_summary(dir: &Path, summary: &str, fp: &str) -> Result<String, String> {
    let summary = cut(summary, SUMMARY_MAX);
    let mut k = read(dir);
    k.summary = summary.clone();
    k.fp = fp.to_string();
    write(dir, &k)?;
    Ok(summary)
}

/// What the voice knows every turn: the summary when it was made from today's About me (else "", with `stale` set so
/// the window makes a new one in the background), the raw lines meanwhile, and the regular things.
pub fn state(dir: &Path, db: &Db, now_ms: i64, zone: &TimeZone) -> Result<Value, String> {
    let lines = about_lines(&crate::memory::list(db, None, false)?);
    let fp = fingerprint(&lines);
    let k = read(dir);
    let fresh = !fp.is_empty() && k.fp == fp && !k.summary.is_empty();
    Ok(json!({
        "summary": if fresh { k.summary.as_str() } else { "" },
        "stale": !fp.is_empty() && !fresh,
        "fp": fp,
        "lines": if fresh { Vec::new() } else { raw_lines(&lines) },
        "regular": regular(dir, db, now_ms, zone)?,
    }))
}

/// How much a project was used lately.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub name: String,
    pub path: String,
    /// Chats with activity lately.
    pub chats: i64,
    /// Plan runs lately.
    pub runs: i64,
    /// When it was last opened (seconds).
    pub opened_at: i64,
}

/// The projects used most lately, best first: chats and plan runs lately, with a recent opening counting once; ties
/// go to the one opened last. Projects not used lately are left out.
pub fn top_projects(usage: &[Usage], now_secs: i64) -> Vec<String> {
    let since = now_secs - LATELY_SECS;
    let score = |u: &Usage| u.chats + u.runs + i64::from(u.opened_at >= since);
    let mut used: Vec<&Usage> = usage.iter().filter(|u| score(u) > 0).collect();
    used.sort_by(|a, b| score(b).cmp(&score(a)).then(b.opened_at.cmp(&a.opened_at)));
    used.into_iter()
        .take(TOP_PROJECTS)
        .map(|u| {
            let mut did = Vec::new();
            if u.chats > 0 {
                did.push(format!(
                    "{} chat{}",
                    u.chats,
                    if u.chats == 1 { "" } else { "s" }
                ));
            }
            if u.runs > 0 {
                did.push(format!(
                    "{} plan run{}",
                    u.runs,
                    if u.runs == 1 { "" } else { "s" }
                ));
            }
            let did = if did.is_empty() {
                "opened lately".to_string()
            } else {
                format!("{} lately", did.join(", "))
            };
            cut(&format!("Project {} ({}): {did}", u.name, u.path), LINE_MAX)
        })
        .collect()
}

/// How often a task runs by itself, in minutes between runs (None: not often enough to be a regular thing).
fn often(s: &Schedule) -> Option<u32> {
    match s {
        Schedule::Every { minutes, .. } if *minutes > 0 && *minutes <= OFTEN_MINUTES => {
            Some(*minutes)
        }
        Schedule::Daily { days, .. } if days.is_empty() || days.len() >= 7 => Some(OFTEN_MINUTES),
        Schedule::Daily { days, .. } if days.len() >= OFTEN_DAYS => {
            Some(OFTEN_MINUTES * 7 / days.len() as u32)
        }
        _ => None,
    }
}

/// Tasks (not reminders) that are on and run daily or very often, the most often first.
pub fn frequent_tasks(tasks: &[Task]) -> Vec<String> {
    let mut found: Vec<(u32, &Task)> = tasks
        .iter()
        .filter(|t| t.kind == "task" && t.state == "on")
        .filter_map(|t| often(&t.schedule).map(|m| (m, t)))
        .collect();
    found.sort_by_key(|(m, t)| (*m, t.title.clone()));
    found
        .into_iter()
        .take(TOP_TASKS)
        .map(|(_, t)| {
            let when = crate::master::task_when_text(&json!(t.schedule));
            cut(&format!("Task ({when}): {}", t.title), LINE_MAX)
        })
        .collect()
}

/// Reminders that are on and due from the start of today until 24 hours from now, soonest first; later ones are
/// found by name when the user asks.
pub fn near_reminders(tasks: &[Task], now_ms: i64, zone: &TimeZone) -> Vec<String> {
    let Ok(now) = jiff::Timestamp::from_millisecond(now_ms) else {
        return Vec::new();
    };
    let today = now.to_zoned(zone.clone()).date();
    let day_start = today
        .to_zoned(zone.clone())
        .map(|z| z.timestamp().as_millisecond())
        .unwrap_or(now_ms);
    let mut found: Vec<(i64, &Task)> = tasks
        .iter()
        .filter(|t| t.kind == "reminder" && t.state == "on")
        .filter_map(|t| t.next_at.map(|at| (at, t)))
        .filter(|(at, _)| *at >= day_start && *at <= now_ms + DAY_MS)
        .collect();
    found.sort_by_key(|(at, _)| *at);
    found
        .into_iter()
        .take(TOP_REMINDERS)
        .map(|(at, t)| {
            let when = jiff::Timestamp::from_millisecond(at)
                .map(|ts| {
                    let z = ts.to_zoned(zone.clone());
                    let day = if z.date() == today {
                        "today"
                    } else {
                        "tomorrow"
                    };
                    format!("{day} {}", z.strftime("%H:%M"))
                })
                .unwrap_or_default();
            cut(&format!("Reminder {when}: {}", t.title), LINE_MAX)
        })
        .collect()
}

/// The regular things from usage and tasks, worked out in code.
pub fn regular_lines(usage: &[Usage], tasks: &[Task], now_ms: i64, zone: &TimeZone) -> Vec<String> {
    let mut out = top_projects(usage, now_ms / 1000);
    out.extend(frequent_tasks(tasks));
    out.extend(near_reminders(tasks, now_ms, zone));
    out
}

/// Each project's use lately, from its chats and plan runs (Jagnar's own tasks folder left out).
pub fn usage(db: &Db, now_secs: i64) -> Result<Vec<Usage>, String> {
    let since = now_secs - LATELY_SECS;
    let conn = db.conn();
    let mut st = conn
        .prepare(
            "SELECT p.name, p.path, p.last_opened_at,
                (SELECT COUNT(*) FROM sessions s WHERE s.project_id = p.id AND s.updated_at >= ?1),
                (SELECT COUNT(*) FROM plan_runs r WHERE r.project_id = p.id AND r.updated_at >= ?1)
             FROM projects p WHERE p.id <> ?2",
        )
        .map_err(|e| e.to_string())?;
    st.query_map(
        rusqlite::params![since, crate::projects::TASKS_PROJECT],
        |r| {
            let path: String = r.get(1)?;
            Ok(Usage {
                name: r.get(0)?,
                path: crate::projects::display_path(Path::new(&path)),
                opened_at: r.get(2)?,
                chats: r.get(3)?,
                runs: r.get(4)?,
            })
        },
    )
    .map_err(|e| e.to_string())?
    .collect::<Result<Vec<_>, _>>()
    .map_err(|e| e.to_string())
}

/// The tasks' stamp: how many there are and the last change, so a reminder added or done today is seen at once.
fn tasks_stamp(tasks: &[Task]) -> String {
    let last = tasks.iter().map(|t| t.updated_at).max().unwrap_or(0);
    format!("{}:{last}", tasks.len())
}

fn day_of(now_ms: i64, zone: &TimeZone) -> String {
    jiff::Timestamp::from_millisecond(now_ms)
        .map(|t| t.to_zoned(zone.clone()).date().to_string())
        .unwrap_or_default()
}

/// The regular things, worked out once a day (again the same day only when the tasks changed), kept between turns.
pub fn regular(dir: &Path, db: &Db, now_ms: i64, zone: &TimeZone) -> Result<Vec<String>, String> {
    let tasks = crate::tasks::list(db)?;
    let (day, stamp) = (day_of(now_ms, zone), tasks_stamp(&tasks));
    let mut k = read(dir);
    if k.regular.day == day && k.regular.stamp == stamp {
        return Ok(k.regular.lines);
    }
    let lines = regular_lines(&usage(db, now_ms / 1000)?, &tasks, now_ms, zone);
    k.regular = Regular {
        day,
        stamp,
        lines: lines.clone(),
    };
    // Not kept (a full disk, a read-only folder): worked out again next time, the voice still gets them.
    let _ = write(dir, &k);
    Ok(lines)
}

#[cfg(test)]
#[path = "voice_thin_tests.rs"]
mod tests;
