//! PLAN-ACCOUNT-DEVICES 8: the phone's account devices against the desktop's own code. The phone compiles the same
//! device_keys.rs, device_trust.rs and relay_client.rs (with `phone_core` set), so first the two builds are held to
//! the same answers for fixed keys (public halves, signatures, link keys, codes, approvals); then a real master (the
//! desktop crate's, without its window) is reached through a local relay over an account link, with no pairing, and a
//! phone the computer does not trust is refused.

use jagnar_phone::device_keys::{DeviceKeys, Keep, load_or_make};
use jagnar_phone::{Master, devices};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// A key pair kept in memory (the same text in both builds' stores).
struct Mem(RefCell<Option<String>>);

impl Mem {
    fn fixed(sign: u8, seal: u8) -> Self {
        let b64 = |b: u8| jagnar_phone::relay::b64(&[b; 32]);
        Mem(RefCell::new(Some(
            json!({"v": 1, "sign": b64(sign), "seal": b64(seal), "computer": ""}).to_string(),
        )))
    }
    fn new() -> Self {
        Mem(RefCell::new(None))
    }
}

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

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_phone_and_the_desktop_give_the_same_keys_signatures_and_codes() {
    use jagnar_lib::device_keys as desk;
    use jagnar_lib::device_trust as desk_trust;
    use jagnar_phone::device_trust as phone_trust;
    let phone: DeviceKeys = load_or_make(&Mem::fixed(1, 2), "").unwrap();
    let mac: desk::DeviceKeys = desk::load_or_make(&Mem::fixed(3, 4), "").unwrap();
    let phone_on_desk: desk::DeviceKeys = desk::load_or_make(&Mem::fixed(1, 2), "").unwrap();
    let mac_on_phone: DeviceKeys = load_or_make(&Mem::fixed(3, 4), "").unwrap();
    let (pp, mp) = (phone.public(), mac.public());
    assert_eq!(pp.sign_key, phone_on_desk.public().sign_key);
    assert_eq!(pp.seal_key, phone_on_desk.public().seal_key);
    assert_eq!(mp.sign_key, mac_on_phone.public().sign_key);
    // Fixed vectors: a change to either build's key making shows here.
    assert_eq!(pp.sign_key, "iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w=");
    assert_eq!(pp.seal_key, "zo060cy2M+x7cMF4FKXHbs0CloUFDTRHRboFhw5YfVk=");

    // The link key the phone makes with the Mac's sealing key is the one the Mac makes with the phone's.
    let context = b"jagnar account link v1";
    let on_phone = phone.link_key(&mp.seal_key, context).unwrap();
    let on_mac = mac.link_key(&pp.seal_key, context).unwrap();
    assert_eq!(on_phone, on_mac);
    assert_eq!(
        hex(&on_phone),
        "568a05f265a9d041ac2b04078c97b1c91eff665cd21b81edf45a2076ec3a338b"
    );

    // Signatures (Ed25519 gives one answer for one key and message) and their checks, both ways.
    let msg = b"jagnar-account-link-v1\nhandler\nAAAA\nBBBB\nme\npeer";
    let sig = phone.sign(msg);
    assert_eq!(sig, phone_on_desk.sign(msg));
    assert!(desk::verify(&pp.sign_key, msg, &sig));
    assert!(jagnar_phone::device_keys::verify(
        &mp.sign_key,
        msg,
        &mac.sign(msg)
    ));

    // The six-digit code and the approval text are the same on both screens.
    assert_eq!(
        phone_trust::code(&pp.sign_key, &pp.seal_key),
        desk_trust::code(&pp.sign_key, &pp.seal_key)
    );
    assert_eq!(
        phone_trust::approval_message("7", &pp.sign_key, &pp.seal_key, 100),
        desk_trust::approval_message("7", &pp.sign_key, &pp.seal_key, 100)
    );
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The account's list as jagnar.com gives it: the Mac approved itself and approved the phone; `stranger` signed in
/// with nobody's approval.
fn site_list(
    mac: &jagnar_lib::device_keys::DeviceKeys,
    phone: &DeviceKeys,
    stranger: &DeviceKeys,
) -> Value {
    use jagnar_lib::device_trust::{Row, sign_approval};
    let row = |id: &str, name: &str, kind: &str, sign: String, seal: String| json!({"id": id, "name": name, "kind": kind, "system": "", "signKey": sign, "sealKey": seal, "seen": 0});
    let approve = |r: &mut Value| {
        let row = Row {
            id: r["id"].as_str().unwrap().into(),
            name: String::new(),
            sign_key: r["signKey"].as_str().unwrap().into(),
            seal_key: r["sealKey"].as_str().unwrap().into(),
            approved_by: None,
            approved_at: 100,
            this: false,
            two_step: false,
        };
        r["approvedAt"] = json!(100);
        r["approvedBy"] = json!({"device": "s-1", "key": mac.public().sign_key, "signature": sign_approval(mac, "7", &row, 100)});
    };
    let (m, p, s) = (mac.public(), phone.public(), stranger.public());
    let mut mac_row = row("s-1", "Mac", "desktop", m.sign_key, m.seal_key);
    let mut phone_row = row("s-2", "Test Phone", "phone", p.sign_key, p.seal_key);
    approve(&mut mac_row);
    approve(&mut phone_row);
    json!([
        mac_row,
        phone_row,
        row("s-3", "Stranger", "phone", s.sign_key, s.seal_key)
    ])
}

fn this(v: &Value, id: &str) -> Value {
    Value::Array(
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let mut r = r.clone();
                r["this"] = json!(r["id"] == id);
                r
            })
            .collect(),
    )
}

#[test]
fn an_approved_phone_reaches_the_mac_over_an_account_link_and_a_stranger_is_refused() {
    use jagnar_lib::device_trust as desk_trust;
    use jagnar_phone::device_trust as phone_trust;
    // Direct links stay on this computer's own address (no firewall question, no other machine reached).
    // SAFETY: set before this test starts any thread; the other test in this file reads no environment.
    unsafe { std::env::set_var("JAGNAR_DIRECT_LOOPBACK", "1") };
    let relay = jagnar_lib::relay_server::start_local().unwrap();
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::Builder::new()
        .prefix("phonemarker")
        .tempdir()
        .unwrap();
    let mac = Arc::new(jagnar_lib::device_keys::load_or_make(&Mem::new(), "").unwrap());
    let phone = Arc::new(load_or_make(&Mem::new(), "").unwrap());
    let stranger = Arc::new(load_or_make(&Mem::new(), "").unwrap());
    let list = site_list(&mac, &phone, &stranger);

    // The Mac's trust, as its five-minute look keeps it in its data folder.
    let mut mt = desk_trust::Trust {
        me: mac.public().sign_key,
        uid: "7".into(),
        ..Default::default()
    };
    let seen = desk_trust::look(&mut mt, &desk_trust::rows(&this(&list, "s-1")));
    assert!(seen.approved);
    mt.write(data.path()).unwrap();
    // The phone's trust, as devices.rs keeps it in the Keystore, once the owner confirmed there that the Mac let it in
    // (PLAN-ACCOUNT-DEVICES 13).
    let mut pt = phone_trust::Trust {
        me: phone.public().sign_key,
        uid: "7".into(),
        confirmed: mac.public().sign_key,
        ..Default::default()
    };
    let seen = phone_trust::look(&mut pt, &phone_trust::rows(&this(&list, "s-2")));
    assert!(seen.approved, "the phone takes the chain that approved it");
    let mine = jagnar_phone::account_list::build(&this(&list, "s-2"), &pt, &[], 1000);
    assert_eq!(
        mine.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
        ["s-2", "s-1"]
    );

    let master = jagnar_lib::master::Master::open(data.path())
        .unwrap()
        .shared();
    let rm = jagnar_lib::relay_client::RelayMaster::open(data.path());
    rm.use_device_keys(mac.clone());
    rm.configure(&relay, "Mac", true, master.clone()).unwrap();
    wait_until("the Mac reaches the relay", || rm.status().connected);

    // The Mac's key reaches the relay just after its welcome: the phone asks until it is there.
    let deadline = Instant::now() + Duration::from_secs(10);
    let (conversation, peer) = loop {
        match devices::open_link(&relay, &phone, &pt, "s-1") {
            Ok(c) => break c,
            Err(e) => {
                assert!(Instant::now() < deadline, "no account link: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    let (tx, changes) = mpsc::channel();
    let m = Master::connect_account(conversation, peer, move |c| {
        let _ = tx.send(c);
    });
    let added = m
        .call(
            "projects_add",
            json!({"path": project.path().to_string_lossy()}),
            None,
        )
        .unwrap();
    assert!(added["id"].is_string(), "{added}");
    let list_now = m.call("projects_list", json!({}), None).unwrap();
    assert!(list_now.to_string().contains("phonemarker"));
    assert!(
        rm.activity()
            .iter()
            .any(|a| a.device == "Test Phone" && a.what == "projects_add")
    );
    // The push token line goes over the account link too (the Mac keeps it by the phone's key).
    m.push_token("tok-phone").unwrap();
    // The Mac offers its address on this network; the phone takes the direct road, proven by both device keys, and
    // calls still work on it.
    assert_eq!(
        changes.recv_timeout(Duration::from_secs(15)),
        Ok(jagnar_phone::Change::Road { direct: true })
    );
    assert!(m.is_direct());
    let direct_on_mac = || rm.status().sessions.iter().any(|s| s.direct);
    wait_until("the Mac answers on the direct link", direct_on_mac);
    let listed = m.call("projects_list", json!({}), None).unwrap();
    assert!(listed.to_string().contains("phonemarker"));
    assert!(m.is_direct(), "the call went over the direct link");
    // The direct link drops: the app is told, and calls go on over the relay.
    m.drop_direct();
    assert_eq!(
        changes.recv_timeout(Duration::from_secs(15)),
        Ok(jagnar_phone::Change::Road { direct: false })
    );
    assert!(!m.is_direct() && m.is_open());
    wait_until("the Mac answers over the relay again", || !direct_on_mac());
    let listed = m.call("projects_list", json!({}), None).unwrap();
    assert!(listed.to_string().contains("phonemarker"));
    m.close();
    assert!(
        changes.try_recv().is_err(),
        "closing on purpose tells nothing"
    );

    // A phone signed in but approved by nobody: the phone side has no trust for the Mac, and the Mac refuses it
    // when it asks anyway.
    let st = phone_trust::Trust {
        me: stranger.public().sign_key,
        uid: "7".into(),
        ..Default::default()
    };
    assert!(devices::open_link(&relay, &stranger, &st, "s-1").is_err());
    let (ms, mseal) = (mac.public().sign_key, mac.public().seal_key);
    assert!(
        jagnar_phone::relay_client::open_account_session(&relay, &stranger, &ms, &mseal).is_err()
    );
    // Another device's id, or this phone's own: nothing to open.
    assert!(devices::open_link(&relay, &phone, &pt, "s-3").is_err());
    assert!(devices::open_link(&relay, &phone, &pt, "s-2").is_err());
    rm.configure(&relay, "Mac", false, master).unwrap();
}
