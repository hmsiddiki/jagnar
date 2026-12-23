use super::*;
use crate::device_trust::Known;
use crate::relay_client::{RelayMaster, open_account_device};
use std::path::Path;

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

fn ask_from(k: &DeviceKeys, from: &str, to: &str, nonce: &str, at: i64) -> Vec<u8> {
    serde_json::to_vec(&Ask {
        t: ASK.into(),
        from: from.into(),
        to: to.into(),
        nonce: nonce.into(),
        at,
        sig: k.sign(ask_message(from, to, nonce, at).as_bytes()),
    })
    .unwrap()
}

#[test]
fn an_ask_is_answered_only_for_a_trusted_device_signed_and_fresh() {
    let zorin = DeviceKeys::for_test();
    let mac = DeviceKeys::for_test();
    let stranger = DeviceKeys::for_test();
    let trust = trust_for(&zorin, &[("s-2", "Mac", &mac)]);
    let (z, m, s) = (
        zorin.public().sign_key,
        mac.public().sign_key,
        stranger.public().sign_key,
    );
    let t = now();

    // The Mac's ask: answered, and the answer is Zorin's, for this ask, with its port.
    let reply = answer(&ask_from(&mac, &m, &z, "n1", t), &zorin, &trust, 47444, t).unwrap();
    assert_eq!(heard(&reply, &m, &z, "n1", t), Some(47444));
    // Not for another ask, not as somebody else's answer, not long after.
    assert_eq!(heard(&reply, &m, &z, "n2", t), None);
    assert_eq!(heard(&reply, &m, &s, "n1", t), None);
    assert_eq!(heard(&reply, &m, &z, "n1", t + 3600), None);

    // A device Zorin does not trust gets no answer, even signed by itself.
    assert!(
        answer(
            &ask_from(&stranger, &s, &z, "n1", t),
            &zorin,
            &trust,
            47444,
            t
        )
        .is_none()
    );
    // Naming the Mac without its signing key: no answer.
    assert!(
        answer(
            &ask_from(&stranger, &m, &z, "n1", t),
            &zorin,
            &trust,
            47444,
            t
        )
        .is_none()
    );
    // An old ask sent again: no answer.
    assert!(
        answer(
            &ask_from(&mac, &m, &z, "n1", t - 600),
            &zorin,
            &trust,
            47444,
            t
        )
        .is_none()
    );
    // An ask for another device: no answer.
    assert!(answer(&ask_from(&mac, &m, &s, "n1", t), &zorin, &trust, 47444, t).is_none());
    // Not an ask at all.
    assert!(answer(b"hello", &zorin, &trust, 47444, t).is_none());

    // An answer made up by somebody else in Zorin's name does not count.
    let fake = serde_json::to_vec(&Here {
        t: HERE.into(),
        from: z.clone(),
        to: m.clone(),
        nonce: "n1".into(),
        port: 47444,
        at: t,
        sig: stranger.sign(here_message(&z, &m, "n1", 47444, t).as_bytes()),
    })
    .unwrap();
    assert_eq!(heard(&fake, &m, &z, "n1", t), None);
}

/// Zorin (the master) and the Mac as two approved devices of one account, each with its own data folder.
struct Pair {
    zorin: Arc<DeviceKeys>,
    mac: Arc<DeviceKeys>,
    zorin_dir: tempfile::TempDir,
    mac_dir: tempfile::TempDir,
    rm: Arc<RelayMaster>,
    master: Arc<crate::master::Master>,
}

fn pair(relay: &str, before_start: impl FnOnce(&RelayMaster)) -> Pair {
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
    let master = crate::master::Master::open(zorin_dir.path())
        .unwrap()
        .shared();
    let rm = RelayMaster::open(zorin_dir.path());
    rm.use_device_keys(zorin.clone());
    before_start(&rm);
    rm.configure(relay, "Zorin", true, master.clone()).unwrap();
    Pair {
        zorin,
        mac,
        zorin_dir,
        mac_dir,
        rm,
        master,
    }
}

fn ask(c: &mut crate::relay_client::Conversation, id: u64, path: &Path) -> serde_json::Value {
    c.send_line(
        &serde_json::json!({"id": id, "cmd": "projects_add", "args": {"path": path.to_string_lossy()}})
            .to_string(),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no answer");
        if let Some(line) = c.poll_line().unwrap() {
            let v: serde_json::Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                return v;
            }
        }
    }
}

fn wait_for(what: &str, secs: u64, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The relay cannot be reached at all (nothing listens at its address), yet the Mac opens Zorin by its id on the
/// account: Zorin answers on the home network, the link is proven by both device keys and a real command answers. A
/// device Zorin did not approve gets no answer at home (and no relay either), and a device that holds the Mac's sealing
/// key but not its signing key is refused before any line passes.
#[test]
fn two_account_devices_link_at_home_with_no_relay() {
    let dead_relay = "ws://127.0.0.1:9";
    let p = pair(dead_relay, |_| {});
    let project = tempfile::Builder::new()
        .prefix("homemarker")
        .tempdir()
        .unwrap();
    // Zorin listens a moment after its start.
    let mut c = {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match open_account_device(p.mac_dir.path(), dead_relay, &p.mac, "s-1") {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no home link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    assert!(c.is_home());
    let v = ask(&mut c, 1, project.path());
    assert!(v["ok"]["id"].is_string(), "{v}");
    assert!(v.to_string().contains("homemarker"), "{v}");
    let sessions = p.rm.status().sessions;
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert!(sessions[0].direct && sessions[0].device == "Mac");
    assert!(
        p.rm.activity()
            .iter()
            .any(|a| a.device == "Mac" && a.what == "projects_add")
    );
    assert!(!p.rm.status().connected, "the relay was never reached");

    // A signed-in device Zorin never approved, though it trusts Zorin itself: nothing answers it at home, and the
    // relay is down, so it cannot open Zorin.
    let fresh = DeviceKeys::for_test();
    let fresh_dir = tempfile::tempdir().unwrap();
    trust_for(&fresh, &[("s-1", "Zorin", &p.zorin)])
        .write(fresh_dir.path())
        .unwrap();
    let zsign = p.zorin.public().sign_key;
    assert!(find(&fresh, &zsign, FIND_WAIT).is_none());
    assert!(open_account_device(fresh_dir.path(), dead_relay, &fresh, "s-1").is_err());

    // A device with the Mac's sealing key that signs with its own key: the link opens, its proof fails, and Zorin
    // hangs up before any line passes.
    let addr = find(&p.mac, &zsign, FIND_WAIT).expect("Zorin answers the Mac");
    let forger = DeviceKeys::for_test().with_seal_of(&p.mac);
    let msign = p.mac.public().sign_key;
    {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut s = &stream;
        let mine = random_bytes::<16>().unwrap();
        let hn = b64(&mine);
        let hello = Hello {
            pairing: format!("{ACCOUNT}{msign}"),
            session: 0,
            nonce: hn.clone(),
            device: zsign.clone(),
        };
        crate::direct::write_frame(&mut s, serde_json::to_string(&hello).unwrap().as_bytes())
            .unwrap();
        let back: HelloBack =
            serde_json::from_slice(&crate::direct::read_frame(&mut s, HELLO_MAX).unwrap()).unwrap();
        let key = forger
            .link_key(&p.zorin.public().seal_key, LINK_CONTEXT)
            .unwrap();
        let theirs = unb64(&back.nonce).unwrap();
        let mut out = Session::new(&key, &mine, &theirs, false).unwrap();
        let sig =
            forger.sign(proof_message("handler", &hn, &back.nonce, &msign, &zsign).as_bytes());
        crate::direct::write_frame(
            &mut s,
            &out.seal(format!("{PROOF}{sig}").as_bytes()).unwrap(),
        )
        .unwrap();
        let _ = crate::direct::write_frame(
            &mut s,
            &out.seal(br#"{"id":9,"cmd":"projects_list","args":{}}"#)
                .unwrap(),
        );
        assert!(
            crate::direct::read_frame(&mut s, HELLO_MAX).is_err(),
            "the forged link was answered"
        );
    }
    assert!(
        !p.rm.activity().iter().any(|a| a.what == "projects_list"),
        "a line passed before the proof"
    );
    assert_eq!(p.rm.status().sessions.len(), 1);

    // Closing the conversation ends Zorin's home session (nothing else carries it).
    c.close();
    wait_for("the home session ended", 10, || {
        p.rm.status().sessions.is_empty()
    });

    // The window's way in (an account entry on This PC's master, remote.rs Transport::Account) takes the same road:
    // the connection answers calls with no relay and shows as direct; disconnecting ends Zorin's session.
    let remotes = crate::remote::Remotes::default();
    let (dir, mac) = (p.mac_dir.path().to_path_buf(), p.mac.clone());
    let opener: crate::remote::AccountOpener =
        Arc::new(move || open_account_device(&dir, dead_relay, &mac, "s-1"));
    remotes
        .connect(
            Arc::new(|_| {}),
            "account-s-1",
            crate::remote::Transport::Account(opener),
        )
        .unwrap();
    let got =
        remotes
            .get("account-s-1")
            .unwrap()
            .call("projects_list", serde_json::json!({}), None);
    assert!(got.is_ok(), "{got:?}");
    assert!(remotes.is_direct("account-s-1"));
    remotes.disconnect("account-s-1");
    wait_for("the window's home session ended", 10, || {
        p.rm.status().sessions.is_empty()
    });
    p.rm.configure(dead_relay, "Zorin", false, p.master.clone())
        .unwrap();
    drop(p.zorin_dir);
}

/// Zorin does not answer on the home network (as when the network drops broadcasts): the Mac opens it through the
/// relay, and the session then takes a direct link inside it, proven by the device keys again; when that link ends the
/// session goes on over the relay with nothing lost.
#[test]
fn an_account_session_on_the_relay_takes_a_direct_link_and_falls_back() {
    let (relay, _server) = crate::relay_server::start_local_relay(
        crate::relay_wire::PING_EVERY,
        crate::relay_wire::SILENT,
    )
    .unwrap();
    let p = pair(&relay, |rm| rm.not_on_home_network());
    let project = tempfile::tempdir().unwrap();
    let zsign = p.zorin.public().sign_key;
    let mut c = {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match open_account_device(p.mac_dir.path(), &relay, &p.mac, &zsign) {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no account link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    assert!(c.is_home(), "the relay session took no direct link");
    assert!(ask(&mut c, 1, project.path())["ok"]["id"].is_string());
    assert!(p.rm.status().sessions.iter().any(|s| s.direct));

    // The direct link ends: the same conversation goes on over the relay.
    c.end_home_link();
    wait_for("the master saw the direct link end", 10, || {
        !p.rm.status().sessions.iter().any(|s| s.direct)
    });
    assert!(!c.is_home());
    assert!(ask(&mut c, 2, project.path())["ok"]["id"].is_string());
    assert_eq!(p.rm.status().sessions.len(), 1);
    c.close();
    p.rm.configure(&relay, "Zorin", false, p.master.clone())
        .unwrap();
}

/// PLAN-ACCOUNT-DEVICES 11 on the home network: the Mac is signed out of the account, so Zorin cuts its links with the
/// Mac both ways: the home session the Mac opened ends on both sides, and the home session Zorin opened with the Mac
/// reads as cut off and ends on the Mac too.
#[test]
fn a_home_link_is_cut_when_the_device_is_signed_out() {
    let dead_relay = "ws://127.0.0.1:9";
    let p = pair(dead_relay, |_| {});
    // The Mac runs a master too, so Zorin can open it.
    let mac_master = crate::master::Master::open(p.mac_dir.path())
        .unwrap()
        .shared();
    let mac_keys = Arc::new(DeviceKeys::for_test());
    // The Mac's master needs the Mac's own keys: its trust names them.
    trust_for(&mac_keys, &[("s-1", "Zorin", &p.zorin)])
        .write(p.mac_dir.path())
        .unwrap();
    trust_for(&p.zorin, &[("s-2", "Mac", &mac_keys)])
        .write(p.zorin_dir.path())
        .unwrap();
    mac_master.relay.use_device_keys(mac_keys.clone());
    mac_master
        .relay
        .configure(dead_relay, "Mac", true, mac_master.clone())
        .unwrap();
    let open = |f: &dyn Fn() -> Result<crate::relay_client::Conversation, String>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match f() {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no home link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    let project = tempfile::tempdir().unwrap();
    let mut from_mac =
        open(&|| open_account_device(p.mac_dir.path(), dead_relay, &mac_keys, "s-1"));
    let mut to_mac = open(&|| p.rm.open_account_device("s-2"));
    assert!(from_mac.is_home() && to_mac.is_home());
    assert!(ask(&mut from_mac, 1, project.path())["ok"]["id"].is_string());
    assert!(ask(&mut to_mac, 2, project.path())["ok"]["id"].is_string());
    assert!(p.rm.has_account_links());
    assert_eq!(mac_master.relay.status().sessions.len(), 1);

    let msign = mac_keys.public().sign_key;
    let cut = p.rm.cut_account_links(&|k| k != msign);
    assert_eq!(cut.len(), 2, "{cut:?}");
    assert!(
        p.rm.status().sessions.is_empty(),
        "the Mac's home session ended"
    );
    assert_eq!(
        to_mac.poll_line().unwrap_err(),
        crate::relay_client::CUT_OFF
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let ended = loop {
        match from_mac.poll_line() {
            Err(_) => break true,
            Ok(_) if Instant::now() > deadline => break false,
            Ok(_) => {}
        }
    };
    assert!(ended, "the Mac's own home session stayed open");
    wait_for("the Mac's master ended Zorin's session", 10, || {
        mac_master.relay.status().sessions.is_empty()
    });
    assert!(!p.rm.has_account_links());
    mac_master
        .relay
        .configure(dead_relay, "Mac", false, mac_master.clone())
        .unwrap();
    p.rm.configure(dead_relay, "Zorin", false, p.master.clone())
        .unwrap();
}

/// PLAN-ACCOUNT-DEVICES 13: the Mac was signed out on the website while it had no link open, and Zorin's last look at
/// the account was before that. When the Mac (still holding its keys, a lost laptop) opens Zorin again, Zorin looks at
/// the account first and refuses it before any line passes, on the home network and through the relay alike.
#[test]
fn a_device_signed_out_while_no_link_was_open_is_refused_at_once() {
    let (relay, _server) = crate::relay_server::start_local_relay(
        crate::relay_wire::PING_EVERY,
        crate::relay_wire::SILENT,
    )
    .unwrap();
    for at_home in [true, false] {
        let url = if at_home {
            "ws://127.0.0.1:9".to_string()
        } else {
            relay.clone()
        };
        let p = pair(&url, |rm| {
            if !at_home {
                rm.relay_only();
            }
        });
        let open = || open_account_device(p.mac_dir.path(), &url, &p.mac, "s-1");
        // Zorin is up and lets the Mac in while it is one of the account's devices.
        let mut first = {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match open() {
                    Ok(c) => break c,
                    Err(e) => {
                        assert!(Instant::now() < deadline, "no account link: {e}");
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        };
        assert_eq!(first.is_home(), at_home);
        first.close();
        wait_for("the first session ended", 10, || {
            p.rm.status().sessions.is_empty()
        });
        // The fresh look finds the Mac gone from the account's list (signed out on the website).
        let looks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (dir, msign, n) = (
            p.zorin_dir.path().to_path_buf(),
            p.mac.public().sign_key,
            looks.clone(),
        );
        p.rm.on_account_link(Arc::new(move || {
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut t = Trust::read(&dir);
            t.listed.remove(&msign);
            t.write(&dir).unwrap();
        }));
        let again = open();
        assert!(
            again.is_err(),
            "the signed-out Mac was let in (home: {at_home})"
        );
        assert!(looks.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        assert!(p.rm.status().sessions.is_empty());
        p.rm.configure(&url, "Zorin", false, p.master.clone())
            .unwrap();
    }
}

/// PLAN-ACCOUNT-DEVICES 15: signed in means connected. Zorin turns remote access off: the client computer it paired
/// loses its session and cannot open a new one, no pairing code is made, yet the Mac still reaches Zorin, on the home
/// network and (with that off) over the relay. Signed out with the switch off, Zorin's link ends and the Mac gets
/// nothing. A computer never signed in with the switch off keeps no link at all.
#[test]
fn signed_in_devices_reach_each_other_with_remote_access_off_and_pairings_are_refused() {
    let relay = crate::relay_server::start_local().unwrap();
    let p = pair(&relay, |_| {});
    wait_for("Zorin reached the relay", 10, || p.rm.status().connected);
    let code = p.rm.pair_start().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let client = crate::relay_client::pair(&relay, &code, "Client PC", "").unwrap();
    let mut cs = crate::relay_client::open_session(&client).unwrap();

    p.rm.configure(&relay, "Zorin", false, p.master.clone())
        .unwrap();
    assert!(!p.rm.status().enabled);
    // The client's session ends; Zorin links again for the account alone.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match cs.poll_line() {
            Err(_) => break,
            Ok(_) => assert!(
                Instant::now() < deadline,
                "the client's session stayed open"
            ),
        }
    }
    wait_for("Zorin linked with remote access off", 10, || {
        p.rm.status().connected
    });
    assert!(p.rm.is_linked());
    let refused = crate::relay_client::open_session(&client)
        .err()
        .unwrap_or_default();
    assert!(refused.contains("turned off"), "{refused}");
    assert!(p.rm.pair_start().is_err());

    // The Mac at home (a direct link proven by both device keys).
    let project = tempfile::Builder::new()
        .prefix("offmarker")
        .tempdir()
        .unwrap();
    let mut c = open_account_device(p.mac_dir.path(), &relay, &p.mac, "s-1").unwrap();
    assert!(c.is_home());
    let v = ask(&mut c, 1, project.path());
    assert!(v.to_string().contains("offmarker"), "{v}");
    c.close();

    // Another pair with no home answer and no direct road: the Mac's link stays on the relay, remote access off all along.
    let q = pair(&relay, |rm| rm.relay_only());
    q.rm.configure(&relay, "Zorin", false, q.master.clone())
        .unwrap();
    let mut r = {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match open_account_device(q.mac_dir.path(), &relay, &q.mac, "s-1") {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no relay link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    assert!(!r.is_home());
    let v = ask(&mut r, 2, project.path());
    assert!(v["ok"]["id"].is_string(), "{v}");
    r.close();

    // Zorin signed out: its link ends and the Mac reaches nothing.
    crate::device_trust::forget_account(p.zorin_dir.path());
    p.rm.follow_account(p.master.clone());
    assert!(!p.rm.is_linked());
    wait_for("Zorin's link ended", 10, || !p.rm.status().connected);
    assert!(open_account_device(p.mac_dir.path(), &relay, &p.mac, "s-1").is_err());
    // Signed in again: linked again at the next look.
    trust_for(&p.zorin, &[("s-2", "Mac", &p.mac)])
        .write(p.zorin_dir.path())
        .unwrap();
    p.rm.follow_account(p.master.clone());
    wait_for("Zorin linked after signing in", 10, || {
        p.rm.status().connected
    });

    // Never signed in, switch off: no link.
    let none = tempfile::tempdir().unwrap();
    let m = crate::master::Master::open(none.path()).unwrap().shared();
    let rm = RelayMaster::open(none.path());
    rm.use_device_keys(Arc::new(DeviceKeys::for_test()));
    rm.configure(&relay, "Alone", false, m).unwrap();
    assert!(!rm.is_linked());
    std::thread::sleep(Duration::from_millis(500));
    assert!(!rm.status().connected);
    let _ = (&p.zorin, &q.zorin, &q.zorin_dir);
}

/// A pretend jagnar.com for the guard: each listed code is taken once.
struct GuardSite(std::sync::Mutex<Vec<&'static str>>);

impl crate::guard::Checker for GuardSite {
    fn two_step_on(&self) -> Result<bool, String> {
        Ok(true)
    }

    fn verify(&self, code: &str) -> Result<(), String> {
        let mut left = self.0.lock().unwrap();
        match left.iter().position(|c| *c == code) {
            Some(i) => {
                left.remove(i);
                Ok(())
            }
            None => Err("The code is not right (or was used already).".into()),
        }
    }
}

fn send(
    c: &mut crate::relay_client::Conversation,
    id: u64,
    cmd: &str,
    args: serde_json::Value,
) -> serde_json::Value {
    c.send_line(&serde_json::json!({"id": id, "cmd": cmd, "args": args}).to_string())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no answer to {cmd}");
        if let Some(line) = c.poll_line().unwrap() {
            let v: serde_json::Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                return v;
            }
        }
    }
}

fn open_home(p: &Pair, relay: &str) -> crate::relay_client::Conversation {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match open_account_device(p.mac_dir.path(), relay, &p.mac, "s-1") {
            Ok(c) => return c,
            Err(e) => {
                assert!(Instant::now() < deadline, "no home link: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// PLAN-ACCOUNT-DEVICES 17: Zorin guarded ("every connection"): the Mac's commands get "code needed" until it sends a
/// right code over the sealed link; the status is answered before the code; a wrong or reused code is refused; a
/// change from the Mac needs its own right code; a paired computer never changes the guard; with the guard off the
/// Mac comes in with no code.
#[test]
fn a_guarded_machine_asks_the_account_device_for_the_code() {
    use crate::guard::{NEEDED, Who};
    let dead_relay = "ws://127.0.0.1:9";
    let p = pair(dead_relay, |_| {});
    let site = Arc::new(GuardSite(std::sync::Mutex::new(vec!["111111", "222222"])));
    p.master.guard.use_site(site.clone());
    p.master
        .guard
        .set(
            Who::Here,
            &serde_json::json!({"on": true, "mode": "every"}),
            &*site,
        )
        .unwrap();
    let project = tempfile::tempdir().unwrap();

    let mut c = open_home(&p, dead_relay);
    let v = ask(&mut c, 1, project.path());
    assert!(v["err"].as_str().unwrap_or("").starts_with(NEEDED), "{v}");
    let v = send(&mut c, 2, "guard_status", serde_json::json!({}));
    assert_eq!(v["ok"]["on"], true, "{v}");
    let v = send(
        &mut c,
        3,
        "guard_code",
        serde_json::json!({"code": "999999"}),
    );
    assert!(v["err"].is_string(), "{v}");
    assert!(ask(&mut c, 4, project.path())["err"].is_string());
    let v = send(
        &mut c,
        5,
        "guard_code",
        serde_json::json!({"code": "111111"}),
    );
    assert_eq!(v["ok"]["open"], true, "{v}");
    let v = ask(&mut c, 6, project.path());
    assert!(v["ok"]["id"].is_string(), "{v}");
    // Turning it off from the Mac without a code: refused, even after its connection passed.
    let v = send(&mut c, 7, "guard_set", serde_json::json!({"on": false}));
    assert!(v["err"].is_string(), "{v}");
    assert!(p.master.guard.setting().on);
    drop(c);

    // "every": the next connection asks again, and the used code is not taken twice.
    let mut c = open_home(&p, dead_relay);
    let v = send(
        &mut c,
        1,
        "guard_code",
        serde_json::json!({"code": "111111"}),
    );
    assert!(v["err"].is_string(), "{v}");
    assert!(ask(&mut c, 2, project.path())["err"].is_string());

    // A paired computer (someone else's) cannot change it, with a right code or not.
    let paired = crate::master::Peer::Paired("pair-1".into(), std::sync::Weak::new());
    let conn = crate::guard::Conn::default();
    let off = serde_json::json!({"on": false, "code": "222222"});
    let r = p.master.guard_step(&paired, &conn, "guard_set", &off);
    assert!(matches!(r, Some(Err(_))), "{r:?}");
    assert!(p.master.guard.setting().on);

    // From the Mac with a right code: off, and the Mac comes in without one.
    let v = send(&mut c, 3, "guard_set", off);
    assert_eq!(v["ok"]["on"], false, "{v}");
    let v = ask(&mut c, 4, project.path());
    assert!(v["ok"]["id"].is_string(), "{v}");
}
