//! PLAN-MULTI-RELAY 7: the phone's session with one of the account's computers moves to another relay like a
//! computer's. A real master (the desktop crate's, without its window) keeps its account side on two local relays;
//! the phone opens on the first, learns the second from the computer, and calls all the time from three threads. The
//! first relay dies: the session moves, every call runs once and is answered once, nothing ends, and the computer
//! never logs "did not come back on another relay".

use jagnar_phone::device_keys::{Keep, load_or_make};
use jagnar_phone::{Change, Master, devices};
use serde_json::json;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// A key pair kept in memory.
struct Mem(RefCell<Option<String>>);

impl Keep for Mem {
    fn read(&self) -> Option<String> {
        self.0.borrow().clone()
    }
    fn write(&self, t: &str) -> Result<(), String> {
        *self.0.borrow_mut() = Some(t.into());
        Ok(())
    }
    fn delete(&self) -> Result<(), String> {
        *self.0.borrow_mut() = None;
        Ok(())
    }
}

impl jagnar_lib::device_keys::Keep for Mem {
    fn read(&self) -> Option<String> {
        self.0.borrow().clone()
    }
    fn write(&self, t: &str) -> Result<(), String> {
        *self.0.borrow_mut() = Some(t.into());
        Ok(())
    }
    fn delete(&self) -> Result<(), String> {
        *self.0.borrow_mut() = None;
        Ok(())
    }
}

fn wait_for(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn entry(address: &str, name: &str) -> jagnar_lib::relay_list::RelayEntry {
    jagnar_lib::relay_list::RelayEntry {
        address: address.into(),
        name: name.into(),
        region: jagnar_lib::relay_list::Region {
            country: name.into(),
            place: name.into(),
        },
        stopped: false,
    }
}

#[test]
fn the_phones_session_moves_to_another_relay_when_its_relay_dies_and_no_call_is_lost_or_run_twice()
{
    // Direct links stay on this computer's own address (no firewall question, no other machine reached).
    // SAFETY: set before this test starts any thread; it is the only test in this file.
    unsafe { std::env::set_var("JAGNAR_DIRECT_LOOPBACK", "1") };
    // The phone keeps to the two local relays (not Jagnar's public list).
    unsafe { std::env::set_var("JAGNAR_PUBLIC_RELAYS_OFF", "1") };
    use jagnar_lib::relay_wire::{PING_EVERY, SILENT};
    let (sg, sg_server) = jagnar_lib::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (de, _de_server) = jagnar_lib::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::Builder::new()
        .prefix("relaymarker")
        .tempdir()
        .unwrap();
    let mac =
        Arc::new(jagnar_lib::device_keys::load_or_make(&Mem(RefCell::new(None)), "").unwrap());
    let phone = Arc::new(load_or_make(&Mem(RefCell::new(None)), "").unwrap());
    let (ms, pm) = (mac.public(), phone.public());

    // Each trusts the other, as their looks at the account keep it.
    let mut mt = jagnar_lib::device_trust::Trust {
        me: ms.sign_key.clone(),
        uid: "7".into(),
        ..Default::default()
    };
    mt.keys.insert(
        pm.sign_key.clone(),
        jagnar_lib::device_trust::Known {
            seal: pm.seal_key.clone(),
            device: "s-2".into(),
            name: "Test Phone".into(),
            ..Default::default()
        },
    );
    mt.listed.insert(pm.sign_key.clone());
    mt.write(data.path()).unwrap();
    let mut pt = jagnar_phone::device_trust::Trust {
        me: pm.sign_key.clone(),
        uid: "7".into(),
        confirmed: ms.sign_key.clone(),
        ..Default::default()
    };
    pt.keys.insert(
        ms.sign_key.clone(),
        jagnar_phone::device_trust::Known {
            seal: ms.seal_key.clone(),
            device: "s-1".into(),
            name: "Mac".into(),
            ..Default::default()
        },
    );
    pt.listed.insert(ms.sign_key.clone());

    // The Mac keeps its account side on both relays (relay.json's is `sg`).
    let master = jagnar_lib::master::Master::open(data.path())
        .unwrap()
        .shared();
    let rm = jagnar_lib::relay_client::RelayMaster::open(data.path());
    rm.use_device_keys(mac.clone());
    rm.use_relays(
        vec![entry(&sg, "SG"), entry(&de, "DE")],
        Some("Asia/Singapore"),
    );
    rm.configure(&sg, "Mac", true, master.clone()).unwrap();
    for name in ["SG", "DE"] {
        wait_for("the Mac links on both relays", 15, || {
            rm.relay_links()
                .iter()
                .any(|l| l.entry.name == name && l.up)
        });
    }

    // The phone knows only the first relay; it opens there.
    let deadline = Instant::now() + Duration::from_secs(10);
    let (conversation, peer) = loop {
        match devices::open_link(&sg, &phone, &pt, "s-1") {
            Ok(c) => break c,
            Err(e) => {
                assert!(Instant::now() < deadline, "no account link: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    let (tx, changes) = mpsc::channel();
    let m = Arc::new(Master::connect_account(conversation, peer, move |c| {
        let _ = tx.send(c);
    }));
    assert_eq!(m.relay_now().unwrap().address, sg);
    // The Mac offers its address on this network; the test keeps the session on the relay (the direct link is
    // dropped, and asked for again only after a minute).
    match changes.recv_timeout(Duration::from_secs(15)).unwrap() {
        Change::Road { direct: true } => {
            m.drop_direct();
            assert_eq!(
                changes.recv_timeout(Duration::from_secs(15)),
                Ok(Change::Road { direct: false })
            );
        }
        Change::Road { direct: false } => {}
        other => panic!("{other:?}"),
    }
    assert!(!m.is_direct() && m.is_open());
    // The Mac tells the phone the relays it is on (asked inside the session): both are kept for moving and for the
    // next opening.
    wait_for("the phone learns the Mac's relays", 10, || {
        jagnar_phone::roads::known(&ms.sign_key).len() == 2
    });
    assert_eq!(
        jagnar_phone::roads::open_order(&ms.sign_key, &sg),
        [sg.clone(), de.clone()]
    );

    // Calls all the time from three threads (a project each: adding one path at once from two threads clashes), 60
    // in all (the Mac's activity shows its last 100 lines).
    const CALLS: u64 = 60;
    let made = Arc::new(AtomicU64::new(0));
    let projects: Vec<_> = (0..3)
        .map(|_| {
            tempfile::Builder::new()
                .prefix("relaymarker")
                .tempdir_in(project.path())
                .unwrap()
        })
        .collect();
    let workers: Vec<_> = projects
        .iter()
        .map(|p| {
            let path = p.path().to_string_lossy().to_string();
            let (m, made) = (m.clone(), made.clone());
            std::thread::spawn(move || {
                let mut failed = Vec::new();
                while made.fetch_add(1, Ordering::SeqCst) < CALLS {
                    match m.call("projects_add", json!({"path": path}), None) {
                        Ok(v) if v.to_string().contains("relaymarker") => {}
                        other => failed.push(format!("{other:?}")),
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                failed
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(150));

    // The first relay dies (the phone's road and the Mac's link there both).
    sg_server.cut_all(true);
    let cut_at = Instant::now();
    wait_for("the session moved off the dead relay", 15, || {
        m.relay_now().is_some_and(|r| r.address == de)
    });
    let moved_in = cut_at.elapsed();
    for w in workers {
        let failed = w.join().unwrap();
        assert!(
            failed.is_empty(),
            "calls failed across the move: {failed:?}"
        );
    }
    assert!(
        moved_in < Duration::from_secs(10),
        "moved after {moved_in:?}"
    );
    assert!(m.is_open(), "the phone's connection ended");
    assert!(
        !changes.try_iter().any(|c| c == Change::Ended),
        "the app was told the connection ended"
    );
    assert!(
        m.road_notes()
            .iter()
            .any(|n| n.contains(&format!("moved from {sg} to {de}"))),
        "{:?}",
        m.road_notes()
    );
    // The Mac ran each call once, and its session never ended (no "disconnected", which it logs when a parked
    // session does not come back on another relay).
    let activity = rm.activity();
    let ran = activity
        .iter()
        .filter(|a| a.device == "Test Phone" && a.what == "projects_add")
        .count() as u64;
    assert_eq!(ran, CALLS, "calls made {CALLS}, run {ran}");
    assert!(
        !activity.iter().any(|a| a.what == "disconnected"),
        "{activity:?}"
    );
    // Past the Mac's park time the session still works on the new relay.
    std::thread::sleep(Duration::from_secs(31));
    let listed = m.call("projects_list", json!({}), None).unwrap();
    assert!(listed.to_string().contains("relaymarker"));
    assert!(m.is_open());
    assert!(!rm.activity().iter().any(|a| a.what == "disconnected"));

    // Closing on purpose ends the Mac's session at once (no waiting for a move).
    m.close();
    wait_for("the Mac's session ended", 10, || {
        rm.activity().iter().any(|a| a.what == "disconnected")
    });
    assert!(
        changes.try_recv().is_err(),
        "closing on purpose tells nothing"
    );
    sg_server.cut_all(false);
    rm.configure(&sg, "Mac", false, master).unwrap();
}
