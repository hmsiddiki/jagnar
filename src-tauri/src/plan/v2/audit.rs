//! What the plan's judge and the reviewers used per step (lanes plan step 11b).
//!
//! The turns of the judge and the reviewers are asked deep inside code that has no run at hand, so each one leaves
//! its use in a meter of the thread it ran on; the run empties the meter right after the call and stores the rows
//! under the step (`Run::flush_audit`). The report adds them up beside the step's own cost.

use super::db::{Res, TurnUse};
use crate::store::{Db, now};
use rusqlite::params;
use std::cell::RefCell;

/// The plan's one judge.
pub const JUDGE: &str = "judge";
/// A reviewer: the handover check, the spec and quality reviews, the claims reader, the blocker readers.
pub const REVIEW: &str = "review";

/// One turn's use, not yet stored.
#[derive(Clone, Debug, PartialEq)]
pub struct Metered {
    pub kind: &'static str,
    pub usage: TurnUse,
    pub cost: f64,
    /// The session that took the turn (the meter reads its lines; empty when unknown).
    pub session_id: String,
}

thread_local! {
    static METER: RefCell<Vec<Metered>> = const { RefCell::new(Vec::new()) };
}

/// Leaves a turn's use in this thread's meter.
pub fn meter(kind: &'static str, usage: TurnUse, cost: f64, session_id: &str) {
    METER.with(|m| {
        m.borrow_mut().push(Metered {
            kind,
            usage,
            cost,
            session_id: session_id.to_string(),
        })
    });
}

/// Takes everything metered on this thread so far.
pub fn take() -> Vec<Metered> {
    METER.with(|m| std::mem::take(&mut *m.borrow_mut()))
}

/// Stores metered turns under a step (None: the plan as a whole).
pub fn store(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    step_id: Option<i64>,
    rows: &[Metered],
) -> Res<()> {
    let c = db.conn();
    for r in rows {
        c.execute(
            "INSERT INTO v2_audit_use (plan_id, run_id, step_id, kind, input_tokens, output_tokens, cache_read_tokens,
                 seconds, cost, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                plan_id,
                run_id,
                step_id,
                r.kind,
                r.usage.input_tokens,
                r.usage.output_tokens,
                r.usage.cache_read_tokens,
                r.usage.seconds,
                r.cost,
                now()
            ],
        )?;
    }
    Ok(())
}

/// What one kind of turn used for one step in a run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sum {
    pub tokens: i64,
    pub seconds: f64,
    pub cost: f64,
    pub turns: i64,
}

/// Every stored row of a run: (step id, kind, sum), one per step and kind.
pub fn sums(db: &Db, run_id: &str) -> Res<Vec<(Option<i64>, String, Sum)>> {
    let c = db.conn();
    let mut q = c.prepare(
        "SELECT step_id, kind, SUM(input_tokens + output_tokens + cache_read_tokens), SUM(seconds), SUM(cost), COUNT(*)
         FROM v2_audit_use WHERE run_id = ?1 GROUP BY step_id, kind ORDER BY step_id, kind",
    )?;
    let rows = q.query_map(params![run_id], |r| {
        Ok((
            r.get::<_, Option<i64>>(0)?,
            r.get::<_, String>(1)?,
            Sum {
                tokens: r.get(2)?,
                seconds: r.get(3)?,
                cost: r.get(4)?,
                turns: r.get(5)?,
            },
        ))
    })?;
    rows.collect()
}
