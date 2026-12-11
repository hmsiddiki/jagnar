//! A chat (or a helper session it started) whose turn ended on the agent's usage limit waits for the reset and goes
//! on by itself, as a plan run does (`plan::limits` reads the notice and the reset time). The wait is kept in the
//! master's database, so it survives a closed window or a restart; the owner's own message, or "Cancel the wait",
//! ends it; each wait fires once (the row is taken before the message is sent).

use crate::agent::{self, Session};
use crate::plan::limits::{limit_notice, limit_reset_at};
use crate::store::Db;
use rusqlite::params;
use serde_json::{Value, json};

/// The continuation sent at the reset.
pub const GO_ON: &str = "Your usage limit has reset. Go on where you stopped.";
/// The prompt is sent `via` this name.
pub const VIA: &str = "limit-wait";
/// How often the master looks for waits that are due.
const TICK_SECS: u64 = 15;

/// What the wait needs of the agents (the master's `Agents`; a fake in tests).
pub trait Hub: crate::chat_handover::Hub {
    /// Shows a line in the chat to every app that watches it.
    fn show(&self, id: &str, line: &str);
}

impl Hub for agent::Agents {
    fn show(&self, id: &str, line: &str) {
        self.tell_watchers(id, &agent::AgentEvent::Line { line: line.into() });
    }
}

/// The usage-limit notice that ended the chat's last turn, and when it resets (milliseconds). None when the last turn
/// did not end on one, or the owner has written since.
pub fn ended_on_limit(lines: &[String], now_ms: i64) -> Option<(String, i64)> {
    let now = jiff::Timestamp::from_millisecond(now_ms).ok()?;
    for l in lines.iter().rev() {
        let kind = serde_json::from_str::<Value>(l)
            .ok()
            .and_then(|m| m["type"].as_str().map(str::to_string))
            .unwrap_or_default();
        match kind.as_str() {
            "jagnar_user" => return None,
            "result" => {
                let notice = limit_notice(l)?;
                let at = limit_reset_at(&notice, now)?;
                return Some((notice, at));
            }
            _ => {}
        }
    }
    None
}

/// The line stored in the chat while it waits (`until` in milliseconds).
pub fn wait_line(until: i64, notice: &str) -> String {
    json!({"type": "jagnar_limit_wait", "until": until, "notice": notice}).to_string()
}

/// The line stored when the wait is over (it fired, or was cancelled).
pub fn end_line(why: &str) -> String {
    json!({"type": "jagnar_limit_wait_end", "why": why}).to_string()
}

/// The wait of a session, when it has one: when it goes on (milliseconds).
pub fn waiting_until(db: &Db, id: &str) -> Option<i64> {
    db.conn()
        .query_row(
            "SELECT resume_at FROM chat_limit_waits WHERE session_id = ?1",
            [id],
            |r| r.get(0),
        )
        .ok()
}

/// Takes the wait away; true when there was one (so only one caller ever acts on it).
fn take(db: &Db, id: &str) -> bool {
    db.conn()
        .execute("DELETE FROM chat_limit_waits WHERE session_id = ?1", [id])
        .is_ok_and(|n| n > 0)
}

/// A turn of session `id` ended: when it ended on the usage limit, the chat waits for the reset. Plan runs wait on
/// their own, so their sessions are left alone.
pub fn turn_ended<H: Hub>(hub: &H, db: &Db, id: &str, now_ms: i64) {
    if hub.in_run(id) || agent::newest(db, id) != id {
        return;
    }
    let Ok(lines) = agent::session_events(db, id) else {
        return;
    };
    let tail: Vec<String> = lines.iter().rev().take(12).rev().cloned().collect();
    let Some((notice, at)) = ended_on_limit(&tail, now_ms) else {
        return;
    };
    if waiting_until(db, id) == Some(at) {
        return;
    }
    let _ = db.conn().execute(
        "INSERT OR REPLACE INTO chat_limit_waits (session_id, resume_at, notice) VALUES (?1, ?2, ?3)",
        params![id, at, notice],
    );
    let line = wait_line(at, &notice);
    agent::append_event(db, id, &line);
    hub.show(id, &line);
}

/// The owner ended the wait (their own message, or "Cancel the wait"). True when there was one.
pub fn cancel<H: Hub>(hub: &H, db: &Db, id: &str, why: &str) -> bool {
    if !take(db, id) {
        return false;
    }
    let line = end_line(why);
    agent::append_event(db, id, &line);
    hub.show(id, &line);
    true
}

/// Sends "go on" to every session whose reset has passed. Each wait is taken first, so it fires once.
pub fn run_due<H: Hub>(hub: &H, db: &Db, now_ms: i64) -> usize {
    let due: Vec<String> = {
        let conn = db.conn();
        let Ok(mut q) =
            conn.prepare("SELECT session_id FROM chat_limit_waits WHERE resume_at <= ?1")
        else {
            return 0;
        };
        q.query_map([now_ms], |r| r.get(0))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    };
    let mut sent = 0;
    for id in due {
        if !take(db, &id) {
            continue;
        }
        let Ok(s): Result<Session, _> = agent::get(db, &id) else {
            continue;
        };
        // A session working again (the owner's message went in) needs nothing.
        if matches!(s.status.as_str(), "running" | "waiting") {
            continue;
        }
        let line = end_line("reset");
        agent::append_event(db, &id, &line);
        hub.show(&id, &line);
        if hub.write(db, Some(&id), GO_ON, &s, VIA).is_ok() {
            sent += 1;
        }
    }
    sent
}

/// The master's clock for the waits: after a restart the rows are still there, so overdue ones go on at once.
pub fn start<H: Hub>(hub: &H, db: &Db) {
    let (hub, db) = (hub.clone(), db.clone());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(TICK_SECS));
            run_due(&hub, &db, crate::store::now() * 1000);
        }
    });
}

#[cfg(test)]
#[path = "chat_limit_wait_tests.rs"]
mod tests;
