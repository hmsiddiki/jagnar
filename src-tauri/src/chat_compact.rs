//! The one-time tidy-up of chat lines kept before the history kept pictures as files (1216552, 2026-12-08): every old
//! line still holding a picture as base64, the whole file an edit was made in, or a tool's answer given twice is made
//! small the way new lines are (`agent::lift_pictures`), and the database is vacuumed once afterwards so its file
//! really shrinks (a Windows database was 651 MB, 333 MB of it such copies; chats show the same as before).
//!
//! Work goes in small batches read on a read-only connection of its own, each written in one short transaction, so
//! loading chats and plans never waits behind it. Progress is kept in `chat-compact.json` in the data folder: a
//! restart carries on where it was, and a finished tidy-up never runs again.

use crate::store::Db;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const STATE_FILE: &str = "chat-compact.json";

/// Lines a batch reads at most.
pub const BATCH: usize = 40;

/// What has been done so far.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The last line (rowid) looked at.
    pub last: i64,
    /// Lines made small.
    pub changed: u64,
    /// Bytes those lines lost.
    pub saved: u64,
    /// Every old line has been looked at.
    pub done: bool,
    /// The database was vacuumed after (or there was nothing to vacuum for).
    pub vacuumed: bool,
}

fn state_path(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE)
}

pub fn state(dir: &Path) -> State {
    std::fs::read_to_string(state_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn keep(dir: &Path, s: &State) -> Result<(), String> {
    let text = serde_json::to_string(s).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{STATE_FILE}.part"));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, state_path(dir)).map_err(|e| e.to_string())
}

/// Lines worth a look: long enough, and holding something `lift_pictures` takes out.
const CANDIDATES: &str = "SELECT rowid, line FROM session_events
     WHERE rowid > ?1 AND length(line) >= 4000
       AND (line LIKE '%\"image\"%' OR line LIKE '%\"originalFile\"%' OR line LIKE '%\"tool_use_result\":[%')
     ORDER BY rowid LIMIT ?2";

/// One batch of the tidy-up. Answers whether more is left (false once every line was looked at). Nothing to do for
/// a database in memory (it has no data folder for pictures).
pub fn step(db: &Db, batch: usize) -> Result<bool, String> {
    let Some(dir) = db.dir() else {
        return Ok(false);
    };
    let mut s = state(&dir);
    if s.done {
        return Ok(false);
    }
    let file = db
        .conn()
        .path()
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .ok_or("the database has no file")?;
    let rows: Vec<(i64, String)> = {
        let read = rusqlite::Connection::open_with_flags(
            &file,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|e| e.to_string())?;
        let mut stmt = read.prepare(CANDIDATES).map_err(|e| e.to_string())?;
        stmt.query_map(rusqlite::params![s.last, batch as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?
    };
    let attachments = dir.join("attachments");
    let small: Vec<(i64, String, usize)> = rows
        .iter()
        .filter_map(|(id, line)| {
            crate::agent::lift_pictures(&attachments, line).map(|s| (*id, s, line.len()))
        })
        .collect();
    if !small.is_empty() {
        let mut conn = db.conn();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for (id, line, was) in &small {
            // Only a line still as it was read (opening its chat may have made it small meanwhile).
            let n = tx
                .execute(
                    "UPDATE session_events SET line = ?1 WHERE rowid = ?2 AND length(line) = ?3",
                    rusqlite::params![line, id, *was as i64],
                )
                .map_err(|e| e.to_string())?;
            if n > 0 {
                s.changed += 1;
                s.saved += (*was - line.len()) as u64;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    match rows.last() {
        Some((id, _)) if rows.len() == batch => s.last = *id,
        _ => {
            s.done = true;
            // Nothing made small: no space to give back.
            s.vacuumed = s.changed == 0;
        }
    }
    keep(&dir, &s)?;
    Ok(!s.done)
}

/// After the tidy-up, the database is vacuumed once so its file shrinks. Only when `quiet` (no window, agent or plan
/// run is using this machine: a vacuum rewrites the whole file and everything waits for it). Answers whether it ran.
pub fn vacuum_if_due(db: &Db, quiet: bool) -> Result<bool, String> {
    let Some(dir) = db.dir() else {
        return Ok(false);
    };
    let mut s = state(&dir);
    if !s.done || s.vacuumed || !quiet {
        return Ok(false);
    }
    db.conn()
        .execute_batch("VACUUM")
        .map_err(|e| e.to_string())?;
    s.vacuumed = true;
    keep(&dir, &s)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn add_line(db: &Db, seq: i64, line: &str) {
        db.conn()
            .execute(
                "INSERT INTO session_events (session_id, seq, line) VALUES ('s1', ?1, ?2)",
                rusqlite::params![seq, line],
            )
            .unwrap();
    }

    fn lines(db: &Db) -> Vec<String> {
        let conn = db.conn();
        let mut stmt = conn
            .prepare("SELECT line FROM session_events ORDER BY seq")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn old_lines_are_made_small_in_batches_and_the_database_is_vacuumed_once_when_quiet() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let db = Db::open(&data.path().join("jagnar.db")).unwrap();
        let p = crate::projects::add(&db, &project.path().to_string_lossy()).unwrap();
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES ('s1', ?1, 'Old', 'claude-code', 'm', 'default', 'ended', 1, 1)",
                [&p.id],
            )
            .unwrap();
        // Kept the old way: a picture as base64 in an agent's tool answer, three times, among plain lines.
        let png = base64_png();
        let picture = |n: usize| {
            json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result",
                "tool_use_id": format!("t{n}"), "content": [{"type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": png}}]}]}})
            .to_string()
        };
        let mut seq = 0;
        for n in 0..3 {
            seq += 1;
            add_line(&db, seq, &picture(n));
            seq += 1;
            add_line(
                &db,
                seq,
                &json!({"type": "assistant", "text": format!("plain {n}")}).to_string(),
            );
        }
        let before: usize = lines(&db).iter().map(String::len).sum();
        // Not quiet, nothing done yet: no vacuum.
        assert!(!vacuum_if_due(&db, true).unwrap());
        // Two lines a batch: two batches with more left, then the last one.
        assert!(step(&db, 2).unwrap());
        let s = state(data.path());
        assert_eq!((s.changed, s.done), (2, false));
        assert!(!step(&db, 2).unwrap());
        let s = state(data.path());
        assert_eq!((s.changed, s.done, s.vacuumed), (3, true, false));
        let after = lines(&db);
        assert!(after.iter().map(String::len).sum::<usize>() + s.saved as usize == before);
        // The pictures are files now and the lines name them; plain lines are as they were.
        assert!(after.iter().all(|l| !l.contains("base64")));
        assert_eq!(after.iter().filter(|l| l.contains("\"file\"")).count(), 3);
        assert!(after[1].contains("plain 0"));
        let files = std::fs::read_dir(data.path().join("attachments"))
            .unwrap()
            .count();
        assert_eq!(files, 1, "the same picture is kept once");
        // Done: further steps do nothing; the vacuum waits for a quiet moment, then runs once.
        assert!(!step(&db, 2).unwrap());
        assert!(!vacuum_if_due(&db, false).unwrap());
        assert!(vacuum_if_due(&db, true).unwrap());
        assert!(!vacuum_if_due(&db, true).unwrap());
        assert!(state(data.path()).vacuumed);
    }

    #[test]
    fn a_database_with_nothing_to_tidy_is_done_at_once_and_never_vacuumed() {
        let data = tempfile::tempdir().unwrap();
        let db = Db::open(&data.path().join("jagnar.db")).unwrap();
        assert!(!step(&db, BATCH).unwrap());
        let s = state(data.path());
        assert!(s.done && s.vacuumed && s.changed == 0);
        assert!(!vacuum_if_due(&db, true).unwrap());
        // In memory: nothing to do.
        let mem = Db::open_in_memory().unwrap();
        assert!(!step(&mem, BATCH).unwrap());
    }

    /// On a copy of a real database (JAGNAR_COMPACT_DB=<copy>/jagnar.db, the copy's folder takes the pictures):
    /// every line stays, stays JSON and names as many pictures as before; prints times and sizes.
    #[test]
    #[ignore]
    fn tidy_a_real_copy() {
        let Ok(path) = std::env::var("JAGNAR_COMPACT_DB") else {
            return;
        };
        let size = || std::fs::metadata(&path).unwrap().len() / 1_048_576;
        let db = Db::open(Path::new(&path)).unwrap();
        let count = |db: &Db| -> (i64, i64) {
            db.conn()
                .query_row(
                    "SELECT COUNT(*), SUM((length(line) - length(replace(line, '\"type\":\"image\"', ''))) / 14)
                     FROM session_events",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        let before = count(&db);
        // Pictures in an MCP tool's answer given twice (left out on purpose: the message itself shows them).
        let twice: i64 = db
            .conn()
            .query_row(
                "SELECT COALESCE(SUM((length(json_extract(line, '$.tool_use_result'))
                    - length(replace(json_extract(line, '$.tool_use_result'), '\"type\":\"image\"', ''))) / 14), 0)
                 FROM session_events WHERE length(line) >= 4000 AND json_type(line, '$.tool_use_result') = 'array'
                   AND json_type(line, '$.message.content') = 'array'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // The longest any other call waits for the shared connection while the tidy-up runs.
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waits = {
            let (db, stop) = (db.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut most = std::time::Duration::ZERO;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let t = std::time::Instant::now();
                    let _: i64 = db.conn().query_row("SELECT 1", [], |r| r.get(0)).unwrap();
                    most = most.max(t.elapsed());
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                most
            })
        };
        println!(
            "before: {} MB, {} lines, {} pictures",
            size(),
            before.0,
            before.1
        );
        let start = std::time::Instant::now();
        let (mut batches, mut slowest) = (0, std::time::Duration::ZERO);
        loop {
            let t = std::time::Instant::now();
            let more = step(&db, BATCH).unwrap();
            slowest = slowest.max(t.elapsed());
            batches += 1;
            if !more {
                break;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let waited = waits.join().unwrap();
        let s = state(db.dir().unwrap().as_path());
        println!(
            "tidy-up: {batches} batches in {:?}, slowest {:?}, longest wait for others {waited:?}; {} lines made small, {} MB saved",
            start.elapsed(),
            slowest,
            s.changed,
            s.saved / 1_048_576
        );
        let t = std::time::Instant::now();
        assert!(vacuum_if_due(&db, true).unwrap());
        println!("vacuum: {:?}, now {} MB", t.elapsed(), size());
        assert_eq!(
            count(&db),
            (before.0, before.1 - twice),
            "same lines, same pictures (less the copies)"
        );
        let bad: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM session_events WHERE json_valid(line) = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(bad, 0);
    }

    /// A small real PNG, base64 (lift_pictures stores what decodes).
    fn base64_png() -> String {
        use base64::Engine;
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend(std::iter::repeat_n(7u8, 6000));
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }
}
