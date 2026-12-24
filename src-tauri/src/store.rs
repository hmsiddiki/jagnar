//! Local data in SQLite: projects, agent sessions and their events.

use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// The database; clones share one connection.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    /// A number that is the same for every clone of this database handle (and no other database).
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&conn)?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    #[cfg(test)]
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&conn)?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// The data folder the database file is in (none for a database in memory).
    pub fn dir(&self) -> Option<std::path::PathBuf> {
        let conn = self.conn();
        let file = conn.path().filter(|p| !p.is_empty())?;
        Path::new(file).parent().map(Path::to_path_buf)
    }

    /// The connection when no one else holds it (a check that may be skipped rather than wait).
    pub fn try_conn(&self) -> Option<MutexGuard<'_, Connection>> {
        self.0.try_lock().ok()
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves the data intact; keep using it.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE projects (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 path TEXT NOT NULL UNIQUE,
                 kind TEXT NOT NULL,
                 tags TEXT NOT NULL,
                 settings TEXT NOT NULL,
                 added_at INTEGER NOT NULL,
                 last_opened_at INTEGER NOT NULL
             );
             CREATE TABLE sessions (
                 id TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                 title TEXT NOT NULL,
                 agent TEXT NOT NULL,
                 model TEXT NOT NULL,
                 mode TEXT NOT NULL,
                 status TEXT NOT NULL,
                 agent_session_id TEXT,
                 input_tokens INTEGER NOT NULL DEFAULT 0,
                 output_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                 cost_usd REAL NOT NULL DEFAULT 0,
                 duration_ms INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX sessions_by_project ON sessions(project_id, updated_at);
             CREATE TABLE session_events (
                 session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                 seq INTEGER NOT NULL,
                 line TEXT NOT NULL,
                 PRIMARY KEY (session_id, seq)
             );
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
    }
    if version < 2 {
        // Plan runs (Milestone 9): the run's record is kept as JSON written by the interface.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE plan_runs (
                 id TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                 file TEXT NOT NULL,
                 status TEXT NOT NULL,
                 data TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX plan_runs_by_project ON plan_runs(project_id, updated_at);
             PRAGMA user_version = 2;
             COMMIT;",
        )?;
    }
    if version < 3 {
        // The user's memory (Milestone 17): separate entries, kept with a deleted mark for merging copies later.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE memory (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 scope TEXT NOT NULL DEFAULT '',
                 title TEXT NOT NULL,
                 body TEXT NOT NULL DEFAULT '',
                 tags TEXT NOT NULL DEFAULT '',
                 status TEXT NOT NULL DEFAULT 'active',
                 source TEXT NOT NULL DEFAULT 'user',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 deleted INTEGER NOT NULL DEFAULT 0,
                 uses INTEGER NOT NULL DEFAULT 0,
                 last_used INTEGER
             );
             CREATE INDEX memory_by_scope ON memory(scope, deleted);
             PRAGMA user_version = 3;
             COMMIT;",
        )?;
    }
    if version < 4 {
        // The chat's timeline (24n): when each line arrived (seconds; 0 for lines from before).
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE session_events ADD COLUMN at INTEGER NOT NULL DEFAULT 0;
             PRAGMA user_version = 4;
             COMMIT;",
        )?;
    }
    if version < 5 {
        // Chat handover (24s): a session that goes on from an earlier one names it; a chat can turn handover off.
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE sessions ADD COLUMN continues_from TEXT;
             ALTER TABLE sessions ADD COLUMN handover_off INTEGER NOT NULL DEFAULT 0;
             PRAGMA user_version = 5;
             COMMIT;",
        )?;
    }
    if version < 6 {
        // Bookmarks (24s part 2): a starred chat sits in the Saved group and is not deleted while starred.
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE sessions ADD COLUMN saved INTEGER NOT NULL DEFAULT 0;
             PRAGMA user_version = 6;
             COMMIT;",
        )?;
    }
    if version < 7 {
        // Plan logins were stored in plain inside step requests: mask the copies already kept.
        let rows: Vec<(String, i64, String)> = conn
            .prepare("SELECT session_id, seq, line FROM session_events WHERE line LIKE ?1")?
            .query_map([format!("%{}%", crate::agent::PRIVATE_HEAD)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        conn.execute_batch("BEGIN;")?;
        for (session, seq, line) in rows {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let Some(text) = v["text"].as_str() else {
                continue;
            };
            let masked = crate::agent::mask_private(text);
            if masked != text {
                v["text"] = serde_json::Value::String(masked);
                conn.execute(
                    "UPDATE session_events SET line = ?1 WHERE session_id = ?2 AND seq = ?3",
                    rusqlite::params![v.to_string(), session, seq],
                )?;
            }
        }
        conn.execute_batch("PRAGMA user_version = 7; COMMIT;")?;
    }
    if version < 8 {
        // The Inbox (24u part 4): one list for every window, the runner and later the phone; questions carry their form.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE inbox (
                 id TEXT PRIMARY KEY,
                 at INTEGER NOT NULL,
                 type TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 title TEXT NOT NULL,
                 text TEXT NOT NULL DEFAULT '',
                 read INTEGER NOT NULL DEFAULT 0,
                 key TEXT,
                 open TEXT,
                 form TEXT,
                 source TEXT,
                 status TEXT NOT NULL DEFAULT 'open',
                 answer TEXT,
                 answered_by TEXT,
                 answered_at INTEGER
             );
             CREATE INDEX inbox_by_key ON inbox(key);
             CREATE INDEX inbox_by_at ON inbox(at);
             PRAGMA user_version = 8;
             COMMIT;",
        )?;
    }
    if version < 9 {
        // What a plan keeps between runs (24z R2a), once in the window's localStorage: the decider's model picks, the
        // plan state (holds, answers, closings, decisions, extra checks), the plan's notes and its run settings. In the
        // core, so a run going on without the window reads and writes the same. No reference to projects: a master's
        // projects are not in this computer's list, and their window copy is kept here as localStorage kept it.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE plan_data (
                 project_id TEXT NOT NULL,
                 file TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 value TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (project_id, file, kind)
             );
             PRAGMA user_version = 9;
             COMMIT;",
        )?;
    }
    if version < 10 {
        // A machine's settings (24z3 Part A3), once only in the window's localStorage: one JSON value per top-level
        // key, so the window showing this machine (here or over a connection) reads and changes this machine's own.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             PRAGMA user_version = 10;
             COMMIT;",
        )?;
    }
    if version < 11 {
        // The memory's parts (24z3 D8): About me ("me") and Tools and models ("tools") are account memory and travel
        // through the memory disk; This project ("project") never leaves the machine. Entries for every project become
        // About me, the ones for a project This project.
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE memory ADD COLUMN part TEXT NOT NULL DEFAULT '';
             UPDATE memory SET part = CASE WHEN scope = '' THEN 'me' ELSE 'project' END;
             PRAGMA user_version = 11;
             COMMIT;",
        )?;
    }
    if version < 12 {
        // Unsaved editor text of a machine hidden by the switcher (24z3 Part B2): kept on the machine the file belongs
        // to and given back when the window shows that machine again. One row per project and file; an agent's own
        // configuration file is kept with an empty project and its tab key as the path, its details in meta.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE drafts (
                 project_id TEXT NOT NULL,
                 path TEXT NOT NULL,
                 text TEXT NOT NULL,
                 hash TEXT NOT NULL,
                 meta TEXT NOT NULL DEFAULT '',
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (project_id, path)
             );
             PRAGMA user_version = 12;
             COMMIT;",
        )?;
    }
    if version < 13 {
        // A machine's own server list (migration M3a), once only in the window's localStorage: one row per server it
        // connects to, in the order shown. Pairing keys stay in the machine's secret store. `flags` notes one-time
        // moves, so the window's old list is moved in only once.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE servers (
                 id TEXT PRIMARY KEY,
                 position INTEGER NOT NULL,
                 value TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE flags (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             PRAGMA user_version = 13;
             COMMIT;",
        )?;
    }
    if version < 14 {
        // Tasks and reminders (T1, T2): each belongs to this machine and is run by its master; task_runs is a task's
        // history (the newest runs kept).
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE tasks (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 title TEXT NOT NULL,
                 project_id TEXT,
                 jobs TEXT NOT NULL,
                 schedule TEXT NOT NULL,
                 missed TEXT NOT NULL,
                 tell TEXT NOT NULL,
                 state TEXT NOT NULL,
                 next_at INTEGER,
                 last_at INTEGER,
                 last_ok INTEGER,
                 last_text TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX tasks_due ON tasks (state, next_at);
             CREATE TABLE task_runs (
                 id TEXT PRIMARY KEY,
                 task_id TEXT NOT NULL,
                 started_at INTEGER NOT NULL,
                 ended_at INTEGER,
                 ok INTEGER,
                 late INTEGER NOT NULL,
                 by TEXT NOT NULL,
                 report TEXT NOT NULL
             );
             CREATE INDEX task_runs_task ON task_runs (task_id, started_at);
             PRAGMA user_version = 14;
             COMMIT;",
        )?;
    }
    if version < 15 {
        // The places index (places.rs): folders and files this machine's looks have touched; this machine only.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE places (
                 path TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 uses INTEGER NOT NULL,
                 seen_at INTEGER NOT NULL
             );
             PRAGMA user_version = 15;
             COMMIT;",
        )?;
    }
    if version < 16 {
        // Runner v2 (docs/RUNNER-V2.md): the plan lives here and its Markdown file is only a view. No reference to
        // projects, as plan_data: a master's projects are not in this computer's list.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE v2_plans (
                 id INTEGER PRIMARY KEY,
                 project_id TEXT NOT NULL,
                 file TEXT NOT NULL,
                 title TEXT NOT NULL,
                 brief TEXT NOT NULL,
                 status TEXT NOT NULL,
                 md_hash TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 UNIQUE (project_id, file)
             );
             CREATE TABLE v2_steps (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 number TEXT NOT NULL,
                 title TEXT NOT NULL,
                 section TEXT NOT NULL,
                 note TEXT NOT NULL,
                 status TEXT NOT NULL,
                 goal TEXT NOT NULL,
                 requirements TEXT NOT NULL,
                 design TEXT NOT NULL,
                 details TEXT NOT NULL,
                 model TEXT NOT NULL,
                 needs TEXT NOT NULL,
                 parent_id INTEGER REFERENCES v2_steps(id) ON DELETE CASCADE,
                 ord INTEGER NOT NULL,
                 done_note TEXT NOT NULL,
                 archived INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL,
                 UNIQUE (plan_id, number)
             );
             CREATE TABLE v2_text (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 ord INTEGER NOT NULL,
                 kind TEXT NOT NULL,
                 level INTEGER NOT NULL,
                 text TEXT NOT NULL
             );
             CREATE TABLE v2_checks (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE CASCADE,
                 kind TEXT NOT NULL,
                 spec TEXT NOT NULL,
                 last_ok INTEGER,
                 last_output TEXT NOT NULL DEFAULT '',
                 last_run_at INTEGER
             );
             CREATE TABLE v2_grants (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE CASCADE,
                 target_kind TEXT NOT NULL,
                 target TEXT NOT NULL,
                 action TEXT NOT NULL,
                 granted_by TEXT NOT NULL,
                 why TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE v2_runs (
                 id TEXT PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 status TEXT NOT NULL,
                 started_at INTEGER NOT NULL,
                 ended_at INTEGER
             );
             CREATE TABLE v2_blockers (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE CASCADE,
                 kind TEXT NOT NULL,
                 need TEXT NOT NULL,
                 tried TEXT NOT NULL,
                 answers TEXT NOT NULL,
                 status TEXT NOT NULL,
                 resolution TEXT NOT NULL DEFAULT '',
                 inbox_id TEXT,
                 created_at INTEGER NOT NULL,
                 resolved_at INTEGER
             );
             CREATE TABLE v2_handovers (
                 id INTEGER PRIMARY KEY,
                 step_id INTEGER NOT NULL REFERENCES v2_steps(id) ON DELETE CASCADE,
                 session_id TEXT NOT NULL,
                 body TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE v2_facts (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE SET NULL,
                 kind TEXT NOT NULL,
                 text TEXT NOT NULL,
                 for_step TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE v2_timeline (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 run_id TEXT,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE SET NULL,
                 at INTEGER NOT NULL,
                 actor TEXT NOT NULL,
                 event TEXT NOT NULL,
                 reason TEXT NOT NULL,
                 data TEXT NOT NULL
             );
             CREATE INDEX v2_timeline_plan ON v2_timeline (plan_id, id);
             CREATE TABLE v2_attempts (
                 id INTEGER PRIMARY KEY,
                 step_id INTEGER NOT NULL REFERENCES v2_steps(id) ON DELETE CASCADE,
                 run_id TEXT NOT NULL,
                 try_no INTEGER NOT NULL,
                 model TEXT NOT NULL,
                 session_id TEXT NOT NULL,
                 approach TEXT NOT NULL,
                 fingerprint TEXT NOT NULL DEFAULT '',
                 checks_before INTEGER NOT NULL,
                 checks_after INTEGER,
                 cost REAL NOT NULL DEFAULT 0,
                 started_at INTEGER NOT NULL,
                 ended_at INTEGER,
                 outcome TEXT NOT NULL DEFAULT ''
             );
             PRAGMA user_version = 16;
             COMMIT;",
        )?;
    }
    if version < 17 {
        // Runner v2 clean start (plan/v2/baseline.rs): what the project's tests and static checks showed before
        // step 1 of a run, per test or per issue, so a later step is blamed only for what it broke.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE v2_clean_start (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 run_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 command TEXT NOT NULL,
                 exit_ok INTEGER NOT NULL,
                 ran INTEGER,
                 failed INTEGER,
                 items TEXT NOT NULL,
                 tail TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE INDEX v2_clean_start_run ON v2_clean_start (run_id);
             PRAGMA user_version = 17;
             COMMIT;",
        )?;
    }
    if version < 18 {
        // Runner v2 plan changes (plan/v2/change.rs): a change proposed (the doctor's split, a wrong check) waits as a
        // row until the owner confirms it; only then is the plan changed.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE v2_changes (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE CASCADE,
                 run_id TEXT,
                 proposed_by TEXT NOT NULL,
                 why TEXT NOT NULL,
                 card TEXT NOT NULL,
                 body TEXT NOT NULL,
                 status TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 decided_at INTEGER
             );
             CREATE INDEX v2_changes_plan ON v2_changes (plan_id, status);
             PRAGMA user_version = 18;
             COMMIT;",
        )?;
    }
    if version < 19 {
        // Runner v2 typed blockers (plan/v2/blockers.rs): what each kind needs (a grant's target, a decision's options,
        // a proposal), the resolution card that waits for the owner's confirm, who raised it and in which run.
        conn.execute_batch(
            "BEGIN;
             ALTER TABLE v2_blockers ADD COLUMN detail TEXT NOT NULL DEFAULT '{}';
             ALTER TABLE v2_blockers ADD COLUMN pending TEXT NOT NULL DEFAULT '';
             ALTER TABLE v2_blockers ADD COLUMN raised_by TEXT NOT NULL DEFAULT 'agent';
             ALTER TABLE v2_blockers ADD COLUMN run_id TEXT;
             PRAGMA user_version = 19;
             COMMIT;",
        )?;
    }
    if version < 20 {
        // Runner v2 brief interview (plan/v2/interview.rs): the open design branches, what the project answered, the
        // owner's answers and the brief parts agreed so far, until the owner has agreed the whole brief.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE v2_interviews (
                 plan_id INTEGER PRIMARY KEY REFERENCES v2_plans(id) ON DELETE CASCADE,
                 request TEXT NOT NULL,
                 state TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             PRAGMA user_version = 20;
             COMMIT;",
        )?;
    }
    if version < 21 {
        // Runner v2 start form (plan/v2/startform.rs): what the check before the run proposes (grants, logins, secret
        // names, checks) and the owner's one answer to each, signed once; a secret's value is never kept here.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE v2_start_forms (
                 plan_id INTEGER PRIMARY KEY REFERENCES v2_plans(id) ON DELETE CASCADE,
                 status TEXT NOT NULL,
                 proposed_at INTEGER NOT NULL,
                 signed_at INTEGER
             );
             CREATE TABLE v2_start_items (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER REFERENCES v2_steps(id) ON DELETE CASCADE,
                 kind TEXT NOT NULL,
                 body TEXT NOT NULL,
                 why TEXT NOT NULL,
                 source TEXT NOT NULL,
                 answer TEXT NOT NULL DEFAULT '',
                 answered_at INTEGER
             );
             CREATE INDEX v2_start_items_plan ON v2_start_items (plan_id);
             PRAGMA user_version = 21;
             COMMIT;",
        )?;
    }
    if version < 22 {
        // The app's old name in Inbox lines written before the rename ("Qanuvi learned something new"): the app only
        // ever shows its own name.
        conn.execute_batch(
            "BEGIN;
             UPDATE inbox SET title = replace(title, 'Qanuvi', 'Jagnar'), text = replace(text, 'Qanuvi', 'Jagnar')
                 WHERE title LIKE '%Qanuvi%' OR text LIKE '%Qanuvi%';
             PRAGMA user_version = 22;
             COMMIT;",
        )?;
    }
    if version < 23 {
        // Remembered owner decisions (PLAN-RUNNER-V2 step 36): a grant may hold for the whole project, may be a "no"
        // (the question is not asked again and the act is refused), and may be taken back by the owner's words.
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('v2_grants') WHERE name = 'said_no'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let cols = if has {
            ""
        } else {
            "ALTER TABLE v2_grants ADD COLUMN scope TEXT NOT NULL DEFAULT '';
             ALTER TABLE v2_grants ADD COLUMN said_no INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE v2_grants ADD COLUMN words TEXT NOT NULL DEFAULT '';
             ALTER TABLE v2_grants ADD COLUMN revoked_at INTEGER;
             ALTER TABLE v2_grants ADD COLUMN revoked_words TEXT NOT NULL DEFAULT '';"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {cols}
             PRAGMA user_version = 23;
             COMMIT;"
        ))?;
    }
    if version < 24 {
        // The plan's judge (PLAN-RUNNER-V2 step 47): its standing record and its full log, kept as long as the plan.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS v2_judge (
                 plan_id INTEGER PRIMARY KEY REFERENCES v2_plans(id) ON DELETE CASCADE,
                 session_id TEXT NOT NULL DEFAULT '',
                 model TEXT NOT NULL DEFAULT '',
                 cases TEXT NOT NULL DEFAULT '[]',
                 session_cost REAL NOT NULL DEFAULT 0,
                 understanding TEXT NOT NULL DEFAULT '',
                 ways TEXT NOT NULL DEFAULT '',
                 told_upto INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS v2_judge_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 at INTEGER NOT NULL,
                 run_id TEXT,
                 step_id INTEGER,
                 kind TEXT NOT NULL,
                 text TEXT NOT NULL,
                 verdict TEXT NOT NULL DEFAULT '',
                 data TEXT NOT NULL DEFAULT '{}',
                 by TEXT NOT NULL DEFAULT '',
                 cost REAL NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS v2_judge_log_plan ON v2_judge_log(plan_id, id);
             PRAGMA user_version = 24;
             COMMIT;",
        )?;
    }
    if version < 25 {
        // How the owner decides, learned across a project's plans (PLAN-RUNNER-V2 step 51): one row per decision by
        // meaning, with the plans it was made in; `learned_upto` is the last owner entry of a judge's log learned from.
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('v2_judge') WHERE name = 'learned_upto'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let col = if has {
            ""
        } else {
            "ALTER TABLE v2_judge ADD COLUMN learned_upto INTEGER NOT NULL DEFAULT 0;"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {col}
             CREATE TABLE IF NOT EXISTS v2_owner_ways (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 project_id TEXT NOT NULL,
                 topic TEXT NOT NULL,
                 decision TEXT NOT NULL,
                 plans TEXT NOT NULL DEFAULT '[]',
                 status TEXT NOT NULL DEFAULT 'counting',
                 memory_id TEXT NOT NULL DEFAULT '',
                 updated_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS v2_owner_ways_project ON v2_owner_ways(project_id);
             PRAGMA user_version = 25;
             COMMIT;"
        ))?;
    }
    if version < 26 {
        // The chat handover runs in the master (PLAN-RUNNER-V2 step 59): each one under way with its stage, note and
        // the messages held for the new session; and the size at which the owner said "Not now", per session.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS chat_handovers (
                 from_id TEXT PRIMARY KEY,
                 stage TEXT NOT NULL,
                 was INTEGER NOT NULL DEFAULT 0,
                 request_at INTEGER NOT NULL DEFAULT 0,
                 note_only INTEGER NOT NULL DEFAULT 0,
                 note TEXT NOT NULL DEFAULT '',
                 request TEXT NOT NULL DEFAULT '',
                 held TEXT NOT NULL DEFAULT '[]',
                 to_id TEXT,
                 started_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS chat_not_now (
                 session_id TEXT PRIMARY KEY,
                 at INTEGER NOT NULL
             );
             PRAGMA user_version = 26;
             COMMIT;",
        )?;
    }
    if version < 27 {
        // What each runner v2 turn used (PLAN-RUNNER-LANES step 1): its tokens, the agent's working seconds, and the
        // context size a fresh session started with. Older rows keep 0.
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('v2_attempts') WHERE name = 'start_tokens'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let cols = if has {
            ""
        } else {
            "ALTER TABLE v2_attempts ADD COLUMN input_tokens INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE v2_attempts ADD COLUMN output_tokens INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE v2_attempts ADD COLUMN cache_read_tokens INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE v2_attempts ADD COLUMN seconds REAL NOT NULL DEFAULT 0;
             ALTER TABLE v2_attempts ADD COLUMN start_tokens INTEGER NOT NULL DEFAULT 0;"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {cols}
             PRAGMA user_version = 27;
             COMMIT;"
        ))?;
    }
    if version < 28 {
        // One index per runner v2 plan (PLAN-RUNNER-LANES step 3): the code map of the folders its steps touch, the
        // files each step touched, the interfaces finished steps added and the piece reports, as JSON.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS v2_index (
                 plan_id INTEGER PRIMARY KEY REFERENCES v2_plans(id) ON DELETE CASCADE,
                 body TEXT NOT NULL DEFAULT '{}',
                 updated_at INTEGER NOT NULL DEFAULT 0
             );
             PRAGMA user_version = 28;
             COMMIT;",
        )?;
    }
    if version < 29 {
        // The pieces a step agent splits a big step into (PLAN-RUNNER-LANES step 4): each with its files, the pieces it
        // needs, its run mode, a suggested model, its state and its report.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS v2_pieces (
                 id INTEGER PRIMARY KEY,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 step_id INTEGER NOT NULL REFERENCES v2_steps(id) ON DELETE CASCADE,
                 number INTEGER NOT NULL,
                 title TEXT NOT NULL DEFAULT '',
                 files TEXT NOT NULL DEFAULT '[]',
                 needs TEXT NOT NULL DEFAULT '[]',
                 mode TEXT NOT NULL DEFAULT 'in_order',
                 model TEXT NOT NULL DEFAULT '',
                 state TEXT NOT NULL DEFAULT 'planned',
                 report TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL DEFAULT 0,
                 UNIQUE(step_id, number)
             );
             CREATE INDEX IF NOT EXISTS v2_pieces_plan ON v2_pieces(plan_id);
             PRAGMA user_version = 29;
             COMMIT;",
        )?;
    }
    if version < 30 {
        // A runner v2 turn of a step's piece (PLAN-RUNNER-LANES step 5) is kept with its step, marked with the piece's
        // number; the step's own turns keep 0.
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('v2_attempts') WHERE name = 'piece'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let col = if has {
            ""
        } else {
            "ALTER TABLE v2_attempts ADD COLUMN piece INTEGER NOT NULL DEFAULT 0;"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {col}
             PRAGMA user_version = 30;
             COMMIT;"
        ))?;
    }
    if version < 31 {
        // The project index for normal chats (PLAN-RUNNER-LANES step 5a): one JSON body per project folder.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS project_index (
                 root TEXT PRIMARY KEY,
                 body TEXT NOT NULL DEFAULT '{}',
                 updated_at INTEGER NOT NULL DEFAULT 0
             );
             PRAGMA user_version = 31;
             COMMIT;",
        )?;
    }
    if version < 32 {
        // The per-file lock of the runner lanes (PLAN-RUNNER-LANES step 6).
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS v2_locks (
                 run TEXT NOT NULL,
                 path TEXT NOT NULL,
                 lane INTEGER NOT NULL DEFAULT 0,
                 session TEXT NOT NULL DEFAULT '',
                 why TEXT NOT NULL DEFAULT '',
                 since INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (run, path)
             );
             PRAGMA user_version = 32;
             COMMIT;",
        )?;
    }
    if version < 33 {
        // The last log entry the judge's index covers (PLAN-RUNNER-LANES step 9).
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('v2_judge') WHERE name = 'index_upto'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let col = if has {
            ""
        } else {
            "ALTER TABLE v2_judge ADD COLUMN index_upto INTEGER NOT NULL DEFAULT 0;"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {col}
             PRAGMA user_version = 33;
             COMMIT;"
        ))?;
    }
    if version < 34 {
        // What the judge's and the reviewers' turns used, per step (PLAN-RUNNER-LANES step 11b), and the judge session's
        // token totals so far (a turn's use is the difference).
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('v2_judge') WHERE name = 'session_use'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let col = if has {
            ""
        } else {
            "ALTER TABLE v2_judge ADD COLUMN session_use TEXT NOT NULL DEFAULT '';"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {col}
             CREATE TABLE IF NOT EXISTS v2_audit_use (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 plan_id INTEGER NOT NULL,
                 run_id TEXT NOT NULL,
                 step_id INTEGER,
                 kind TEXT NOT NULL,
                 input_tokens INTEGER NOT NULL DEFAULT 0,
                 output_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                 seconds REAL NOT NULL DEFAULT 0,
                 cost REAL NOT NULL DEFAULT 0,
                 at INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS v2_audit_use_run ON v2_audit_use(run_id);
             PRAGMA user_version = 34;
             COMMIT;"
        ))?;
    }
    if version < 35 {
        // A chat that ended on the agent's usage limit waits for the reset and goes on by itself.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS chat_limit_waits (
                 session_id TEXT PRIMARY KEY,
                 resume_at INTEGER NOT NULL,
                 notice TEXT NOT NULL DEFAULT ''
             );
             PRAGMA user_version = 35;
             COMMIT;",
        )?;
    }
    if version < 36 {
        repair_prose_checks(conn)?;
        conn.execute_batch("PRAGMA user_version = 36;")?;
    }
    if version < 37 {
        // The owner's structured choice for an owner step, made in the start form: leave_open / skip / do_it, with what
        // is ready for him once a left-open step has finished its prep.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS v2_owner_steps (
                 step_id INTEGER PRIMARY KEY REFERENCES v2_steps(id) ON DELETE CASCADE,
                 plan_id INTEGER NOT NULL REFERENCES v2_plans(id) ON DELETE CASCADE,
                 mode TEXT NOT NULL,
                 ready TEXT NOT NULL DEFAULT '',
                 chosen_at INTEGER NOT NULL DEFAULT 0
             );
             PRAGMA user_version = 37;
             COMMIT;",
        )?;
    }
    if version < 38 {
        // The slim meter (PLAN-SLIM step 9): per session and step, what the session's lines show beyond the tokens the
        // turns already keep: cache writes, a fresh session and its start-up size, index tool calls, whole-file reads,
        // reads answered with an outline, and compressed results fetched back. `upto` is how far its lines were read.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS v2_meter (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 plan_id INTEGER NOT NULL,
                 run_id TEXT NOT NULL,
                 step_id INTEGER,
                 session_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 upto INTEGER NOT NULL DEFAULT 0,
                 fresh INTEGER NOT NULL DEFAULT 0,
                 start_tokens INTEGER NOT NULL DEFAULT 0,
                 cache_write INTEGER NOT NULL DEFAULT 0,
                 index_calls INTEGER NOT NULL DEFAULT 0,
                 whole_reads INTEGER NOT NULL DEFAULT 0,
                 outlined INTEGER NOT NULL DEFAULT 0,
                 fetched_back INTEGER NOT NULL DEFAULT 0,
                 at INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS v2_meter_run ON v2_meter(run_id);
             CREATE INDEX IF NOT EXISTS v2_meter_session ON v2_meter(session_id);
             PRAGMA user_version = 38;
             COMMIT;",
        )?;
    }
    if version < 39 {
        // A plan run's read-only session (judge, reviewer, planner) stays marked after its run turn: the owner's words in
        // it later never end in a plan-approval card (dirova 2026-12-17). Earlier runner sessions are marked by title.
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name = 'run_reader'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let col = if has {
            ""
        } else {
            "ALTER TABLE sessions ADD COLUMN run_reader INTEGER NOT NULL DEFAULT 0;"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {col}
             UPDATE sessions SET run_reader = 1 WHERE mode = 'plan' AND title LIKE 'Runner:%';
             PRAGMA user_version = 39;
             COMMIT;"
        ))?;
    }
    if version < 40 {
        // A project the voice studied (PLAN-VOICE-HANDS 24): its summary per project folder, kept between talks with
        // the exact sources it was made from (file stamps, notes' and decisions' last-changed times) as JSON.
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS voice_studies (
                 root TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL DEFAULT '',
                 summary TEXT NOT NULL DEFAULT '',
                 sources TEXT NOT NULL DEFAULT '[]',
                 made_at INTEGER NOT NULL DEFAULT 0
             );
             PRAGMA user_version = 40;
             COMMIT;",
        )?;
    }
    if version < 41 {
        // Where a task or reminder came from: "voice" when the voice added it, "" for the rest and for old ones
        // (PLAN-VOICE-HANDS 29, owner 2026-12-22).
        let has: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name = 'from_where'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)?;
        let col = if has {
            ""
        } else {
            "ALTER TABLE tasks ADD COLUMN from_where TEXT NOT NULL DEFAULT '';"
        };
        conn.execute_batch(&format!(
            "BEGIN;
             {col}
             PRAGMA user_version = 41;
             COMMIT;"
        ))?;
    }
    if version < 42 {
        // What was searched and read on the web (PLAN-SEARCH 4).
        conn.execute_batch(&format!(
            "BEGIN; {} PRAGMA user_version = 42; COMMIT;",
            crate::web_store::TABLES
        ))?;
    }
    Ok(())
}

/// One-time repair (bank b8 on 0.1.92): a check imported from a prose line had taken its first backticked span
/// (`/login`, `false`, a folder) as a command, and the step could never pass. A command or tests check of a step
/// that is not done, whose stored command is that first span and whose words now read as `words`, goes back to
/// words. A check somebody edited (its command is no longer the first span) is left alone.
fn repair_prose_checks(conn: &Connection) -> rusqlite::Result<()> {
    let has: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'v2_checks'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)?;
    if !has {
        return Ok(());
    }
    let rows: Vec<(i64, String)> = conn
        .prepare(
            "SELECT c.id, c.spec FROM v2_checks c LEFT JOIN v2_steps s ON s.id = c.step_id
             WHERE c.kind IN ('command', 'tests') AND (c.step_id IS NULL OR s.status <> 'done')",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let first_span = regex::Regex::new(r"`([^`\n]+)`").unwrap();
    for (id, spec) in rows {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&spec) else {
            continue;
        };
        let (Some(text), Some(command)) = (v["text"].as_str(), v["command"].as_str()) else {
            continue;
        };
        if first_span
            .captures(text)
            .map(|c| c[1].trim().to_string())
            .as_deref()
            != Some(command)
        {
            continue;
        }
        let (kind, now_spec) = crate::plan::v2::import::check_from_words(text);
        if kind == "words" {
            conn.execute(
                "UPDATE v2_checks SET kind = 'words', spec = ?1, last_ok = NULL, last_output = '' WHERE id = ?2",
                rusqlite::params![now_spec.to_string(), id],
            )?;
        }
    }
    Ok(())
}

/// Seconds since 1970, used for all timestamps.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_a_new_database_and_is_safe_to_run_again() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 42);
        migrate(&conn).unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('projects','sessions','session_events')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 3);
    }

    #[test]
    fn an_old_attempts_table_keeps_its_rows_and_gets_the_usage_columns() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        // The table as it was before version 27, with a row in it.
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             ALTER TABLE v2_attempts DROP COLUMN input_tokens;
             ALTER TABLE v2_attempts DROP COLUMN output_tokens;
             ALTER TABLE v2_attempts DROP COLUMN cache_read_tokens;
             ALTER TABLE v2_attempts DROP COLUMN seconds;
             ALTER TABLE v2_attempts DROP COLUMN start_tokens;
             ALTER TABLE v2_attempts DROP COLUMN piece;
             INSERT INTO v2_attempts (id, step_id, run_id, try_no, model, session_id, approach, checks_before, cost,
                                      started_at, outcome)
                 VALUES (7, 3, 'run1', 1, 'm', 's1', 'first way', 0, 0.42, 100, 'done');
             PRAGMA user_version = 26;",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 42);
        let row: (String, f64, String, i64, i64, i64, f64, i64) = conn
            .query_row(
                "SELECT approach, cost, outcome, input_tokens, output_tokens, cache_read_tokens, seconds, start_tokens
                 FROM v2_attempts WHERE id = 7",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            ("first way".into(), 0.42, "done".into(), 0, 0, 0, 0.0, 0)
        );
        // Lanes plan step 5: an old row is the step's own turn (piece 0).
        let piece: i64 = conn
            .query_row("SELECT piece FROM v2_attempts WHERE id = 7", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(piece, 0);
        // Safe to run again.
        conn.execute_batch("PRAGMA user_version = 26;").unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn inbox_lines_from_before_the_rename_show_the_apps_own_name() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute_batch(
            "INSERT INTO inbox (id, at, type, kind, title, text)
                 VALUES ('k1', 1, 'info', 'knowledge', 'Qanuvi learned something new (knowledge 2)', 'Qanuvi knows now.');
             INSERT INTO inbox (id, at, type, kind, title, text) VALUES ('k2', 2, 'info', 'run', 'see qanuvi.com', '');
             PRAGMA user_version = 21;",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT title, text FROM inbox ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "Jagnar learned something new (knowledge 2)".to_string(),
                    "Jagnar knows now.".to_string()
                ),
                ("see qanuvi.com".to_string(), String::new()),
            ]
        );
    }

    #[test]
    fn prose_checks_read_as_commands_go_back_to_words() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let t1 = "tests with pages on and off for the `/login` answers";
        let t2 = "`php run.php` passes, `/login` too";
        let t3 = "tests with a filter returning `false`";
        let spec = |t: &str, c: &str| serde_json::json!({"text": t, "command": c}).to_string();
        conn.execute_batch(
            "INSERT INTO v2_plans (id, project_id, file, title, brief, status, created_at, updated_at)
                 VALUES (1, 'p', 'f', 't', '', 'open', 0, 0);
             INSERT INTO v2_steps (id, plan_id, number, title, section, note, status, goal, requirements, design,
                                   details, model, needs, ord, done_note, updated_at)
                 VALUES (1, 1, '1', 't', '', '', 'open', '', '', '', '', '', '', 1, '', 0),
                        (2, 1, '2', 't', '', '', 'done', '', '', '', '', '', '', 2, '', 0);",
        )
        .unwrap();
        let ins = |step: i64, kind: &str, sp: String| {
            conn.execute(
                "INSERT INTO v2_checks (plan_id, step_id, kind, spec) VALUES (1, ?1, ?2, ?3)",
                rusqlite::params![step, kind, sp],
            )
            .unwrap();
        };
        ins(1, "command", spec(t1, "/login")); // 1: wrong, open step: repaired
        ins(1, "command", spec(t2, "php run.php")); // 2: right: kept
        ins(1, "command", spec(t3, "echo edited")); // 3: edited: kept
        ins(2, "command", spec(t1, "/login")); // 4: step done: kept
        ins(1, "command", spec(t3, "false")); // 5: repaired
        conn.execute_batch("PRAGMA user_version = 35;").unwrap();
        migrate(&conn).unwrap();
        let kinds: Vec<String> = conn
            .prepare("SELECT kind FROM v2_checks ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(kinds, ["words", "command", "command", "command", "words"]);
        let sp: String = conn
            .query_row("SELECT spec FROM v2_checks WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sp, serde_json::json!({"text": t1}).to_string());
    }
}
