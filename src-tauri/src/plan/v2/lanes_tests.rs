use super::*;

fn calm() -> LimitHistory {
    LimitHistory::default()
}

#[test]
fn plenty_of_memory_and_no_trouble_suggests_the_most() {
    let s = suggest(Some(32.0), calm());
    assert_eq!(s.lanes, MAX_SUGGESTED);
    assert!(s.why.contains("32.0 GB"));
}

#[test]
fn memory_sets_the_number() {
    // 4.3 GB free: 0.3 for the judge, 4.0 left, half a gigabyte each.
    assert_eq!(suggest(Some(4.3), calm()).lanes, 8);
    assert_eq!(suggest(Some(3.3), calm()).lanes, 6);
    assert_eq!(suggest(Some(1.0), calm()).lanes, 1);
    // Never below one, even with no room at all.
    assert_eq!(suggest(Some(0.1), calm()).lanes, 1);
}

#[test]
fn limit_hits_lower_it() {
    let once = LimitHistory {
        limit_hits: 1,
        usd_per_hour: 0.0,
    };
    let s = suggest(Some(3.3), once);
    assert_eq!(s.lanes, 3);
    assert!(s.why.contains("once"));
    let often = LimitHistory {
        limit_hits: 3,
        usd_per_hour: 0.0,
    };
    let s = suggest(Some(32.0), often);
    assert_eq!(s.lanes, 1);
    assert!(s.why.contains("3 times"));
}

#[test]
fn cost_per_hour_lowers_it() {
    let h = LimitHistory {
        limit_hits: 0,
        usd_per_hour: 3.0,
    };
    let s = suggest(Some(32.0), h);
    assert_eq!(s.lanes, 2);
    assert!(s.why.contains("$3.00 an hour"));
    // A cheap history does not lower a number memory already set lower.
    let cheap = LimitHistory {
        limit_hits: 0,
        usd_per_hour: 0.5,
    };
    assert_eq!(suggest(Some(1.3), cheap).lanes, 2);
}

#[test]
fn unknown_memory_is_careful() {
    let s = suggest(None, calm());
    assert_eq!(s.lanes, 2);
    assert!(s.why.contains("not known"));
}

#[test]
fn history_reads_recent_limit_waits_and_cost_per_hour() {
    let db = Db::open_in_memory().unwrap();
    let now = 1_000_000_i64;
    {
        let c = db.conn();
        c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        for at in [now - 100, now - 5000, now - RECENT_SECS - 10] {
            c.execute(
                "INSERT INTO v2_timeline (plan_id, run_id, step_id, at, actor, event, reason, data)
                 VALUES (1, 'r', NULL, ?1, 'runner', 'limit_wait', '', '{}')",
                params![at],
            )
            .unwrap();
        }
        // Two hours of work for $6, and one old attempt that does not count.
        for (start, end, cost) in [
            (now - 7200, now - 3600, 2.0),
            (now - 3600, now, 4.0),
            (now - RECENT_SECS - 7200, now - RECENT_SECS - 3600, 50.0),
        ] {
            c.execute(
                "INSERT INTO v2_attempts (step_id, run_id, try_no, model, session_id, approach, checks_before, started_at, ended_at, cost)
                 VALUES (1, 'r', 1, 'm', 's', '', 0, ?1, ?2, ?3)",
                params![start, end, cost],
            )
            .unwrap();
        }
    }
    let h = history(&db, now).unwrap();
    assert_eq!(h.limit_hits, 2);
    assert!((h.usd_per_hour - 3.0).abs() < 1e-9);
    assert_eq!(
        history(&Db::open_in_memory().unwrap(), now).unwrap(),
        LimitHistory::default()
    );
}

#[test]
fn the_run_option_is_read_from_the_window_and_defaults_to_one() {
    use crate::plan::runner::RunOptions;
    let mut v = serde_json::to_value(RunOptions::default()).unwrap();
    v["lanes"] = serde_json::json!(3);
    let with: RunOptions = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(with.lanes, 3);
    v.as_object_mut().unwrap().remove("lanes");
    let without: RunOptions = serde_json::from_value(v).unwrap();
    assert_eq!(without.lanes, 1);
}

/// F8: "Agents at a time" caps the agents of all runs together (the highest number a run asks for); each run still
/// gets its first agent, and a finished agent frees a place for any run.
#[test]
fn one_cap_holds_across_runs_and_every_run_keeps_its_first_agent() {
    static GATE: LaneGate = LaneGate {
        runs: std::sync::Mutex::new(std::collections::BTreeMap::new()),
    };
    let a = GATE.join("a", 2);
    let b = GATE.join("b", 1);
    assert!(GATE.try_start("a") && GATE.try_start("a"));
    // The cap is 2 and both of a's places are taken: b still gets its first one, not a second one.
    assert!(GATE.try_start("b"));
    assert!(!GATE.try_start("a"));
    assert!(!GATE.try_start("b"));
    assert_eq!(GATE.working(), 3);
    GATE.ended("a");
    GATE.ended("a");
    assert!(GATE.try_start("a"));
    GATE.ended("b");
    drop(b);
    drop(a);
    assert_eq!(GATE.working(), 0);
}
