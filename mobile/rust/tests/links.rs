//! The app's links (step 6) against a real master through a local relay: opened from the kept pairing text, a call
//! by the master's id, the road told, reopening replaces the link quietly, and a removed phone's link ends and says so.

use jagnar_lib::relay_client::RelayMaster;
use jagnar_phone::links::{self, Road};
use jagnar_phone::pair;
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
fn a_kept_pairing_opens_a_link_that_calls_tells_its_road_and_ends_when_removed() {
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
    let code = rm.pair_start().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let paired = pair(&relay, &code, "Test Phone", "").unwrap();
    let kept = serde_json::to_string(&paired).unwrap();
    let id = paired.master_id.clone();

    // A first link, replaced by a second: the first one's later news is not told.
    let (old_tx, old) = mpsc::channel();
    links::open(&kept, move |r| {
        let _ = old_tx.send(r);
    })
    .unwrap();
    assert_eq!(old.recv_timeout(Duration::from_secs(5)), Ok(Road::Relay));

    let (tx, roads) = mpsc::channel();
    assert_eq!(
        links::open(&kept, move |r| {
            let _ = tx.send(r);
        })
        .unwrap(),
        id
    );
    assert_eq!(roads.recv_timeout(Duration::from_secs(5)), Ok(Road::Relay));

    links::call(
        &id,
        "projects_add",
        json!({"path": project.path().to_string_lossy()}),
    )
    .unwrap();
    let listed = links::call(&id, "projects_list", json!({})).unwrap();
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");

    // A watched list: the answer at once, then an event when it changes.
    let (ev_tx, events) = mpsc::channel();
    let now = links::watch(&id, "projects_watch", json!({}), move |e| {
        ev_tx.send(e).is_ok()
    })
    .unwrap();
    assert_eq!(now.as_array().map(Vec::len), Some(1), "{now}");
    let second = tempfile::tempdir().unwrap();
    links::call(
        &id,
        "projects_add",
        json!({"path": second.path().to_string_lossy()}),
    )
    .unwrap();
    events
        .recv_timeout(Duration::from_secs(10))
        .expect("the change came as an event");

    // The home network is taken when the master offers it.
    assert_eq!(
        roads.recv_timeout(Duration::from_secs(15)),
        Ok(Road::Direct)
    );
    assert_eq!(links::road(&id), Road::Direct);
    assert!(old.try_recv().is_err(), "the replaced link stayed quiet");

    // Removed on the master: the link ends, is told as closed, and calls say it is not open.
    rm.remove_device(&paired.pairing);
    rm.stop_sessions();
    let closed = loop {
        match roads.recv_timeout(Duration::from_secs(15)) {
            Ok(Road::Closed) => break true,
            Ok(_) => {}
            Err(_) => break false,
        }
    };
    assert!(closed, "the end was told");
    assert_eq!(links::road(&id), Road::Closed);
    assert_eq!(
        links::call(&id, "projects_list", json!({})).unwrap_err(),
        links::NOT_OPEN
    );
    assert!(
        links::open(&kept, |_| {}).is_err(),
        "a removed phone cannot open a link"
    );

    rm.configure(&relay, "Home PC", false, master).unwrap();
}
