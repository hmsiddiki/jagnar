use super::*;
use std::sync::Arc;

fn all_live(_: &str) -> bool {
    true
}

#[test]
fn second_lane_waits_then_goes_on() {
    let db = Db::open_in_memory().unwrap();
    assert!(
        take(&db, "r", "src/a.rs", 0, "s0", "step 1")
            .unwrap()
            .is_ok()
    );
    // The same lane again is fine.
    assert!(
        take(&db, "r", "src/a.rs", 0, "s0", "step 1")
            .unwrap()
            .is_ok()
    );
    // Another file is free.
    assert!(
        take(&db, "r", "src/b.rs", 1, "s1", "step 2")
            .unwrap()
            .is_ok()
    );
    let h = take(&db, "r", "src/a.rs", 1, "s1", "step 2")
        .unwrap()
        .unwrap_err();
    assert_eq!(h.lane, 0);
    assert!(h.words().contains("lane 0") && h.words().contains("step 1"));
    // The first lane's turn ends a moment later; the second goes on.
    let db2 = db.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        release_session(&db2, "s0").unwrap();
    });
    let live = Arc::new(all_live);
    let got = acquire(
        &db,
        "r",
        "src/a.rs",
        1,
        "s1",
        "step 2",
        &*live,
        Duration::from_millis(10),
        Duration::from_secs(5),
    )
    .unwrap();
    t.join().unwrap();
    assert!(got.is_ok());
    assert_eq!(
        held(&db, "r")
            .unwrap()
            .iter()
            .filter(|h| h.lane == 1)
            .count(),
        2
    );
}

#[test]
fn wait_runs_out_with_the_holder() {
    let db = Db::open_in_memory().unwrap();
    take(&db, "r", "a", 0, "s0", "step 1").unwrap().unwrap();
    let got = acquire(
        &db,
        "r",
        "a",
        1,
        "s1",
        "step 2",
        &all_live,
        Duration::from_millis(5),
        Duration::from_millis(30),
    )
    .unwrap();
    assert_eq!(got.unwrap_err().lane, 0);
}

#[test]
fn stale_lock_is_cleared() {
    let db = Db::open_in_memory().unwrap();
    take(&db, "r", "a", 0, "gone", "step 1").unwrap().unwrap();
    take(&db, "r", "b", 2, "alive", "step 3").unwrap().unwrap();
    let live = |s: &str| s == "alive";
    assert_eq!(clear_stale(&db, "r", &live).unwrap(), 1);
    assert!(take(&db, "r", "a", 1, "s1", "step 2").unwrap().is_ok());
    assert!(take(&db, "r", "b", 1, "s1", "step 2").unwrap().is_err());
}

#[test]
fn one_lane_never_waits() {
    let db = Db::open_in_memory().unwrap();
    for f in ["a", "b", "a"] {
        let got = acquire(
            &db,
            "r",
            f,
            0,
            "s0",
            "step 1",
            &all_live,
            Duration::from_millis(5),
            Duration::from_millis(5),
        )
        .unwrap();
        assert!(got.is_ok());
    }
}

#[test]
fn the_gate_holds_a_write_another_lane_holds() {
    use crate::plan::v2::grants::{self, Gate};
    use serde_json::json;
    let db = Db::open_in_memory().unwrap();
    let dir = std::env::temp_dir().join(format!("lk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("PLAN.md");
    for s in ["lk-a", "lk-b"] {
        grants::gate_session(s, Gate::new(&dir, &plan), None);
    }
    grants::session_lock("lk-a", db.clone(), "r", 0, "step 1");
    grants::session_lock("lk-b", db.clone(), "r", 1, "step 2");
    let f = dir.join("x.txt");
    let w = json!({"file_path": f.to_string_lossy(), "content": "1"});
    assert!(
        grants::session_decide("lk-a", "Write", &w)
            .unwrap()
            .allowed()
    );
    grants::session_set_wait("lk-b", Duration::from_millis(20));
    let d = grants::session_decide("lk-b", "Write", &w).unwrap();
    assert!(!d.allowed());
    assert!(d.message().contains("lane 0"), "{}", d.message());
    grants::ungate_session("lk-a");
    assert!(
        grants::session_decide("lk-b", "Write", &w)
            .unwrap()
            .allowed()
    );
    grants::ungate_session("lk-b");
    assert!(held(&db, "r").unwrap().is_empty());
    std::fs::remove_dir_all(&dir).ok();
}
