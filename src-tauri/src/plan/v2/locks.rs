//! PLAN-RUNNER-LANES step 6: the per-file lock, the safety net when agents run side by side. A lane takes a file at
//! its first write through the gate and gives it back at the end of its turn or piece. A write to a file another
//! lane holds waits for that turn end, and the agent is told who holds the file and why. A lock whose session is gone
//! (a crashed lane) is cleared. With one lane nothing else holds a file, so nothing waits.

use super::db::Res;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use std::time::{Duration, Instant};

/// Who holds a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub path: String,
    pub lane: i64,
    pub session: String,
    pub why: String,
}

impl Held {
    /// What the waiting agent is told.
    pub fn words(&self) -> String {
        format!(
            "{} is being changed by lane {} ({}); this write waits until that turn ends",
            self.path, self.lane, self.why
        )
    }
}

/// How long a write waits for another lane's turn to end before it is told to go on with other work.
pub const MAX_WAIT: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(500);

/// Takes `path` for the lane; `Err(holder)` when another lane holds it. The same lane taking it again is fine.
pub fn take(
    db: &Db,
    run: &str,
    path: &str,
    lane: i64,
    session: &str,
    why: &str,
) -> Res<Result<(), Held>> {
    let conn = db.conn();
    let held: Option<Held> = conn
        .query_row(
            "SELECT path, lane, session, why FROM v2_locks WHERE run = ?1 AND path = ?2",
            params![run, path],
            |r| {
                Ok(Held {
                    path: r.get(0)?,
                    lane: r.get(1)?,
                    session: r.get(2)?,
                    why: r.get(3)?,
                })
            },
        )
        .optional()?;
    match held {
        Some(h) if h.session != session => Ok(Err(h)),
        Some(_) => Ok(Ok(())),
        None => {
            conn.execute(
                "INSERT INTO v2_locks (run, path, lane, session, why, since) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![run, path, lane, session, why, now()],
            )?;
            Ok(Ok(()))
        }
    }
}

/// Gives back everything a session holds (its turn or piece ended).
pub fn release_session(db: &Db, session: &str) -> Res<usize> {
    db.conn()
        .execute("DELETE FROM v2_locks WHERE session = ?1", params![session])
}

/// Clears the locks whose session is no longer `live` (a crashed lane); returns how many.
pub fn clear_stale(db: &Db, run: &str, live: &dyn Fn(&str) -> bool) -> Res<usize> {
    let sessions: Vec<String> = {
        let conn = db.conn();
        let mut st = conn.prepare("SELECT DISTINCT session FROM v2_locks WHERE run = ?1")?;
        st.query_map(params![run], |r| r.get(0))?
            .collect::<Res<_>>()?
    };
    let mut n = 0;
    for s in sessions.iter().filter(|s| !live(s)) {
        n += release_session(db, s)?;
    }
    Ok(n)
}

/// The files a run's lanes hold now.
pub fn held(db: &Db, run: &str) -> Res<Vec<Held>> {
    let conn = db.conn();
    let mut st = conn.prepare(
        "SELECT path, lane, session, why FROM v2_locks WHERE run = ?1 ORDER BY since, path",
    )?;
    st.query_map(params![run], |r| {
        Ok(Held {
            path: r.get(0)?,
            lane: r.get(1)?,
            session: r.get(2)?,
            why: r.get(3)?,
        })
    })?
    .collect()
}

/// Takes the file, waiting (polling every `poll`, at most `max`) while another live lane holds it. `Err(holder)` when
/// the wait ran out.
#[allow(clippy::too_many_arguments)]
pub fn acquire(
    db: &Db,
    run: &str,
    path: &str,
    lane: i64,
    session: &str,
    why: &str,
    live: &dyn Fn(&str) -> bool,
    poll: Duration,
    max: Duration,
) -> Res<Result<(), Held>> {
    let start = Instant::now();
    loop {
        clear_stale(db, run, live)?;
        match take(db, run, path, lane, session, why)? {
            Ok(()) => return Ok(Ok(())),
            Err(h) => {
                if start.elapsed() >= max {
                    return Ok(Err(h));
                }
            }
        }
        std::thread::sleep(poll);
    }
}

pub(super) fn default_poll() -> Duration {
    POLL
}

#[cfg(test)]
#[path = "locks_tests.rs"]
mod tests;
