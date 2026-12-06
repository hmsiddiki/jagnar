//! The phone's core against a real master (the desktop crate's, without its window) through a local relay: pairing,
//! a call and its events, the move to a direct link, and a removed phone being shut out.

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
fn a_phone_pairs_calls_hears_events_goes_direct_and_is_shut_out_when_removed() {
    // Direct links stay on this computer's own address (no firewall question, no other machine reached).
    // SAFETY: the only test in this file, set before any thread starts.
    unsafe { std::env::set_var("JAGNAR_DIRECT_LOOPBACK", "1") };

    let relay = jagnar_lib::relay_server::start_local().unwrap();
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let master = jagnar_lib::master::Master::open(data.path())
        .unwrap()
        .shared();
    let rm = RelayMaster::open(data.path());
    rm.configure(&relay, "Home PC", true, master.clone())
        .unwrap();
    wait_until("the master reaches the relay", || rm.status().connected);

    // A wrong code does not pair.
    let code = rm.pair_start().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let last = if code.ends_with('2') { "3" } else { "2" };
    let wrong = format!("{}{last}", &code[..code.len() - 1]);
    assert!(pair(&relay, &wrong, "Test Phone", "").is_err());
    assert!(rm.status().devices.is_empty());

    let code = rm.pair_start().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let paired = pair(&relay, &code, "Test Phone", "").unwrap();
    assert_eq!(paired.master_name, "Home PC");
    assert_eq!(rm.status().devices.len(), 1);

    let (changes_tx, changes) = mpsc::channel();
    let phone = Master::connect(&paired, move |c| {
        let _ = changes_tx.send(c);
    })
    .unwrap();
    assert!(phone.is_open());

    // A watched list: the answer now, and an event when it changes.
    let (events_tx, events) = mpsc::channel();
    let list = phone
        .call("projects_watch", json!({}), Some(events_tx))
        .unwrap();
    assert!(list.is_array(), "{list}");
    let added = phone
        .call(
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
            None,
        )
        .unwrap();
    assert!(added["id"].is_string(), "{added}");
    events
        .recv_timeout(Duration::from_secs(10))
        .expect("the change came as an event");
    assert!(
        phone
            .call("no_such_command", json!({}), None)
            .is_err()
    );

    // The master offers its address on this network; the phone takes the direct road and calls still work on it.
    assert_eq!(
        changes.recv_timeout(Duration::from_secs(15)),
        Ok(Change::Road { direct: true })
    );
    assert!(phone.is_direct());
    let listed = phone.call("projects_list", json!({}), None).unwrap();
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");

    // Removed on the master: the session ends, the phone is told, and it cannot come back without pairing anew.
    rm.remove_device(&paired.pairing);
    rm.stop_sessions();
    let ended = loop {
        match changes.recv_timeout(Duration::from_secs(15)) {
            Ok(Change::Ended) => break true,
            Ok(_) => {}
            Err(_) => break false,
        }
    };
    assert!(ended, "the phone was told its connection ended");
    assert!(!phone.is_open());
    assert!(phone.call("projects_list", json!({}), None).is_err());
    assert!(Master::connect(&paired, |_| {}).is_err());

    rm.configure(&relay, "Home PC", false, master).unwrap();
}
