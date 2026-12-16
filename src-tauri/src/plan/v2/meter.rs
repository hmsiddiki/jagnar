//! PLAN-SLIM step 9: the meter. Per step of a run (and for the run as a whole): the sessions started, input,
//! cache-write, cache-read and output tokens, the cost, the biggest start-up size of a fresh session, index tool calls
//! against whole-file reads (and those answered with an outline, `index_first.rs`), and compressed results fetched
//! back whole (paid twice).
//!
//! The tokens and the cost come from what the turns already keep: the step's attempts (`v2_attempts`) and the judge's
//! and the checker's turns (`v2_audit_use`). The rest is read from each session's own lines after its turn
//! (`note`), only the lines that came since the last look, and kept in `v2_meter`, one row per look.

use super::db::Res;
use crate::plan::env::RunEnv;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// A step session's turns.
pub const STEP: &str = "step";

/// Part of the answer `index_first::answer` gives instead of a whole read.
pub const OUTLINED_MARK: &str =
    "so this read was answered with the file's outline from Jagnar's project index";

/// Jagnar's index tools, as an agent calls them (`mcp__jagnar__outline`, ...).
const INDEX_TOOLS: [&str; 6] = [
    "find_symbol",
    "outline",
    "read_lines",
    "search",
    "index_get",
    "project_map",
];

/// What a step (or a run) used, as the window and the end report show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Meter {
    /// Sessions started for it (the step's own, its checker's, the judge's when it began here).
    pub sessions: i64,
    /// Input tokens that were neither written to nor read from the cache.
    pub input: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub output: i64,
    pub usd: f64,
    /// The biggest start-up size of a fresh session (what its first model call read).
    pub start_max: i64,
    pub index_calls: i64,
    pub whole_reads: i64,
    /// Whole reads answered with the file's outline instead.
    pub outlined: i64,
    /// Compressed results the agent fetched back whole.
    pub fetched_back: i64,
}

impl Meter {
    /// Adds another meter (a step's to the run's total).
    pub fn add(&mut self, o: &Meter) {
        self.sessions += o.sessions;
        self.input += o.input;
        self.cache_write += o.cache_write;
        self.cache_read += o.cache_read;
        self.output += o.output;
        self.usd += o.usd;
        self.start_max = self.start_max.max(o.start_max);
        self.index_calls += o.index_calls;
        self.whole_reads += o.whole_reads;
        self.outlined += o.outlined;
        self.fetched_back += o.fetched_back;
    }
}

/// What a run of session lines shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub cache_write: i64,
    pub index_calls: i64,
    pub whole_reads: i64,
    pub outlined: i64,
    pub fetched_back: i64,
}

/// Counts what the lines show: cache writes from each turn's result, the tool calls, and the outline answers.
pub fn count(lines: &[String]) -> Counts {
    let mut c = Counts::default();
    let mut seen: HashSet<String> = HashSet::new();
    for l in lines {
        let result = l.contains("\"result\"") && l.contains("cache_creation_input_tokens");
        let tool_use = l.contains("\"tool_use\"");
        let outlined = l.contains("\"tool_result\"") && l.contains(OUTLINED_MARK);
        if !(result || tool_use || outlined) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        match v["type"].as_str() {
            Some("result") => {
                c.cache_write += v["usage"]["cache_creation_input_tokens"]
                    .as_i64()
                    .unwrap_or(0);
            }
            Some("assistant") => {
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    if b["type"] != "tool_use" {
                        continue;
                    }
                    let id = b["id"].as_str().unwrap_or("").to_string();
                    if !id.is_empty() && !seen.insert(id) {
                        continue;
                    }
                    let name = b["name"].as_str().unwrap_or("");
                    let last = name.rsplit("__").next().unwrap_or(name);
                    if name.ends_with("jagnar_retrieve") {
                        c.fetched_back += 1;
                    } else if name.starts_with("mcp__jagnar") && INDEX_TOOLS.contains(&last) {
                        c.index_calls += 1;
                    } else if super::index_first::target(name, &b["input"])
                        .is_some_and(|t| t.lines.is_none())
                    {
                        c.whole_reads += 1;
                    }
                }
            }
            Some("user") if outlined => c.outlined += 1,
            _ => {}
        }
    }
    c
}

/// Where a look belongs: the plan, the run and the step (None: the plan as a whole).
#[derive(Clone, Copy, Debug)]
pub struct At<'a> {
    pub plan_id: i64,
    pub run_id: &'a str,
    pub step_id: Option<i64>,
}

/// Reads the lines a session added since the last look and keeps what they show under the step. A session seen for
/// the first time counts as started here, with its start-up size.
pub fn note(db: &Db, env: &dyn RunEnv, at: At, session_id: &str, kind: &str) -> Res<()> {
    if session_id.is_empty() {
        return Ok(());
    }
    let upto: Option<i64> = db
        .conn()
        .query_row(
            "SELECT MAX(upto) FROM v2_meter WHERE session_id = ?1",
            [session_id],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();
    let from = upto.unwrap_or(0).max(0) as usize;
    let lines = env.session_lines_from(session_id, from);
    let fresh = upto.is_none();
    if lines.is_empty() && !fresh {
        return Ok(());
    }
    let c = count(&lines);
    let start = if fresh {
        crate::plan::guidance::start_size(&lines) as i64
    } else {
        0
    };
    db.conn().execute(
        "INSERT INTO v2_meter (plan_id, run_id, step_id, session_id, kind, upto, fresh, start_tokens, cache_write,
             index_calls, whole_reads, outlined, fetched_back, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            at.plan_id,
            at.run_id,
            at.step_id,
            session_id,
            kind,
            (from + lines.len()) as i64,
            fresh as i64,
            start,
            c.cache_write,
            c.index_calls,
            c.whole_reads,
            c.outlined,
            c.fetched_back,
            now()
        ],
    )?;
    Ok(())
}

/// The meter of every step of a run (None: the plan's own questions), from the turns' tokens and cost and the looks.
pub fn of_run(db: &Db, run_id: &str) -> Res<HashMap<Option<i64>, Meter>> {
    let c = db.conn();
    let mut out: HashMap<Option<i64>, Meter> = HashMap::new();
    // Input tokens as kept count cache writes too; they are taken out once the looks are added.
    for table in ["v2_attempts", "v2_audit_use"] {
        let mut q = c.prepare(&format!(
            "SELECT a.step_id, SUM(a.input_tokens), SUM(a.cache_read_tokens), SUM(a.output_tokens), SUM(a.cost)
             FROM {table} a WHERE a.run_id = ?1 GROUP BY a.step_id"
        ))?;
        let rows = q.query_map([run_id], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, f64>(4)?,
            ))
        })?;
        for row in rows {
            let (step, input, read, output, usd) = row?;
            let m = out.entry(step).or_default();
            m.input += input;
            m.cache_read += read;
            m.output += output;
            m.usd += usd;
        }
    }
    let mut q = c.prepare(
        "SELECT step_id, SUM(fresh), MAX(start_tokens), SUM(cache_write), SUM(index_calls), SUM(whole_reads),
             SUM(outlined), SUM(fetched_back)
         FROM v2_meter WHERE run_id = ?1 GROUP BY step_id",
    )?;
    let rows = q.query_map([run_id], |r| {
        Ok((
            r.get::<_, Option<i64>>(0)?,
            [
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ],
        ))
    })?;
    for row in rows {
        let (step, [sessions, start, write, index, whole, outlined, fetched]) = row?;
        let m = out.entry(step).or_default();
        m.sessions += sessions;
        m.start_max = m.start_max.max(start);
        m.cache_write += write;
        m.index_calls += index;
        m.whole_reads += whole;
        m.outlined += outlined;
        m.fetched_back += fetched;
    }
    for m in out.values_mut() {
        m.input = (m.input - m.cache_write).max(0);
    }
    Ok(out)
}

/// The run's total over its steps and the plan's own questions.
pub fn total(by_step: &HashMap<Option<i64>, Meter>) -> Meter {
    let mut t = Meter::default();
    for m in by_step.values() {
        t.add(m);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counts_cache_writes_index_calls_whole_reads_outlines_and_fetches() {
        let tool = |id: &str, name: &str, input: Value| {
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": id, "name": name, "input": input}]}})
            .to_string()
        };
        let lines = vec![
            json!({"type": "result", "usage": {"input_tokens": 3, "cache_creation_input_tokens": 1200}}).to_string(),
            tool("t1", "mcp__jagnar__outline", json!({"path": "src/a.rs"})),
            tool("t2", "mcp__jagnar__read_lines", json!({"path": "src/a.rs", "start": 1, "end": 9})),
            tool("t3", "Read", json!({"file_path": "/p/src/a.rs"})),
            // The same call sent twice (a repeated stream line) counts once.
            tool("t3", "Read", json!({"file_path": "/p/src/a.rs"})),
            tool("t4", "Read", json!({"file_path": "/p/src/a.rs", "offset": 10, "limit": 20})),
            tool("t5", "Bash", json!({"command": "cat src/b.rs"})),
            tool("t6", "mcp__jagnar__jagnar_retrieve", json!({"id": "abc"})),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t3",
                "is_error": true, "content": format!("src/a.rs is 30000 characters (900 lines), {OUTLINED_MARK} instead.")}]}})
            .to_string(),
            json!({"type": "result", "usage": {"cache_creation_input_tokens": 800}}).to_string(),
        ];
        assert_eq!(
            count(&lines),
            Counts {
                cache_write: 2000,
                index_calls: 2,
                whole_reads: 2,
                outlined: 1,
                fetched_back: 1,
            }
        );
    }

    #[test]
    fn the_outline_answer_carries_the_mark_the_meter_counts() {
        let dir = std::env::temp_dir().join(format!("jagnar-meter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("big.rs");
        let body: String = (0..800)
            .map(|i| format!("pub fn f{i}() {{\n    let x = {i};\n}}\n"))
            .collect();
        std::fs::write(&f, body).unwrap();
        let ans = super::super::index_first::answer(&f, "big.rs", None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ans.contains(OUTLINED_MARK), "{ans}");
    }

    #[test]
    fn meters_add_up_and_keep_the_biggest_start() {
        let mut a = Meter {
            sessions: 1,
            start_max: 9000,
            usd: 0.5,
            ..Default::default()
        };
        a.add(&Meter {
            sessions: 2,
            start_max: 12000,
            usd: 0.25,
            index_calls: 3,
            ..Default::default()
        });
        assert_eq!((a.sessions, a.start_max, a.index_calls), (3, 12000, 3));
        assert!((a.usd - 0.75).abs() < 1e-9);
    }
}
