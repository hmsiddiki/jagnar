//! The chat handover, run by the master (PLAN-RUNNER-V2 step 59; 24s before it lived in the window). A chat whose
//! context has grown past the limit goes on in a new session: the agent at work finishes the edit in hand and answers
//! with a handover note, a new session starts from the note, the owner's own words and an index of the old chat (step 9
//! of PLAN-JUDGE-CHAT), and the last request; the two are linked and the old one is closed. Each stage is kept in
//! `chat_handovers`, so a master restart in the middle goes on from where it was, and every message sent to the chat
//! meanwhile, from any app, is held there and reaches the new session in order.

use crate::agent::{self, Session};
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How the request for a note starts (the apps show it as a line, not as the user's words).
pub const HANDOVER_MARK: &str = "(Jagnar: chat handover.";
/// How the new session's first message starts (shown as the "New session" line with the note).
pub const RESUME_MARK: &str = "(Jagnar: this chat goes on from an earlier session.";
/// The first line of the agent's note.
pub const NOTE_HEAD: &str = "Handover note";
/// "Not now" holds the offer back until the context has grown by this much again.
pub const OFFER_AGAIN_AFTER: u64 = 50_000;
/// The chat handover limit when the setting names none.
pub const LIMIT_DEFAULT: u64 = 150_000;
/// The prompts the handover itself writes are sent `via` this name: they are never held.
pub const VIA: &str = "handover";
/// An agent that does not answer the request within this time is stopped; its last words stand in for the note.
static WAIT_SECS: AtomicU64 = AtomicU64::new(180);

/// What the handover asks of the agents (the master's `Agents`; a fake in tests).
pub trait Hub: Clone + Send + Sync + 'static {
    /// Sends `prompt` into session `id` (a new session of `like`'s chat when None), as `like` was last run.
    fn write(
        &self,
        db: &Db,
        id: Option<&str>,
        prompt: &str,
        like: &Session,
        via: &str,
    ) -> Result<Session, String>;
    /// Ends the session's agent process.
    fn stop(&self, id: &str);
    /// Records that `id` goes on from `from` and closes `from` (step 58).
    fn link(&self, db: &Db, id: &str, from: &str) -> Result<(), String>;
    /// Tells the chat's watchers (every app) where its handover is.
    fn tell(&self, id: &str, handover: Value);
    /// Whether a plan run works in the session (the runner hands its sessions over itself).
    fn in_run(&self, id: &str) -> bool;
}

/// The chat handover setting (Settings, Chat handover), as the apps read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub when: String,
    pub limit: u64,
}

pub fn setting(db: &Db) -> Setting {
    let all = crate::settings::get_all(db).unwrap_or_default();
    let h = all.get("chatHandover").cloned().unwrap_or(Value::Null);
    let when = match h["when"].as_str() {
        Some(w @ ("auto" | "off")) => w.to_string(),
        _ => "ask".to_string(),
    };
    let limit = h["limit"]
        .as_f64()
        .filter(|l| l.is_finite())
        .map(|l| l.round().clamp(0.0, 1_000_000.0) as u64)
        .unwrap_or(LIMIT_DEFAULT);
    Setting { when, limit }
}

/// Whether the chat should offer (or start) a handover now.
pub fn due(context: u64, setting: &Setting, chat_off: bool, not_now_at: u64) -> bool {
    if setting.when == "off" || chat_off || setting.limit == 0 || context < setting.limit {
        return false;
    }
    not_now_at == 0 || context >= not_now_at + OFFER_AGAIN_AFTER
}

fn tokens_k(n: u64) -> String {
    format!("{}k", (n as f64 / 1000.0).round() as u64)
}

/// What the agent is told: finish the edit in hand, then answer with a note a new session can work from. The note
/// stays short: the user's own words and an index of every turn (with its files) go to the new session by themselves.
pub fn request(context: u64) -> String {
    format!(
        "{HANDOVER_MARK} This session's context is now about {} tokens; a new session takes the chat over so the \
         work stays focused and the cost stays down. Finish the edit you are making so no file is left half-written \
         or broken; do not start anything new. Then answer with a handover note only, starting with the line \
         \"{NOTE_HEAD}\", that a new session can work from without guessing: the goal; what is done and checked; \
         what is left, in order; anything half-way; decisions and their reasons; traps in the code you learned. Keep \
         it short: the new session also gets the user's own words word for word and an index of every turn with the \
         files it changed, so do not repeat those. Nothing else after the note.)",
        tokens_k(context)
    )
}

/// The request for a note: with the setting "Project index for chats" on, a short one that points into the index.
pub fn request_for(db: &Db, context: u64) -> String {
    if crate::project_index::enabled(db) {
        crate::project_index::request_text(&tokens_k(context), HANDOVER_MARK, NOTE_HEAD)
    } else {
        request(context)
    }
}

const NEXT_START: &str = "\n\nThe user's new message, which says what comes next:\n\n";
const NEXT_END: &str = "\n\nUse the note as your memory of the earlier session.";
/// How the owner's own words start in a resume message (the apps cut the shown note there).
pub const OWNER_WORDS_HEAD: &str = crate::chat_index::LIFTED_HEAD;

/// Step 9 (PLAN-JUDGE-CHAT): whether the new session of `s`'s chat can read the old turns: Claude Code with Jagnar's
/// own tools on (Settings, Agents) gets the `chat_turns` tool; Jagnar's own agent and sessions without the tools do not.
pub fn turns_readable(db: &Db, s: &Session) -> bool {
    if s.agent != "claude-code" {
        return false;
    }
    let all = crate::settings::get_all(db).unwrap_or_default();
    all.get("agents")
        .and_then(|a| a.get("claude-code"))
        .and_then(|a| a.get("indexTools"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// What the new session gets of the old chat besides the note: the owner's own words word for word, then the index of
/// the turns and one line on reading a turn. Built from session `from` (turns count across its whole chain). Without
/// the read tool the index still goes (the files of each turn), and the session is told the turns cannot be read.
/// Empty for a chat with no turns of the owner's.
pub fn background(db: &Db, from: &str, readable: bool) -> String {
    let ix = crate::chat_index::index_of(db, from);
    if ix.turns == 0 {
        return String::new();
    }
    let how = if readable {
        format!(
            "Read any turn in full with the {} tool (from, to: turn numbers; up to {} turns a call) when the note, \
             these words or this index do not settle something: a cut paste, an older turn, what was done in it.",
            crate::chat_index::READ_TOOL,
            crate::chat_index::READ_TURNS
        )
    } else {
        "The earlier turns themselves cannot be read from this session: the note, these words and this index are all \
         there is of the earlier chat; ask the user when something they need is not here."
            .to_string()
    };
    format!("{}\n\n{}\n\n{how}", ix.lifted.trim(), ix.index.trim())
}

/// The new session's first message: the note, the owner's own words and the index (`background`), the last request,
/// and how to go on. With the user's new message (a reopened starred chat, or messages held while the note was written
/// for one) it is answered in this same turn.
pub fn resume_prompt(
    note: &str,
    background: &str,
    last_request: &str,
    was: u64,
    next: &str,
) -> String {
    let mut head = format!(
        "{RESUME_MARK} It handed over at about {} tokens of context.)\n\n{}",
        tokens_k(was),
        note.trim()
    );
    if !background.trim().is_empty() {
        head.push_str("\n\n");
        head.push_str(background.trim());
    }
    if !next.trim().is_empty() {
        return format!(
            "{head}{NEXT_START}{}{NEXT_END} Check what it calls done only where this message needs it, and do only \
             what this message asks.",
            next.trim()
        );
    }
    let last = if last_request.trim().is_empty() {
        String::new()
    } else {
        format!(
            "The user's last request in that session:\n\n{}\n\n",
            last_request.trim()
        )
    };
    format!(
        "{head}\n\n{last}Read the files the note names and check that what it calls done really is (fix it if not). \
         Then go on with what is left; do not redo what is done and correct. If nothing is left, say so briefly and \
         wait for the user."
    )
}

/// The texts the agent wrote in `lines` (its whole messages, in order).
fn assistant_texts(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for l in lines {
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        if v["type"] != "assistant" {
            continue;
        }
        for c in v["message"]["content"].as_array().into_iter().flatten() {
            if c["type"] == "text"
                && let Some(t) = c["text"].as_str()
                && !t.trim().is_empty()
            {
                out.push(t.to_string());
            }
        }
    }
    out
}

/// The user's own words in a line (not Jagnar's handover lines), when it is one.
fn user_text(line: &str) -> Option<String> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    let t = v["text"].as_str().filter(|_| v["type"] == "jagnar_user")?;
    (!t.starts_with(HANDOVER_MARK) && !t.starts_with(RESUME_MARK)).then(|| t.to_string())
}

/// The user's own words in a session line, when it is one (not Jagnar's handover request or resume message).
pub fn owner_words(line: &str) -> Option<String> {
    user_text(line)
}

/// The note the agent wrote after the request (from its "Handover note" line when there is one). Without one (it did
/// not answer, or was stopped), the end of the conversation before the request stands in for it.
/// Whether the agent's words in `after` hold its handover note.
fn has_note(after: &[String]) -> bool {
    assistant_texts(after).iter().any(|t| t.contains(NOTE_HEAD))
}

pub fn note_from(after: &[String], before: &[String]) -> String {
    let all = assistant_texts(after).join("\n\n");
    let note = match all.rfind(NOTE_HEAD) {
        Some(at) => all[at..].trim().to_string(),
        None => all.trim().to_string(),
    };
    if note.chars().count() >= 40 {
        return note;
    }
    let mut parts = vec!["# The end of the earlier session".to_string()];
    for l in before {
        if let Some(t) = user_text(l) {
            parts.push(format!("**User:** {t}"));
        } else {
            parts.extend(assistant_texts(std::slice::from_ref(l)));
        }
    }
    let text = parts.join("\n\n");
    let n = text.chars().count();
    text.chars().skip(n.saturating_sub(6000)).collect()
}

/// The user's last request before the handover request.
pub fn last_request(before: &[String]) -> String {
    before
        .iter()
        .rev()
        .find_map(|l| user_text(l))
        .unwrap_or_default()
}

/// A message held for the new session, with the app that sent it (window, phone, cli; empty when none said).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Held {
    pub text: String,
    pub via: String,
}

impl<'de> serde::Deserialize<'de> for Held {
    /// Rows from before the app was kept hold plain texts.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Kept {
            Text(String),
            Full {
                text: String,
                #[serde(default)]
                via: String,
            },
        }
        Ok(match Kept::deserialize(d)? {
            Kept::Text(text) => Held {
                text,
                via: String::new(),
            },
            Kept::Full { text, via } => Held { text, via },
        })
    }
}

/// A handover under way.
#[derive(Clone, Debug, PartialEq)]
pub struct Handover {
    pub from_id: String,
    /// asking (the request is with the old session), starting (note in hand), linking (new session started),
    /// sending (held messages go to the new session), noted (a starred chat's note, kept for the owner).
    pub stage: String,
    pub was: u64,
    /// The old session's line count when the request was written: its note is after it.
    pub request_at: i64,
    pub note_only: bool,
    pub note: String,
    /// The user's last request before the handover (for the new session's first message).
    pub request: String,
    pub held: Vec<Held>,
    pub to_id: Option<String>,
    pub started_at: i64,
}

const COLS: &str =
    "from_id, stage, was, request_at, note_only, note, held, to_id, started_at, request";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Handover> {
    let held: String = r.get(6)?;
    Ok(Handover {
        from_id: r.get(0)?,
        stage: r.get(1)?,
        was: r.get::<_, i64>(2)?.max(0) as u64,
        request_at: r.get(3)?,
        note_only: r.get::<_, i64>(4)? != 0,
        note: r.get(5)?,
        held: serde_json::from_str(&held).unwrap_or_default(),
        to_id: r.get(7)?,
        started_at: r.get(8)?,
        request: r.get(9)?,
    })
}

/// The handover of session `from`, if one is under way.
pub fn get(db: &Db, from: &str) -> Option<Handover> {
    db.conn()
        .query_row(
            &format!("SELECT {COLS} FROM chat_handovers WHERE from_id = ?1"),
            [from],
            from_row,
        )
        .optional()
        .ok()
        .flatten()
}

/// The handover a message for session `id` meets: the one handing it over, or the one sending held messages to it.
pub fn of_chat(db: &Db, id: &str) -> Option<Handover> {
    db.conn()
        .query_row(
            &format!(
                "SELECT {COLS} FROM chat_handovers WHERE stage != 'noted'
                  AND (from_id = ?1 OR (to_id = ?1 AND stage = 'sending')) LIMIT 1"
            ),
            [id],
            from_row,
        )
        .optional()
        .ok()
        .flatten()
}

/// What the apps are told about a handover (in the chat's watch answer and as it moves on).
pub fn shown(h: &Handover) -> Value {
    json!({"from": h.from_id, "stage": h.stage, "held": h.held.iter().map(|m| &m.text).collect::<Vec<_>>(), "to": h.to_id, "noteOnly": h.note_only,
           "note": if h.stage == "noted" { json!(h.note) } else { Value::Null }})
}

fn set_held(db: &Db, from: &str, held: &[Held]) {
    let _ = db.conn().execute(
        "UPDATE chat_handovers SET held = ?2 WHERE from_id = ?1",
        params![from, json!(held).to_string()],
    );
}

/// A message for session `id` while its chat hands over: kept for the new session with the app sending it (true), or
/// not held (false).
pub fn hold(db: &Db, id: &str, prompt: &str) -> bool {
    let Some(mut h) = of_chat(db, id) else {
        return false;
    };
    h.held.push(Held {
        text: prompt.to_string(),
        via: agent::current_via(),
    });
    set_held(db, &h.from_id, &h.held);
    true
}

/// The lines of session `id` from line `from` on (to `to`, when given).
fn lines(db: &Db, id: &str, from: i64, to: Option<i64>) -> Vec<String> {
    let conn = db.conn();
    let Ok(mut q) = conn.prepare(
        "SELECT line FROM session_events WHERE session_id = ?1 AND seq >= ?2 AND seq < ?3 ORDER BY seq",
    ) else {
        return Vec::new();
    };
    q.query_map(params![id, from, to.unwrap_or(i64::MAX)], |r| {
        r.get::<_, String>(0)
    })
    .map(|rows| rows.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

fn line_count(db: &Db, id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COALESCE(MAX(seq) + 1, 0) FROM session_events WHERE session_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap_or(0)
}

/// The session's context size now: what its last model call read.
pub fn context(db: &Db, id: &str) -> u64 {
    let from = (line_count(db, id) - 400).max(0);
    crate::plan::guidance::context_size(&lines(db, id, from, None))
}

/// The size at which the owner said "Not now" (0: never).
pub fn not_now_at(db: &Db, id: &str) -> u64 {
    db.conn()
        .query_row(
            "SELECT at FROM chat_not_now WHERE session_id = ?1",
            [id],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n.max(0) as u64)
        .unwrap_or(0)
}

/// "Not now" (or the size a session that just took a chat over starts at): no offer until it has grown more.
pub fn not_now(db: &Db, id: &str, at: u64) {
    let _ = db.conn().execute(
        "INSERT INTO chat_not_now (session_id, at) VALUES (?1, ?2)
         ON CONFLICT(session_id) DO UPDATE SET at = excluded.at",
        params![id, at as i64],
    );
}

/// Whether the session is a plan step's that a run is working in now: the runner hands those over itself, and the
/// chat waits for the run's judge and checks before any handover of its own.
fn in_a_run(db: &Db, id: &str) -> bool {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM v2_attempts WHERE session_id = ?1 AND ended_at IS NULL",
            [id],
            |r| r.get::<_, i64>(0),
        )
        .is_ok_and(|n| n > 0)
}

/// Hands session `from`'s chat over: asks it for its note now. `note_only`: a starred chat reopened, whose note is
/// kept for the owner to read unless a message comes first.
pub fn begin<H: Hub>(hub: &H, db: &Db, from: &str, note_only: bool) -> Result<(), String> {
    begin_waiting(hub, db, from, note_only, WAIT_SECS.load(Ordering::Relaxed))
}

fn begin_waiting<H: Hub>(
    hub: &H,
    db: &Db,
    from: &str,
    note_only: bool,
    wait_secs: u64,
) -> Result<(), String> {
    let s = agent::get(db, from)?;
    if agent::newest(db, from) != from {
        return Err("This chat already goes on in a newer session.".into());
    }
    if get(db, from).is_some() {
        return Err("This chat is handing over already.".into());
    }
    let was = context(db, from);
    let request_at = line_count(db, from);
    let started_at = now();
    db.conn()
        .execute(
            "INSERT INTO chat_handovers (from_id, stage, was, request_at, note_only, note, held, to_id, started_at,
              request) VALUES (?1, 'asking', ?2, ?3, ?4, '', '[]', NULL, ?5, '')",
            params![from, was as i64, request_at, note_only as i64, started_at],
        )
        .map_err(|e| e.to_string())?;
    if let Err(e) = hub.write(db, Some(from), &request_for(db, was), &s, VIA) {
        let _ = db
            .conn()
            .execute("DELETE FROM chat_handovers WHERE from_id = ?1", [from]);
        return Err(e);
    }
    told(hub, db, from);
    // No answer in time: the agent is stopped and the end of the conversation stands in for its note.
    let wait = Duration::from_secs(wait_secs);
    let (hub, db, from) = (hub.clone(), db.clone(), from.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        if get(&db, &from).is_some_and(|h| h.stage == "asking" && h.started_at == started_at) {
            hub.stop(&from);
            finish(&hub, &db, &from);
        }
    });
    Ok(())
}

fn told<H: Hub>(hub: &H, db: &Db, from: &str) {
    let h = get(db, from);
    let v = h.as_ref().map(shown).unwrap_or(Value::Null);
    hub.tell(from, v.clone());
    if let Some(to) = h.and_then(|h| h.to_id) {
        hub.tell(&to, v);
    }
}

/// The old session answered the request (or did not in time): the note is taken and the chat goes on.
pub fn finish<H: Hub>(hub: &H, db: &Db, from: &str) {
    let Some(h) = get(db, from).filter(|h| h.stage == "asking") else {
        return;
    };
    let after = lines(db, from, h.request_at, None);
    let before_from = (h.request_at - 400).max(0);
    let before = lines(db, from, before_from, Some(h.request_at));
    let mut note = note_from(&after, &before);
    if crate::project_index::enabled(db) {
        note = crate::project_index::compact_note(&note);
    }
    let request = if h.note_only {
        String::new()
    } else {
        last_request(&lines(db, from, 0, Some(h.request_at)))
    };
    // Only the first to get here goes on (the turn's end and the timer may meet).
    let moved = db
        .conn()
        .execute(
            "UPDATE chat_handovers SET stage = 'starting', note = ?2, request = ?3
              WHERE from_id = ?1 AND stage = 'asking'",
            params![from, note, request],
        )
        .unwrap_or(0);
    if moved > 0 {
        set_mid_turn(from, false);
        go_on(hub, db, from);
    }
}

/// Takes the handover on from its stage (after the note, and after a restart).
pub fn go_on<H: Hub>(hub: &H, db: &Db, from: &str) {
    let Ok(old) = agent::get(db, from) else {
        let _ = db
            .conn()
            .execute("DELETE FROM chat_handovers WHERE from_id = ?1", [from]);
        return;
    };
    loop {
        let Some(h) = get(db, from) else { return };
        match h.stage.as_str() {
            "starting" => {
                let held = h.held.clone();
                // A reopened starred chat with nothing sent yet: the note is kept for the owner to read and edit.
                if h.note_only && held.is_empty() {
                    set_stage(db, from, "noted", None);
                    let _ = db.conn().execute(
                        "UPDATE chat_handovers SET held = '[]' WHERE from_id = ?1",
                        [from],
                    );
                    told(hub, db, from);
                    return;
                }
                // A reopened chat: the owner's messages go with the note, answered in the first turn.
                let next = if h.note_only {
                    held.iter()
                        .map(|m| m.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                } else {
                    String::new()
                };
                let background = background(db, from, turns_readable(db, &old));
                let prompt = resume_prompt(&h.note, &background, &h.request, h.was, &next);
                // With the owner's messages in it, it is sent as their app sent them.
                let via = match held.first() {
                    Some(m) if h.note_only && !m.via.is_empty() => m.via.as_str(),
                    _ => VIA,
                };
                match hub.write(db, None, &prompt, &old, via) {
                    Ok(new) => {
                        let rest = if h.note_only { Vec::new() } else { held };
                        set_held(db, from, &rest);
                        set_stage(db, from, "linking", Some(&new.id));
                    }
                    Err(e) => {
                        // The chat stays as it was; what was held goes to the old session after all.
                        let _ = db
                            .conn()
                            .execute("DELETE FROM chat_handovers WHERE from_id = ?1", [from]);
                        hub.tell(
                            from,
                            json!({"from": from, "stage": "failed", "error": format!("The new session did not start; the chat stays as it was. {e}")}),
                        );
                        for m in held {
                            let _ = hub.write(db, Some(from), &m.text, &old, &m.via);
                        }
                        return;
                    }
                }
            }
            "linking" => {
                let Some(to) = h.to_id.clone() else {
                    set_stage(db, from, "starting", None);
                    continue;
                };
                if agent::get(db, &to).is_ok_and(|s| s.continues_from.as_deref() != Some(from)) {
                    let _ = hub.link(db, &to, from);
                }
                let _ = agent::rename(db, &to, &old.title);
                let _ = agent::set_handover_off(db, &to, old.handover_off);
                set_stage(db, from, "sending", Some(&to));
            }
            "sending" => {
                let Some(to) = h.to_id.clone() else { return };
                let Some(first) = h.held.first().cloned() else {
                    let _ = db
                        .conn()
                        .execute("DELETE FROM chat_handovers WHERE from_id = ?1", [from]);
                    hub.tell(from, Value::Null);
                    hub.tell(&to, Value::Null);
                    return;
                };
                // Taken off the list first: a restart never sends one twice.
                set_held(db, from, &h.held[1..]);
                if let Ok(new) = agent::get(db, &to) {
                    let _ = hub.write(db, Some(&to), &first.text, &new, &first.via);
                }
                continue;
            }
            _ => return,
        }
        told(hub, db, from);
    }
}

fn set_stage(db: &Db, from: &str, stage: &str, to: Option<&str>) {
    let _ = db.conn().execute(
        "UPDATE chat_handovers SET stage = ?2, to_id = COALESCE(?3, to_id) WHERE from_id = ?1",
        params![from, stage, to],
    );
}

/// A turn of session `id` ended: the note it wrote is taken, or a handover is offered or started when it is due.
pub fn turn_ended<H: Hub>(hub: &H, db: &Db, id: &str) {
    if let Some(h) = get(db, id).filter(|h| h.stage == "asking") {
        // Asked in the middle of a turn: that turn's end may come before the agent read the request.
        if mid_turn(id) && !has_note(&lines(db, id, h.request_at, None)) {
            return;
        }
        finish(hub, db, id);
        return;
    }
    let Ok(s) = agent::get(db, id) else { return };
    if of_chat(db, id).is_some()
        || agent::newest(db, id) != id
        || hub.in_run(id)
        || in_a_run(db, id)
    {
        return;
    }
    let size = context(db, id);
    // A session that just took a chat over counts from its first size (its own start and the note).
    if s.continues_from.is_some() && not_now_at(db, id) == 0 {
        not_now(db, id, size.max(1));
        return;
    }
    let set = setting(db);
    if !due(size, &set, s.handover_off, not_now_at(db, id)) {
        return;
    }
    if set.when == "auto" {
        let _ = begin(hub, db, id, false);
    } else {
        hub.tell(id, json!({"from": id, "stage": "offer", "context": size}));
    }
}

/// Sessions whose handover request went in while their turn was still going (`grew`): the turn's own end is not the
/// note's, so only the note (or the timer) finishes them.
static MID_TURN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// How long an agent asked in the middle of its work has to finish the edit in hand and write its note: longer than at
/// a turn's end (10 minutes for the usual 3).
fn mid_turn_wait_secs() -> u64 {
    WAIT_SECS.load(Ordering::Relaxed).saturating_mul(10) / 3
}

fn mid_turn(id: &str) -> bool {
    MID_TURN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|m| m == id)
}

fn set_mid_turn(id: &str, on: bool) {
    let mut m = MID_TURN.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|x| x != id);
    if on {
        m.push(id.to_string());
    }
}

/// A model call of session `id` read `line`'s context while its turn still goes on. One long turn (an agent working
/// by itself for an hour) never reaches `turn_ended`, so with the setting on Auto the handover starts here, as a plan
/// step's does: the agent is asked for its note in the middle of its work.
pub fn grew<H: Hub>(hub: &H, db: &Db, id: &str, line: &str) {
    let size = crate::plan::guidance::context_size(&[line.to_string()]);
    if size == 0 {
        return;
    }
    // A session that took a chat over counts from its first model call (its note and the request). Taken before the
    // limit is looked at: marked only once past the limit, a first long turn counted from there and the handover came
    // 50k late (2026-12-19: asked at 250k with the limit at 200k).
    let first = not_now_at(db, id) == 0;
    if first && agent::get(db, id).is_ok_and(|s| s.continues_from.is_some()) {
        not_now(db, id, size.max(1));
        return;
    }
    let set = setting(db);
    if set.when != "auto" || set.limit == 0 || size < set.limit {
        return;
    }
    if get(db, id).is_some() || of_chat(db, id).is_some() {
        return;
    }
    let Ok(s) = agent::get(db, id) else { return };
    if agent::newest(db, id) != id || hub.in_run(id) || in_a_run(db, id) {
        return;
    }
    if !due(size, &set, s.handover_off, not_now_at(db, id)) {
        return;
    }
    set_mid_turn(id, true);
    // Two model calls can meet here: only the one whose handover is not under way forgets the mark.
    if begin_waiting(hub, db, id, false, mid_turn_wait_secs()).is_err() && get(db, id).is_none() {
        set_mid_turn(id, false);
    }
}

/// What an app opening session `id`'s chat is told: the handover under way (or its kept note), or an offer when one
/// is due and the setting asks first; None when there is nothing to show.
pub fn state<H: Hub>(hub: &H, db: &Db, id: &str) -> Option<Value> {
    if let Some(h) = of_chat(db, id).or_else(|| get(db, id)) {
        return Some(shown(&h));
    }
    let s = agent::get(db, id).ok()?;
    if agent::newest(db, id) != id || hub.in_run(id) || in_a_run(db, id) {
        return None;
    }
    let size = context(db, id);
    let set = setting(db);
    (set.when == "ask" && due(size, &set, s.handover_off, not_now_at(db, id)))
        .then(|| json!({"from": id, "stage": "offer", "context": size}))
}

/// After a restart: every handover goes on from the stage it was at (no agent process outlived the master).
pub fn resume_all<H: Hub>(hub: &H, db: &Db) {
    let ids: Vec<(String, String)> = {
        let conn = db.conn();
        let Ok(mut q) = conn.prepare("SELECT from_id, stage FROM chat_handovers") else {
            return;
        };
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    };
    for (from, stage) in ids {
        match stage.as_str() {
            "asking" => finish(hub, db, &from),
            "noted" => {}
            _ => go_on(hub, db, &from),
        }
    }
}

/// A reopened starred chat's kept note goes on in a new session with the owner's message (or is dropped: None).
pub fn take_note<H: Hub>(
    hub: &H,
    db: &Db,
    from: &str,
    note: Option<&str>,
    message: &str,
) -> Result<(), String> {
    get(db, from)
        .filter(|h| h.stage == "noted")
        .ok_or("No kept note for this chat.")?;
    match note {
        None => {
            let _ = db
                .conn()
                .execute("DELETE FROM chat_handovers WHERE from_id = ?1", [from]);
            hub.tell(from, Value::Null);
        }
        Some(n) => {
            let held = vec![Held {
                text: message.to_string(),
                via: agent::current_via(),
            }];
            let _ = db.conn().execute(
                "UPDATE chat_handovers SET stage = 'starting', note = ?2, held = ?3 WHERE from_id = ?1",
                params![from, n, json!(held).to_string()],
            );
            go_on(hub, db, from);
        }
    }
    Ok(())
}

impl Hub for agent::Agents {
    fn write(
        &self,
        db: &Db,
        id: Option<&str>,
        prompt: &str,
        like: &Session,
        via: &str,
    ) -> Result<Session, String> {
        let project = crate::projects::get(db, &like.project_id)?;
        let o = self.opts_of(db, &like.id, &like.agent);
        agent::as_handover(via, || {
            self.start(
                db,
                &project,
                id,
                prompt,
                &like.model,
                &like.mode,
                o.base_url.as_deref(),
                o.effort.as_deref(),
                false,
                o.index_tools,
                o.browser_tools,
                None,
                &[],
                &like.agent,
                o.setup.as_deref(),
                None,
                None,
                None,
            )
        })
    }
    fn stop(&self, id: &str) {
        agent::Agents::stop(self, id);
    }
    fn link(&self, db: &Db, id: &str, from: &str) -> Result<(), String> {
        agent::Agents::link(self, db, id, from)
    }
    fn tell(&self, id: &str, handover: Value) {
        self.tell_watchers(id, &agent::AgentEvent::Handover { handover });
    }
    fn in_run(&self, id: &str) -> bool {
        self.ruled(id)
    }
}

#[cfg(test)]
#[path = "chat_handover_tests.rs"]
mod tests;

#[cfg(test)]
pub fn set_wait_secs(s: u64) {
    WAIT_SECS.store(s, Ordering::Relaxed);
}
