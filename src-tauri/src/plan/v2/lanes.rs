//! PLAN-RUNNER-LANES step 7: the "Agents at a time" suggestion. It comes from the free memory (one agent session
//! takes about half a gigabyte, the plan's judge and reviewer a little over a quarter more) and from the usage limit
//! (recent limit hits and what the last runs cost per hour lower it). It is only shown; nothing sets it by itself.

use super::db::Res;
use crate::store::Db;
use rusqlite::params;

/// What one agent session takes, measured (lanes plan step 2).
pub const GB_PER_LANE: f64 = 0.5;
/// What the plan's judge and reviewer take beside the lanes.
pub const GB_JUDGE: f64 = 0.3;
/// The most agents suggested at once.
pub const MAX_SUGGESTED: u32 = 8;
/// What the last runs may cost per hour with every lane at work; more lanes cost in proportion.
pub const SAFE_USD_PER_HOUR: f64 = 8.0;
/// How far back limit hits and costs count (seconds).
pub const RECENT_SECS: i64 = 24 * 3600;

/// The usage-limit side of the suggestion.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimitHistory {
    /// Usage-limit waits in the recent runs.
    pub limit_hits: u32,
    /// What the recent runs cost per hour of agent work (US dollars); 0 when there is no history.
    pub usd_per_hour: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Suggestion {
    pub lanes: u32,
    pub why: String,
}

/// The suggested number of agents at a time. `free_ram_gb` is None when the free memory is not known.
pub fn suggest(free_ram_gb: Option<f64>, history: LimitHistory) -> Suggestion {
    let mut lanes = MAX_SUGGESTED;
    let mut why: Vec<String> = Vec::new();
    match free_ram_gb {
        Some(free) => {
            let fit =
                (((free - GB_JUDGE) / GB_PER_LANE).floor().max(1.0) as u32).min(MAX_SUGGESTED);
            why.push(format!("{free:.1} GB of memory is free, room for {fit}"));
            lanes = lanes.min(fit);
        }
        None => why.push("the free memory is not known".into()),
    }
    if history.limit_hits >= 2 {
        lanes = 1;
        why.push(format!(
            "the usage limit was hit {} times lately",
            history.limit_hits
        ));
    } else if history.limit_hits == 1 {
        lanes = (lanes / 2).max(1);
        why.push("the usage limit was hit once lately".into());
    }
    if history.usd_per_hour > 0.0 {
        let by_cost =
            ((SAFE_USD_PER_HOUR / history.usd_per_hour).floor().max(1.0) as u32).min(MAX_SUGGESTED);
        if by_cost < lanes {
            lanes = by_cost;
            why.push(format!(
                "recent runs cost ${:.2} an hour, and every agent adds that",
                history.usd_per_hour
            ));
        }
    }
    if free_ram_gb.is_none() {
        lanes = lanes.min(2);
    }
    Suggestion {
        lanes,
        why: why.join("; "),
    }
}

/// The limit history from the database: usage-limit waits and agent cost per hour of work over the last day.
pub fn history(db: &Db, now_secs: i64) -> Res<LimitHistory> {
    let since = now_secs - RECENT_SECS;
    let c = db.conn();
    let hits: i64 = c.query_row(
        "SELECT COUNT(*) FROM v2_timeline WHERE event = 'limit_wait' AND at >= ?1",
        params![since],
        |r| r.get(0),
    )?;
    let (cost, secs): (f64, i64) = c.query_row(
        "SELECT COALESCE(SUM(cost), 0), COALESCE(SUM(ended_at - started_at), 0) FROM v2_attempts
         WHERE ended_at IS NOT NULL AND started_at >= ?1",
        params![since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(LimitHistory {
        limit_hits: hits.max(0) as u32,
        usd_per_hour: if secs >= 60 {
            cost / (secs as f64 / 3600.0)
        } else {
            0.0
        },
    })
}

/// The suggestion for this machine now.
pub fn suggestion_now(db: &Db) -> Suggestion {
    let free = crate::machine::free_ram_bytes().map(|b| b as f64 / 1_073_741_824.0);
    let hist = history(db, crate::store::now()).unwrap_or_default();
    suggest(free, hist)
}

#[cfg(test)]
#[path = "lanes_tests.rs"]
mod tests;
