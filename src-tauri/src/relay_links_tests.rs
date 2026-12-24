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
