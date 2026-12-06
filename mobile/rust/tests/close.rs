//! Closing a connection on purpose (each test file is its own process: a master keeps its data folder for the whole
//! process).

use jagnar_lib::relay_client::RelayMaster;
use jagnar_phone::{Change, Master, pair};
use serde_json::json;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn closing_on_purpose_tells_nothing_and_ends_waiting_calls() {
    let relay = jagnar_lib::relay_server::start_local().unwrap();
    let data = tempfile::tempdir().unwrap();
    let master = jagnar_lib::master::Master::open(data.path())
        .unwrap()
        .shared();
    let rm = RelayMaster::open(data.path());
    rm.configure(&relay, "Office PC", true, master.clone())
        .unwrap();
    wait_until("the master reaches the relay", || rm.status().connected);
    let code = rm.pair_start().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let paired = pair(&relay, &code, "Test Phone", "").unwrap();

    let (tx, changes) = mpsc::channel();
    let phone = Master::connect(&paired, move |c| {
        let _ = tx.send(c);
    })
    .unwrap();
    phone.call("projects_list", json!({}), None).unwrap();
    phone.close();
    assert!(!phone.is_open());
    assert!(phone.call("projects_list", json!({}), None).is_err());
    let told: Vec<Change> = changes.try_iter().collect();
    assert!(!told.contains(&Change::Ended), "{told:?}");
    wait_until("the master forgets the session", || {
        rm.status().sessions.is_empty()
    });
    rm.configure(&relay, "Office PC", false, master).unwrap();
}
