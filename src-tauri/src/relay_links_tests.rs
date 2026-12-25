use super::*;
use crate::device_keys::DeviceKeys;
use crate::device_trust::{Known, Trust};
use crate::relay_list::Region;
use crate::relay_wire::{PING_EVERY, SILENT};

/// A trust file as a signed-in device keeps it: `me`, and the devices it trusts and saw on the account's list.
fn trust_for(me: &DeviceKeys, peers: &[(&str, &str, &DeviceKeys)]) -> Trust {
    let mut t = Trust {
        me: me.public().sign_key,
        uid: "7".into(),
        ..Default::default()
    };
    for (id, name, k) in peers {
        let p = k.public();
        t.keys.insert(
            p.sign_key.clone(),
            Known {
                seal: p.seal_key,
                device: id.to_string(),
                name: name.to_string(),
                ..Default::default()
            },
        );
        t.listed.insert(p.sign_key);
    }
    t
}

fn entry(address: &str, country: &str) -> RelayEntry {
    RelayEntry {
        address: address.into(),
        name: country.into(),
        region: Region {
            country: country.into(),
            place: country.into(),
        },
        stopped: false,
    }
}

fn wait_for(what: &str, secs: u64, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn up(rm: &RelayMaster, name: &str) -> bool {
    rm.relay_links()
        .iter()
        .any(|l| l.entry.name == name && l.up)
}

/// Asks the master on `c` to add `path` as a project; answers whether the answer names it.
fn works(c: &mut Conversation, id: u64, path: &Path) -> bool {
    let line = serde_json::json!({"id": id, "cmd": "projects_add", "args": {"path": path.to_string_lossy()}});
    c.send_line(&line.to_string()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(line) = c.poll_line().unwrap() {
            let v: serde_json::Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                return v.to_string().contains("multimarker");
            }
        }
    }
    false
}

fn open_on(relay: &str, mac: &DeviceKeys, zorin: &DeviceKeys) -> Conversation {
    let (sign, seal) = (zorin.public().sign_key, zorin.public().seal_key);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match open_account_session(relay, mac, &sign, &seal) {
            Ok(c) => return c,
            Err(e) => {
                assert!(Instant::now() < deadline, "not reachable on {relay}: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// PLAN-MULTI-RELAY 3: Zorin (Dhaka's time zone) keeps its account side on three relays, nearest first; the
/// Bangladesh relay is down at start, the other two link at once and Zorin is reached on each; once the Bangladesh
/// relay comes up it joins at the next try and is reached there too, and opening goes through the first relay up.
#[test]
fn an_account_device_is_reachable_on_each_of_its_relays_and_one_down_at_start_joins_later() {
    let (sg, _) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (de, de_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let bd = format!("ws://127.0.0.1:{port}");
    let list = vec![entry(&sg, "SG"), entry(&de, "DE"), entry(&bd, "BD")];

    let zorin = Arc::new(DeviceKeys::for_test());
    let mac = Arc::new(DeviceKeys::for_test());
    let zorin_dir = tempfile::tempdir().unwrap();
    let mac_dir = tempfile::tempdir().unwrap();
    trust_for(&zorin, &[("s-2", "Mac", &mac)])
        .write(zorin_dir.path())
        .unwrap();
    trust_for(&mac, &[("s-1", "Zorin", &zorin)])
        .write(mac_dir.path())
        .unwrap();
    let project = tempfile::Builder::new()
        .prefix("multimarker")
        .tempdir()
        .unwrap();

    let master = crate::master::Master::open(zorin_dir.path())
        .unwrap()
        .shared();
    let rm = RelayMaster::open(zorin_dir.path());
    rm.use_device_keys(zorin.clone());
    rm.relay_only();
    rm.use_relays(list.clone(), Some("Asia/Dhaka"));
    // Remote access off: the account side alone, on the Singapore relay (relay.json's, the default here).
    rm.configure(&sg, "Zorin", false, master.clone()).unwrap();

    // Nearest first; relay.json's relay is always kept (its link is the one run keeps, tag 0).
    let links = rm.relay_links();
    let names: Vec<&str> = links.iter().map(|l| l.entry.name.as_str()).collect();
    assert_eq!(names, ["BD", "SG", "DE"]);
    assert_eq!(links[1].tag, 0);
    assert!(links[0].tag != 0 && links[2].tag != 0 && links[0].tag != links[2].tag);

    // The two that are up link at once; the one that is down holds nothing up.
    wait_for("Singapore and Germany link", 10, || {
        up(&rm, "SG") && up(&rm, "DE")
    });
    assert!(!up(&rm, "BD"));
    let mut id = 1;
    for relay in [&sg, &de] {
        let mut c = open_on(relay, &mac, &zorin);
        assert!(works(&mut c, id, project.path()), "no answer on {relay}");
        c.close();
        id += 1;
    }
    // The Bangladesh relay was tried and is tried again.
    assert!(
        rm.relay_links()
            .iter()
            .find(|l| l.entry.name == "BD")
            .unwrap()
            .tries
            >= 1
    );

    // The Bangladesh relay comes up on its address: it joins at the next try and Zorin is reached there too.
    let (_bd, _bd_server) = crate::relay_server::start_local_at(port).unwrap();
    wait_for("Bangladesh joins later", 30, || up(&rm, "BD"));
    let mut c = open_on(&bd, &mac, &zorin);
    assert!(works(&mut c, id, project.path()));
    c.close();
    assert_eq!(rm.open_order(), [bd.clone(), sg.clone(), de.clone()]);

    // The Mac (Berlin's time zone, the same relays) opens Zorin through its first relay up: Germany.
    let mac_master = crate::master::Master::open(mac_dir.path())
        .unwrap()
        .shared();
    let mac_rm = RelayMaster::open(mac_dir.path());
    mac_rm.use_device_keys(mac.clone());
    mac_rm.relay_only();
    mac_rm.use_relays(list, Some("Europe/Berlin"));
    mac_rm.configure(&sg, "Mac", false, mac_master).unwrap();
    wait_for("the Mac links in Germany", 10, || up(&mac_rm, "DE"));
    assert_eq!(mac_rm.open_order()[0], de);
    let connects = || {
        de_server
            .tap
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.contains(r#""t":"connect""#))
            .count()
    };
    let before = connects();
    let mut c = mac_rm.open_account_device("s-1").unwrap();
    assert!(works(&mut c, id + 1, project.path()));
    assert_eq!(
        connects(),
        before + 1,
        "the session did not go through Germany"
    );
    c.close();

    // Signed out: the other relays' links end, relay.json's stays for what remote access says.
    std::fs::remove_file(zorin_dir.path().join("device-trust.json")).ok();
    rm.follow_account(master);
    wait_for("the other links end", 15, || {
        rm.relay_links().iter().all(|l| l.tag == 0 || !l.up)
    });
}

/// PLAN-MULTI-RELAY 4: a call sent again after a move runs once: while it runs the copy is dropped, once answered the
/// answer goes again; answers are kept for a while only, and stream lines or plain text are no calls.
#[test]
fn a_call_sent_again_runs_once_and_its_answer_is_sent_again() {
    let calls = Mutex::new(Calls::default());
    let call = br#"{"id":7,"cmd":"projects_add","args":{"path":"/x"}}"#;
    assert_eq!(Calls::came(&calls, call), None, "a new call runs");
    assert_eq!(
        Calls::came(&calls, call),
        Some(None),
        "a copy while it runs is dropped"
    );
    // A stream line and an answer to another call change nothing.
    Calls::note_answer(&calls, br#"{"event":{"x":1},"stream":"s7"}"#);
    Calls::note_answer(&calls, br#"{"id":8,"ok":true}"#);
    assert_eq!(Calls::came(&calls, call), Some(None));
    let answer = br#"{"id":7,"ok":{"path":"/x"}}"#;
    Calls::note_answer(&calls, answer);
    assert_eq!(Calls::came(&calls, call), Some(Some(answer.to_vec())));
    // An error answer counts too.
    let other = br#"{"id":9,"cmd":"nope","args":{}}"#;
    assert_eq!(Calls::came(&calls, other), None);
    Calls::note_answer(&calls, br#"{"err":"Unknown command","id":9}"#);
    assert!(matches!(Calls::came(&calls, other), Some(Some(_))));
    // Lines that are not calls pass.
    assert_eq!(Calls::came(&calls, RESUMED.as_bytes()), None);
    assert_eq!(Calls::came(&calls, br#"{"stream":"s1","event":1}"#), None);
    // Only the last answers are kept.
    for id in 100..100 + ANSWERS_KEPT as u64 + 5 {
        let line = format!(r#"{{"id":{id},"cmd":"hello","args":{{}}}}"#);
        assert_eq!(Calls::came(&calls, line.as_bytes()), None);
        Calls::note_answer(&calls, format!(r#"{{"id":{id},"ok":1}}"#).as_bytes());
    }
    assert_eq!(
        Calls::came(&calls, call),
        None,
        "an old answer is forgotten"
    );
}

/// PLAN-MULTI-RELAY 4: the Mac (Berlin) works on Zorin (Dhaka) through the window's way in (remote.rs) over the faster
/// relay, calls going all the time; that relay dies mid-session. The session moves to another relay at once:
/// the connection never ends, every call is answered, and Zorin ran each call exactly once (none lost, none run
/// twice), and its session lives on under the new relay with no "disconnected".
#[test]
fn a_session_moves_to_the_next_relay_when_its_relay_dies_and_no_call_is_lost_or_run_twice() {
    let (sg, sg_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (de, de_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (bd, bd_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let list = vec![entry(&sg, "SG"), entry(&de, "DE"), entry(&bd, "BD")];

    let zorin = Arc::new(DeviceKeys::for_test());
    let mac = Arc::new(DeviceKeys::for_test());
    let zorin_dir = tempfile::tempdir().unwrap();
    let mac_dir = tempfile::tempdir().unwrap();
    trust_for(&zorin, &[("s-2", "Mac", &mac)])
        .write(zorin_dir.path())
        .unwrap();
    trust_for(&mac, &[("s-1", "Zorin", &zorin)])
        .write(mac_dir.path())
        .unwrap();
    let project = tempfile::Builder::new()
        .prefix("multimarker")
        .tempdir()
        .unwrap();

    let master = crate::master::Master::open(zorin_dir.path())
        .unwrap()
        .shared();
    let rm = RelayMaster::open(zorin_dir.path());
    rm.use_device_keys(zorin.clone());
    rm.relay_only();
    rm.use_relays(list.clone(), Some("Asia/Dhaka"));
    rm.configure(&sg, "Zorin", false, master.clone()).unwrap();

    let mac_master = crate::master::Master::open(mac_dir.path())
        .unwrap()
        .shared();
    let mac_rm = RelayMaster::open(mac_dir.path());
    mac_rm.use_device_keys(mac.clone());
    mac_rm.relay_only();
    mac_rm.use_relays(list, Some("Europe/Berlin"));
    mac_rm.configure(&sg, "Mac", false, mac_master).unwrap();
    for name in ["SG", "DE", "BD"] {
        wait_for("Zorin links on every relay", 15, || up(&rm, name));
        wait_for("the Mac links on every relay", 15, || up(&mac_rm, name));
    }
    assert_eq!(mac_rm.open_order()[0], de);

    let remotes = Arc::new(crate::remote::Remotes::default());
    let ends = Arc::new(AtomicU64::new(0));
    let opener: crate::remote::AccountOpener = {
        let mac_rm = mac_rm.clone();
        Arc::new(move || mac_rm.open_account_device("s-1"))
    };
    let on_end: crate::remote::OnEnd = {
        let ends = ends.clone();
        Arc::new(move |_| {
            ends.fetch_add(1, Ordering::SeqCst);
        })
    };
    remotes
        .connect(on_end, "zorin", crate::remote::Transport::Account(opener))
        .unwrap();
    let conn = remotes.get("zorin").unwrap();
    // The faster of the best two is kept, which on a busy computer is not always the nearest: the one it opened on dies.
    let first = conn.relay_now().unwrap().name;
    let (first_url, first_server) = match first.as_str() {
        "SG" => (&sg, &sg_server),
        "DE" => (&de, &de_server),
        "BD" => (&bd, &bd_server),
        other => panic!("opened on {other}"),
    };

    // Calls all the time from three threads (a project each: adding one path at once from two threads clashes), 90
    // in all (Zorin's activity shows its last 100 lines).
    const CALLS: u64 = 90;
    let made = Arc::new(AtomicU64::new(0));
    let projects: Vec<_> = (0..3)
        .map(|_| {
            tempfile::Builder::new()
                .prefix("multimarker")
                .tempdir_in(project.path())
                .unwrap()
        })
        .collect();
    let workers: Vec<_> = projects
        .iter()
        .map(|p| {
            let path = p.path().to_string_lossy().to_string();
            let (conn, made) = (conn.clone(), made.clone());
            std::thread::spawn(move || {
                let mut failed = Vec::new();
                while made.fetch_add(1, Ordering::SeqCst) < CALLS {
                    let got = conn.call("projects_add", serde_json::json!({"path": path}), None);
                    match got {
                        Ok(v) if v.to_string().contains("multimarker") => {}
                        other => failed.push(format!("{other:?}")),
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                failed
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(150));

    // Its relay dies.
    first_server.cut_all(true);
    let cut_at = Instant::now();
    wait_for("the session moved off the dead relay", 15, || {
        conn.relay_now().is_some_and(|r| r.name != first)
    });
    let moved_in = cut_at.elapsed();
    for w in workers {
        let failed = w.join().unwrap();
        assert!(
            failed.is_empty(),
            "calls failed across the move: {failed:?}"
        );
    }
    let made = CALLS;
    assert!(
        moved_in < Duration::from_secs(10),
        "moved after {moved_in:?}"
    );
    assert_eq!(ends.load(Ordering::SeqCst), 0, "the connection ended");
    assert!(remotes.get("zorin").is_ok());

    // Zorin ran each call once: as many projects_add as the Mac made, and its session never read "disconnected".
    let activity = rm.activity();
    let ran = activity.iter().filter(|a| a.what == "projects_add").count() as u64;
    assert_eq!(ran, made, "calls made {made}, run {ran}");
    assert!(
        !activity.iter().any(|a| a.what == "disconnected"),
        "{activity:?}"
    );
    // The session is on the relay it moved to: one session, no longer under the dead relay's tag.
    let dead_tag = rm
        .relay_links()
        .iter()
        .find(|l| l.entry.name == first)
        .unwrap()
        .tag;
    let ids = rm.session_ids();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert_ne!(tag_of(ids[0]), dead_tag);
    // The measured table step 5 shows has the three relays, with their round trips; the dead one goes down in it.
    assert_eq!(mac_rm.relay_table().len(), 3);
    wait_for("the Mac timed the relays still up", 10, || {
        mac_rm
            .relay_table()
            .iter()
            .filter(|r| r.name != first)
            .all(|r| r.rtt_ms.is_some())
    });
    wait_for("the Mac sees the dead relay down", 10, || {
        mac_rm
            .relay_table()
            .iter()
            .any(|r| r.name == first && !r.up)
    });
    assert_ne!(&mac_rm.open_order()[0], first_url);

    // Closing on purpose ends Zorin's session at once (no waiting for a move).
    remotes.disconnect("zorin");
    wait_for("Zorin's session ended", 10, || rm.session_ids().is_empty());
    first_server.cut_all(false);
}

/// PLAN-MULTI-RELAY 5: Zorin and the Mac, both signed in to one account, each on its own relays (relay.json's: `sg`).
struct Two {
    rm: Arc<RelayMaster>,
    mac_rm: Arc<RelayMaster>,
    project: tempfile::TempDir,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn two(zorin_list: Vec<RelayEntry>, mac_list: Vec<RelayEntry>, mac_zone: &str, sg: &str) -> Two {
    let zorin = Arc::new(DeviceKeys::for_test());
    let mac = Arc::new(DeviceKeys::for_test());
    let zorin_dir = tempfile::tempdir().unwrap();
    let mac_dir = tempfile::tempdir().unwrap();
    trust_for(&zorin, &[("s-2", "Mac", &mac)])
        .write(zorin_dir.path())
        .unwrap();
    trust_for(&mac, &[("s-1", "Zorin", &zorin)])
        .write(mac_dir.path())
        .unwrap();
    let project = tempfile::Builder::new()
        .prefix("multimarker")
        .tempdir()
        .unwrap();
    let master = crate::master::Master::open(zorin_dir.path())
        .unwrap()
        .shared();
    let rm = RelayMaster::open(zorin_dir.path());
    rm.use_device_keys(zorin);
    rm.relay_only();
    rm.use_relays(zorin_list.clone(), Some("Asia/Dhaka"));
    rm.configure(sg, "Zorin", false, master).unwrap();
    let mac_master = crate::master::Master::open(mac_dir.path())
        .unwrap()
        .shared();
    let mac_rm = RelayMaster::open(mac_dir.path());
    mac_rm.use_device_keys(mac);
    mac_rm.relay_only();
    mac_rm.use_relays(mac_list.clone(), Some(mac_zone));
    mac_rm.configure(sg, "Mac", false, mac_master).unwrap();
    for e in &zorin_list {
        wait_for("Zorin links on its relays", 15, || up(&rm, &e.name));
    }
    for e in &mac_list {
        wait_for("the Mac links on its relays", 15, || up(&mac_rm, &e.name));
    }
    Two {
        rm,
        mac_rm,
        project,
        _dirs: (zorin_dir, mac_dir),
    }
}

/// PLAN-MULTI-RELAY 5: the Mac (Dhaka's time zone: Bangladesh, Singapore, Germany) opens Zorin, which is not on the
/// Bangladesh relay: that try is refused and the next is taken, so Singapore and Germany are raced; Singapore is slow
/// (150 ms a message there), so the session is kept on Germany, carries Zorin's own relay table, and the spare one on
/// Singapore ends quietly (one session on Zorin, one "connected"). With Germany slow instead, Singapore is kept.
#[test]
fn opening_keeps_the_faster_of_the_two_best_relays_the_other_device_is_on() {
    let (sg, sg_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (de, de_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (bd, bd_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let all = vec![entry(&sg, "SG"), entry(&de, "DE"), entry(&bd, "BD")];
    let t = two(
        vec![entry(&sg, "SG"), entry(&de, "DE")],
        all,
        "Asia/Dhaka",
        &sg,
    );
    assert_eq!(t.mac_rm.open_order(), [bd.clone(), sg.clone(), de.clone()]);
    let connects = |r: &crate::relay_server::Relay| {
        r.tap
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.contains(r#""t":"connect""#))
            .count()
    };
    let bd_before = connects(&bd_server);

    sg_server.delay_ms.store(150, Ordering::SeqCst);
    let mut c = t.mac_rm.open_account_device("s-1").unwrap();
    assert_eq!(c.relay_now().unwrap().name, "DE");
    assert_eq!(
        connects(&bd_server),
        bd_before + 1,
        "Bangladesh was not tried"
    );
    // Zorin's table came inside the session: its two relays, measured on its side.
    let (table, rtt) = c.peer_table();
    let mut names: Vec<String> = table.iter().map(|r| r.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["DE", "SG"]);
    assert!(
        rtt.is_some_and(|d| d < Duration::from_millis(300)),
        "{rtt:?}"
    );
    assert!(works(&mut c, 1, t.project.path()));
    wait_for("the spare session ended on Zorin", 10, || {
        t.rm.session_ids().len() == 1
    });
    let activity = t.rm.activity();
    assert_eq!(
        activity.iter().filter(|a| a.what == "connected").count(),
        1,
        "{activity:?}"
    );
    assert!(!activity.iter().any(|a| a.what == "disconnected"));
    c.close();
    wait_for("Zorin's session ended", 10, || {
        t.rm.session_ids().is_empty()
    });

    sg_server.delay_ms.store(0, Ordering::SeqCst);
    de_server.delay_ms.store(150, Ordering::SeqCst);
    let mut c = t.mac_rm.open_account_device("s-1").unwrap();
    assert_eq!(c.relay_now().unwrap().name, "SG");
    assert!(works(&mut c, 2, t.project.path()));
    c.close();
    de_server.delay_ms.store(0, Ordering::SeqCst);
}

/// PLAN-MULTI-RELAY 5: the relay under a session keeps its links (its pings are answered) but loses what the session
/// carries. A call waits past CALL_LATE, so the session asks Zorin for its table at once; that ask, which Zorin used
/// to answer, goes unanswered too, so the relay counts as stalled and the session moves: the call is answered there,
/// the connection never ends, and the window is told the new road (the relay's place).
#[test]
fn a_call_left_unanswered_moves_the_session_although_its_relay_still_answers_pings() {
    let (sg, sg_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (de, de_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (bd, bd_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let all = vec![entry(&sg, "SG"), entry(&de, "DE"), entry(&bd, "BD")];
    let t = two(all.clone(), all, "Europe/Berlin", &sg);

    let remotes = Arc::new(crate::remote::Remotes::default());
    let roads = Arc::new(Mutex::new(Vec::<(String, bool, Option<String>)>::new()));
    {
        let (roads, weak) = (roads.clone(), Arc::downgrade(&remotes));
        remotes.set_on_road(Arc::new(move |id: &str, direct: bool| {
            let place = weak.upgrade().and_then(|r| r.relay_place(id));
            roads.lock().unwrap().push((id.to_string(), direct, place));
        }));
    }
    let ends = Arc::new(AtomicU64::new(0));
    let opener: crate::remote::AccountOpener = {
        let mac_rm = t.mac_rm.clone();
        Arc::new(move || mac_rm.open_account_device("s-1"))
    };
    let on_end: crate::remote::OnEnd = {
        let ends = ends.clone();
        Arc::new(move |_| {
            ends.fetch_add(1, Ordering::SeqCst);
        })
    };
    remotes
        .connect(on_end, "zorin", crate::remote::Transport::Account(opener))
        .unwrap();
    let conn = remotes.get("zorin").unwrap();
    let path = t.project.path().to_string_lossy().to_string();
    let call = || conn.call("projects_add", serde_json::json!({"path": path}), None);
    assert!(call().unwrap().to_string().contains("multimarker"));
    let first = conn.relay_now().unwrap().name;
    assert_eq!(
        remotes.relay_place("zorin").as_deref(),
        Some(first.as_str())
    );
    // Zorin answered an ask already (at the opening, and the first look asks again).
    std::thread::sleep(Duration::from_secs(2));

    let server = match first.as_str() {
        "SG" => &sg_server,
        "DE" => &de_server,
        _ => &bd_server,
    };
    server.drop_data.store(true, Ordering::SeqCst);
    let at = Instant::now();
    let got = call();
    let took = at.elapsed();
    server.drop_data.store(false, Ordering::SeqCst);
    assert!(got.unwrap().to_string().contains("multimarker"));
    let now = conn.relay_now().unwrap().name;
    assert_ne!(now, first, "the session did not move");
    assert!(
        took >= CALL_LATE && took < Duration::from_secs(20),
        "answered after {took:?}"
    );
    assert_eq!(ends.load(Ordering::SeqCst), 0, "the connection ended");
    // The window heard the road: through the relay, at the new relay's place.
    assert!(
        roads
            .lock()
            .unwrap()
            .iter()
            .any(|(id, direct, place)| id == "zorin"
                && !direct
                && place.as_deref() == Some(now.as_str())),
        "{:?}",
        roads.lock().unwrap()
    );
    assert_eq!(remotes.relay_place("zorin").as_deref(), Some(now.as_str()));
    remotes.disconnect("zorin");
    wait_for("Zorin's session ended", 10, || {
        t.rm.session_ids().is_empty()
    });
}

/// PLAN-MULTI-RELAY 6 (seen live: 16 s of a command's output missing after a stall): what Zorin sent into the relay
/// while it swallowed everything is sent again on the next relay after the move, so a terminal's output arrives
/// whole, in order and once.
#[test]
fn output_sent_into_a_stalled_relay_arrives_after_the_move() {
    let (sg, sg_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (de, de_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let (bd, bd_server) = crate::relay_server::start_local_relay(PING_EVERY, SILENT).unwrap();
    let all = vec![entry(&sg, "SG"), entry(&de, "DE"), entry(&bd, "BD")];
    let t = two(all.clone(), all, "Europe/Berlin", &sg);

    let remotes = Arc::new(crate::remote::Remotes::default());
    let opener: crate::remote::AccountOpener = {
        let mac_rm = t.mac_rm.clone();
        Arc::new(move || mac_rm.open_account_device("s-1"))
    };
    remotes
        .connect(
            Arc::new(|_| {}),
            "zorin",
            crate::remote::Transport::Account(opener),
        )
        .unwrap();
    let conn = remotes.get("zorin").unwrap();
    let path = t.project.path().to_string_lossy().to_string();
    let project = conn
        .call("projects_add", serde_json::json!({"path": path}), None)
        .unwrap();
    let text = Arc::new(Mutex::new(String::new()));
    let sink = {
        let text = text.clone();
        crate::sink::Sink::new(move |e: serde_json::Value| {
            if e["kind"] == "data" {
                text.lock()
                    .unwrap()
                    .push_str(e["data"].as_str().unwrap_or(""));
            }
            true
        })
    };
    let term = conn
        .call(
            "term_spawn",
            serde_json::json!({"projectId": project["id"], "shell": "", "cols": 120, "rows": 40}),
            Some(sink),
        )
        .unwrap();
    let typed = "stty -echo; for i in $(seq 1 60); do printf 'tick %d\\n' $i; sleep 0.25; done; echo end-$((6*7))\n";
    conn.call(
        "term_write",
        serde_json::json!({"id": term, "data": typed}),
        None,
    )
    .unwrap();
    wait_for("the ticks began", 10, || {
        text.lock().unwrap().contains("tick 3\r\n")
    });

    let first = conn.relay_now().unwrap().name;
    let server = match first.as_str() {
        "SG" => &sg_server,
        "DE" => &de_server,
        _ => &bd_server,
    };
    server.drop_data.store(true, Ordering::SeqCst);
    // A call waits, so the session checks its road soon and moves; the ticks went on meanwhile.
    std::thread::sleep(Duration::from_secs(2));
    conn.call("projects_list", serde_json::json!({}), None)
        .unwrap();
    server.drop_data.store(false, Ordering::SeqCst);
    assert_ne!(
        conn.relay_now().unwrap().name,
        first,
        "the session did not move"
    );
    wait_for("the command ended", 30, || {
        text.lock().unwrap().contains("end-42")
    });

    let ticks: Vec<u32> = text
        .lock()
        .unwrap()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("tick ")?.parse().ok())
        .collect();
    assert_eq!(ticks, (1..=60).collect::<Vec<u32>>());
    remotes.disconnect("zorin");
}
