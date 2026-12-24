//! O1-M tests: devices sharing one stand-in account (it keeps what inc/memory.php keeps, in short).

use super::*;
use crate::memory::{self, Entry};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The model keys a test machine "has" (never the real credential store).
pub(crate) fn keys_for_tests() -> BTreeMap<String, String> {
    BTreeMap::from([("openrouter".to_string(), "sk-test-key".to_string())])
}

#[derive(Default)]
pub(crate) struct Account {
    key_id: String,
    pub(crate) files: BTreeMap<String, (Vec<u8>, i64, String)>,
    requests: BTreeMap<String, (String, Option<Value>)>,
    pub(crate) names: BTreeMap<String, String>,
    signed_out: std::collections::HashSet<String>,
    clock: i64,
    calls: Vec<String>,
}

impl Account {
    /// How many file writes went to a name containing `part`.
    pub(crate) fn calls_matching(&self, part: &str) -> usize {
        self.calls
            .iter()
            .filter(|c| c.contains("PUT memory/files") && c.contains(part))
            .count()
    }
}

/// One device's sign-in to that account.
pub(crate) struct Fake {
    acct: Arc<Mutex<Account>>,
    me: String,
}

fn fail(status: u16, why: &str) -> Result<Value, String> {
    Err(if status == 409 {
        format!("{}{why}", crate::account::KEY_CHANGED)
    } else {
        why.to_string()
    })
}

impl Site for Fake {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let mut a = self.acct.lock().unwrap();
        a.calls.push(format!("{} {method} {path}", self.me));
        if a.signed_out.contains(&self.me) {
            return Err("Signed out by the site: Authentication failed.".into());
        }
        let b = body.cloned().unwrap_or(Value::Null);
        let me = self.me.clone();
        match (method, path) {
            ("GET", "memory") => {
                let files: Vec<Value> = a
                    .files
                    .iter()
                    .map(|(n, (d, at, dev))| {
                        json!({"name": n, "size": d.len(), "at": at, "device": dev,
                            "device_name": a.names.get(dev).cloned().unwrap_or_default(), "device_system": "Windows"})
                    })
                    .collect();
                let requests: Vec<Value> = a
                    .requests
                    .iter()
                    .filter(|(d, (_, ans))| **d != me && ans.is_none())
                    .map(|(d, (p, _))| {
                        json!({"device": d, "name": a.names.get(d).cloned().unwrap_or_default(), "public": p})
                    })
                    .collect();
                let answer = match a.requests.get(&me) {
                    Some((_, Some(ans))) => Some(ans.clone()),
                    _ => None,
                };
                if answer.is_some() {
                    a.requests.remove(&me);
                }
                let asked = a.requests.contains_key(&me);
                Ok(
                    json!({"key_id": a.key_id, "files": files, "requests": requests, "answer": answer, "asked": asked}),
                )
            }
            ("PUT", "memory/key") => {
                let id = b["key_id"].as_str().unwrap_or("").to_string();
                if a.key_id == id {
                    return Ok(json!({}));
                }
                if !a.key_id.is_empty() && b["start_over"] != true {
                    return fail(409, "This account already has a memory key.");
                }
                if b["start_over"] == true {
                    a.files.clear();
                    a.requests.clear();
                }
                a.key_id = id;
                Ok(json!({}))
            }
            ("POST", "memory/key/request") => {
                if a.key_id.is_empty() {
                    return fail(400, "No synced memory yet.");
                }
                a.requests
                    .insert(me, (b["public"].as_str().unwrap_or("").into(), None));
                Ok(json!({}))
            }
            (m, p) if p.starts_with("memory/key/requests/") => {
                let d = p.trim_start_matches("memory/key/requests/").to_string();
                if m == "DELETE" {
                    a.requests.remove(&d);
                    return Ok(json!({}));
                }
                if b["key_id"].as_str() != Some(a.key_id.as_str()) || !a.requests.contains_key(&d) {
                    return fail(400, "That device is not asking any more.");
                }
                a.requests.get_mut(&d).unwrap().1 =
                    Some(json!({"sealed": b["sealed"], "key_id": b["key_id"], "from": me}));
                Ok(json!({}))
            }
            (m, p) if p.starts_with("memory/files/") => {
                let name = p.trim_start_matches("memory/files/").to_string();
                match m {
                    "GET" => a
                        .files
                        .get(&name)
                        .map(|(d, _, _)| json!({"data": B64.encode(d)}))
                        .ok_or_else(|| "No such memory file.".to_string()),
                    "DELETE" => {
                        a.files.remove(&name);
                        Ok(json!({}))
                    }
                    _ => {
                        if a.key_id.is_empty() || b["key_id"].as_str() != Some(a.key_id.as_str()) {
                            return fail(409, "The account's memory key has changed.");
                        }
                        let data = B64.decode(b["data"].as_str().unwrap_or("")).unwrap();
                        assert_eq!(&data[..4], b"QXK1", "only sealed files reach the site");
                        a.clock += 1;
                        let at = a.clock;
                        a.files.insert(name, (data, at, me));
                        Ok(json!({}))
                    }
                }
            }
            _ => fail(404, "No route."),
        }
    }
}

pub(crate) struct Machine {
    pub(crate) db: Db,
    pub(crate) dir: tempfile::TempDir,
    pub(crate) keys: KeyStore,
    site: Fake,
    told: Mutex<Vec<Value>>,
}

impl Machine {
    pub(crate) fn new(acct: &Arc<Mutex<Account>>, device: &str, name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let keys = KeyStore::File(dir.path().join("memory-key.json"));
        acct.lock()
            .unwrap()
            .names
            .insert(device.into(), name.into());
        let db = Db::open_in_memory().unwrap();
        let mut s = Map::new();
        s.insert(
            "memoryDisk".into(),
            json!({"mode": "account", "auto": true}),
        );
        crate::settings::set_many(&db, &s).unwrap();
        Machine {
            db,
            dir,
            keys,
            site: Fake {
                acct: acct.clone(),
                me: device.into(),
            },
            told: Mutex::new(Vec::new()),
        }
    }

    /// Signed out and in again: the account forgets the old sign-in (and its name) and knows this machine by a new one.
    pub(crate) fn sign_in_again(&mut self, device: &str, name: &str) {
        let mut a = self.site.acct.lock().unwrap();
        a.names.remove(&self.site.me);
        a.names.insert(device.into(), name.into());
        self.site.me = device.into();
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&Ctx) -> R) -> R {
        let tell = |v: &Value| self.told.lock().unwrap().push(v.clone());
        f(&Ctx {
            db: &self.db,
            dir: self.dir.path(),
            site: &self.site,
            keys: &self.keys,
            tell: &tell,
        })
    }

    pub(crate) fn on(&self) -> Status {
        mark_on(&self.db);
        self.with(turn_on).unwrap()
    }

    pub(crate) fn look(&self) -> Status {
        self.with(look)
    }

    fn add(&self, title: &str) -> Entry {
        memory::save(
            &self.db,
            &Entry {
                id: String::new(),
                kind: "fact".into(),
                part: "me".into(),
                scope: String::new(),
                title: title.into(),
                body: String::new(),
                tags: String::new(),
                status: "active".into(),
                source: "user".into(),
                created_at: 0,
                updated_at: 0,
                uses: 0,
            },
        )
        .unwrap()
    }

    fn titles(&self) -> Vec<String> {
        let mut t: Vec<String> = memory::list(&self.db, None, true)
            .unwrap()
            .into_iter()
            .map(|e| e.title)
            .collect();
        t.sort();
        t
    }

    fn asked(&self, device: &str) -> Option<crate::inbox::InboxItem> {
        let key = format!("{ASK_KEY}{device}");
        crate::inbox::list(&self.db)
            .unwrap()
            .into_iter()
            .find(|i| i.key.as_deref() == Some(key.as_str()))
    }

    /// Answers this machine's Inbox question about `device`.
    pub(crate) fn say(&self, device: &str, choice: &str) {
        let item = self.asked(device).expect("an Inbox question");
        let done = crate::inbox::answer(&self.db, &item.id, &json!({"choice": choice}), "desktop")
            .unwrap()
            .unwrap();
        assert!(self.with(|c| answered(c, &done)));
    }
}

pub(crate) fn account() -> Arc<Mutex<Account>> {
    Arc::new(Mutex::new(Account::default()))
}

fn writes(a: &Arc<Mutex<Account>>) -> usize {
    a.lock()
        .unwrap()
        .calls
        .iter()
        .filter(|c| c.contains("PUT memory/files"))
        .count()
}

/// The first device makes the key and writes its memory sealed; the second asks, the first says Yes in its Inbox
/// (the codes match), the second takes the key and both have the same memory; after that a change on one reaches
/// the other at its next look, and nothing is written when nothing changed.
#[test]
fn o1m_two_devices_share_memory_through_the_account_with_one_yes() {
    let acct = account();
    let pc = Machine::new(&acct, "s-aaaa0001", "Office PC");
    let laptop = Machine::new(&acct, "s-aaaa0002", "Laptop");
    pc.add("Prefers short answers");
    let st = pc.on();
    assert_eq!(st.state, "ready");
    let key = pc.keys.key().unwrap();
    assert_eq!(
        acct.lock().unwrap().key_id,
        key.id(),
        "the site has the key id, not the key"
    );
    let own = format!("{}.qxm", memory_disk::device(pc.dir.path()).id);
    {
        let a = acct.lock().unwrap();
        let sealed = &a.files[&own].0;
        assert!(
            !String::from_utf8_lossy(sealed).contains("Prefers short answers"),
            "the site cannot read it"
        );
    }

    laptop.add("Uses Zorin");
    let st = laptop.on();
    assert_eq!(st.state, "asking");
    assert_eq!(st.code.len(), 7);
    assert!(laptop.keys.key().is_none());

    // The PC's look puts one question in its Inbox with the same code; looking again does not ask twice.
    pc.look();
    let q = pc.asked("s-aaaa0002").expect("the PC asks its owner");
    assert!(q.title.contains("Laptop"), "{}", q.title);
    assert!(
        q.text.contains(&st.code),
        "the code the laptop shows: {}",
        q.text
    );
    let told = pc.told.lock().unwrap().len();
    pc.look();
    assert_eq!(pc.told.lock().unwrap().len(), told, "told once");
    assert_eq!(
        laptop.look().code,
        st.code,
        "the laptop keeps showing the same code"
    );

    pc.say("s-aaaa0002", "yes");
    let st = laptop.look();
    assert_eq!(st.state, "ready", "{st:?}");
    assert_eq!(laptop.keys.key().unwrap(), key);
    assert!(laptop.keys.asking().is_none());
    assert_eq!(laptop.titles(), vec!["Prefers short answers", "Uses Zorin"]);
    pc.look();
    assert_eq!(pc.titles(), vec!["Prefers short answers", "Uses Zorin"]);
    assert!(
        pc.asked("s-aaaa0002").is_none(),
        "the question went with the request"
    );

    // Quiet now: looks write nothing.
    pc.look();
    laptop.look();
    let before = writes(&acct);
    for _ in 0..3 {
        pc.look();
        laptop.look();
    }
    assert_eq!(writes(&acct), before, "no ping-pong between the devices");

    // A change on the laptop reaches the PC at its next look.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    laptop.add("Works at night");
    laptop.look();
    pc.look();
    assert!(pc.titles().contains(&"Works at night".to_string()));
}

/// No turns the request down; the asking device says so and can ask again; the recovery code is another way in, but
/// only the account's own.
#[test]
fn o1m_no_and_the_recovery_code() {
    let acct = account();
    let pc = Machine::new(&acct, "s-bbbb0001", "PC");
    let mac = Machine::new(&acct, "s-bbbb0002", "Mac");
    pc.on();
    mac.on();
    pc.look();
    pc.say("s-bbbb0002", "no");
    assert_eq!(mac.look().state, "no-answer");
    assert_eq!(mac.with(ask_again).unwrap().state, "asking");

    let wrong = MemKey::new().unwrap().recovery_code();
    assert!(
        mac.with(|c| use_recovery_code(c, &wrong)).is_err(),
        "another key's code"
    );
    let code = pc.with(recovery_code).unwrap();
    assert_eq!(
        mac.with(|c| use_recovery_code(c, &code)).unwrap().state,
        "ready"
    );
    assert_eq!(mac.keys.key(), pc.keys.key());
}

/// Start over on one device: the old files go, the others find out at their next look, ask for the new key by
/// themselves (one note each), and get it after a Yes.
#[test]
fn o1m_start_over_elsewhere_is_followed() {
    let acct = account();
    let pc = Machine::new(&acct, "s-cccc0001", "PC");
    let laptop = Machine::new(&acct, "s-cccc0002", "Laptop");
    pc.add("Kept on the PC");
    pc.on();
    let code = pc.with(recovery_code).unwrap();
    mark_on(&laptop.db);
    laptop.with(|c| use_recovery_code(c, &code)).unwrap();
    let old = pc.keys.key().unwrap();

    let st = pc.with(start_over).unwrap();
    assert_eq!(st.state, "ready");
    assert_ne!(pc.keys.key().unwrap(), old);
    let st = laptop.look();
    assert_eq!(st.state, "asking", "{st:?}");
    assert!(
        crate::inbox::list(&laptop.db)
            .unwrap()
            .iter()
            .any(|i| i.key.as_deref() == Some("memory-key-changed"))
    );
    pc.look();
    pc.say("s-cccc0002", "yes");
    assert_eq!(laptop.look().state, "ready");
    assert_eq!(laptop.keys.key(), pc.keys.key());
    assert_eq!(laptop.titles(), vec!["Kept on the PC"]);
}

/// Deleted on the website: the device keeps its memory and stops (one note); turning it on again starts anew with a
/// new key. Signed out: it says so.
#[test]
fn o1m_deleted_on_the_website_and_signed_out() {
    let acct = account();
    let pc = Machine::new(&acct, "s-dddd0001", "PC");
    pc.add("Mine");
    pc.on();
    let old = pc.keys.key().unwrap();
    {
        let mut a = acct.lock().unwrap();
        a.files.clear();
        a.key_id.clear();
    }
    assert_eq!(pc.look().state, "deleted");
    assert_eq!(pc.titles(), vec!["Mine"], "the device keeps its memory");
    let calls = acct.lock().unwrap().calls.len();
    assert_eq!(pc.look().state, "deleted");
    assert_eq!(acct.lock().unwrap().calls.len(), calls, "stopped: no calls");
    assert_eq!(pc.on().state, "ready");
    assert_ne!(pc.keys.key().unwrap(), old, "a new key");

    acct.lock().unwrap().signed_out.insert("s-dddd0001".into());
    assert_eq!(pc.look().state, "signed-out");
}

/// Not turned on here, or another disk chosen: no look reaches the site.
#[test]
fn o1m_off_means_no_calls() {
    let acct = account();
    let pc = Machine::new(&acct, "s-eeee0001", "PC");
    assert_eq!(pc.look().state, "off", "chosen but never turned on here");
    let mut s = Map::new();
    s.insert("memoryDisk".into(), json!({"mode": "off"}));
    crate::settings::set_many(&pc.db, &s).unwrap();
    assert_eq!(pc.look().state, "off");
    assert!(acct.lock().unwrap().calls.is_empty());
}

/// A restore from a kept version on the account comes back on every device.
#[test]
fn o1m_versions_on_the_account_restore() {
    let acct = account();
    let pc = Machine::new(&acct, "s-ffff0001", "PC");
    pc.add("First");
    pc.on();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    pc.add("Second");
    pc.with(sync).unwrap();
    let v = pc.with(versions).unwrap();
    assert_eq!(v.len(), 1, "the file before the second write");
    pc.with(|c| restore(c, &v[0].name)).unwrap();
    assert_eq!(pc.titles(), vec!["First"]);
}

/// Step 20 of PLAN-ACCOUNT-DEVICES: a Yes that did not go through (the request had run out) says so, and the note stays
/// after the next look (it was cleared with the old questions).
#[test]
fn a_key_that_was_not_handed_over_leaves_a_note_that_stays() {
    let acct = account();
    let pc = Machine::new(&acct, "s-aaaa0001", "Office PC");
    let laptop = Machine::new(&acct, "s-aaaa0002", "Laptop");
    pc.on();
    laptop.on();
    pc.look();
    acct.lock().unwrap().requests.clear();
    pc.say("s-aaaa0002", "yes");
    pc.look();
    pc.look();
    assert!(
        crate::inbox::list(&pc.db)
            .unwrap()
            .iter()
            .any(|i| i.title == "The memory key was not handed over")
    );
}
