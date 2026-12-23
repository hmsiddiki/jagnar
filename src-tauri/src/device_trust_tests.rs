//! Device approval (PLAN-ACCOUNT-DEVICES 4) against a fake account site that keeps the same rules as jagnar.com.

use super::*;
use std::sync::{Arc, Mutex};

const UID: &str = "7";

#[derive(Clone, Default)]
struct Kept {
    name: String,
    sign: String,
    seal: String,
    by: Option<By>,
    at: i64,
}

#[derive(Default)]
struct Account {
    rows: Vec<(String, Kept)>,
}

impl Account {
    fn list(&self, me: &str) -> Value {
        Value::Array(
            self.rows
                .iter()
                .map(|(id, k)| {
                    json!({
                        "id": id, "name": k.name, "this": id == me, "signKey": k.sign, "sealKey": k.seal,
                        "approvedBy": k.by.as_ref().map(|b| json!({"device": b.device, "key": b.key, "signature": b.signature})),
                        "approvedAt": if k.by.is_some() { k.at } else { 0 },
                    })
                })
                .collect(),
        )
    }

    fn row(&mut self, id: &str) -> Option<&mut Kept> {
        self.rows.iter_mut().find(|(i, _)| i == id).map(|(_, k)| k)
    }
}

struct Fake {
    acct: Arc<Mutex<Account>>,
    me: String,
}

impl Site for Fake {
    fn devices(&self) -> Result<Value, String> {
        Ok(self.acct.lock().unwrap().list(&self.me))
    }

    // The site's rules (authenticate/inc/devices.php): the approver must be approved, or approve itself while no
    // device is; the signature must check out.
    fn approve(&self, id: &str, at: i64, signature: &str) -> Result<Value, String> {
        let mut a = self.acct.lock().unwrap();
        let none = a.rows.iter().all(|(_, k)| k.by.is_none());
        let by = a.row(&self.me).cloned().ok_or("no approver")?;
        let target = a.row(id).cloned().ok_or("no device")?;
        if id == self.me && !none {
            return Err("Approve this device from one of your other devices.".into());
        }
        if id != self.me && by.by.is_none() {
            return Err("This device is not approved itself yet.".into());
        }
        let msg = approval_message(UID, &target.sign, &target.seal, at);
        if !verify(&by.sign, msg.as_bytes(), signature) {
            return Err("The approval signature does not match.".into());
        }
        let t = a.row(id).unwrap();
        t.by = Some(By {
            device: self.me.clone(),
            key: by.sign.clone(),
            signature: signature.into(),
        });
        t.at = at;
        Ok(a.list(&self.me))
    }

    fn user_id(&self) -> Result<String, String> {
        Ok(UID.into())
    }
}

struct Machine {
    db: Db,
    dir: tempfile::TempDir,
    keys: DeviceKeys,
    site: Fake,
}

impl Machine {
    fn new(acct: &Arc<Mutex<Account>>, id: &str, name: &str) -> Self {
        let keys = DeviceKeys::for_test();
        let p = keys.public();
        acct.lock().unwrap().rows.push((
            id.into(),
            Kept {
                name: name.into(),
                sign: p.sign_key,
                seal: p.seal_key,
                ..Default::default()
            },
        ));
        Machine {
            db: Db::open_in_memory().unwrap(),
            dir: tempfile::tempdir().unwrap(),
            keys,
            site: Fake {
                acct: acct.clone(),
                me: id.into(),
            },
        }
    }

    fn with<R>(&self, f: impl FnOnce(&Ctx) -> R) -> R {
        let tell = |_: &Value| {};
        f(&Ctx {
            db: &self.db,
            dir: self.dir.path(),
            site: &self.site,
            keys: &self.keys,
            tell: &tell,
        })
    }

    fn check(&self) -> Look {
        self.with(check).unwrap()
    }

    fn open_cards(&self) -> Vec<crate::inbox::InboxItem> {
        crate::inbox::list(&self.db)
            .unwrap()
            .into_iter()
            .filter(|i| {
                i.status == "open" && i.key.as_deref().is_some_and(|k| k.starts_with(ASK_KEY))
            })
            .collect()
    }

    fn waiting(&self) -> Option<crate::inbox::InboxItem> {
        crate::inbox::list(&self.db)
            .unwrap()
            .into_iter()
            .find(|i| i.key.as_deref() == Some(WAIT_KEY))
    }

    fn answer(&self, card: &crate::inbox::InboxItem, choice: &str) {
        let done = crate::inbox::answer(&self.db, &card.id, &json!({"choice": choice}), "test")
            .unwrap()
            .unwrap();
        assert!(self.with(|c| answered(c, &done)));
    }

    fn trust(&self) -> Trust {
        Trust::read(self.dir.path())
    }

    fn sign(&self) -> String {
        self.keys.public().sign_key
    }
}

#[test]
fn the_first_device_approves_itself_and_a_new_one_is_approved_once_from_it() {
    let acct = Arc::new(Mutex::new(Account::default()));
    let mac = Machine::new(&acct, "s-000000000001", "Mac");
    let seen = mac.check();
    assert!(seen.approved, "the first device approves itself");
    assert!(acct.lock().unwrap().rows[0].1.by.is_some());
    assert!(mac.waiting().is_none() && mac.open_cards().is_empty());

    let zorin = Machine::new(&acct, "s-000000000002", "Zorin");
    let z = zorin.check();
    assert!(
        !z.approved && !z.approve_self,
        "a second device does not approve itself"
    );
    let wait = zorin
        .waiting()
        .expect("the new device shows its waiting line");
    let zp = zorin.keys.public();
    let zcode = code(&zp.sign_key, &zp.seal_key);
    assert!(wait.text.contains(&zcode));

    mac.check();
    let cards = mac.open_cards();
    assert_eq!(cards.len(), 1, "one card on the approved device");
    assert!(cards[0].title.starts_with("Zorin signed in"));
    assert!(
        cards[0].text.contains(&zcode),
        "the card shows the same code"
    );
    mac.check();
    assert_eq!(mac.open_cards().len(), 1, "asked once, not again");

    mac.answer(&cards[0], "yes");
    assert!(mac.trust().keys.contains_key(&zorin.sign()));
    let z = zorin.check();
    assert!(z.approved, "the new device finds itself approved");
    assert!(
        zorin.trust().keys.contains_key(&mac.sign()),
        "and trusts the chain that approved it"
    );
    assert!(zorin.waiting().is_none(), "its waiting line goes");
    mac.check();
    assert!(mac.open_cards().is_empty());

    // A third device approved from Zorin is trusted on the Mac by the signatures alone, without a card.
    let win = Machine::new(&acct, "s-000000000003", "Windows");
    win.check();
    zorin.check();
    let card = zorin.open_cards().pop().expect("Zorin, approved, asks too");
    zorin.answer(&card, "yes");
    let m = mac.check();
    assert!(m.ask.is_empty() && mac.open_cards().is_empty());
    assert!(mac.trust().keys.contains_key(&win.sign()));
    let w = win.check();
    assert!(w.approved);
    let wt = win.trust();
    assert!(
        wt.keys.contains_key(&zorin.sign()) && wt.keys.contains_key(&mac.sign()),
        "the whole chain, down to the first device"
    );
}

#[test]
fn the_site_alone_cannot_add_a_device() {
    let acct = Arc::new(Mutex::new(Account::default()));
    let mac = Machine::new(&acct, "s-000000000001", "Mac");
    mac.check();
    // A broken-into site writes a device approving itself, and one approved by a key of its own.
    let bad = DeviceKeys::for_test();
    let other = DeviceKeys::for_test();
    let (bp, op) = (bad.public(), other.public());
    {
        let mut a = acct.lock().unwrap();
        let at = 1_800_000_000;
        let self_sig = bad.sign(approval_message(UID, &bp.sign_key, &bp.seal_key, at).as_bytes());
        a.rows.push((
            "s-0000000000aa".into(),
            Kept {
                name: "Intruder".into(),
                sign: bp.sign_key.clone(),
                seal: bp.seal_key.clone(),
                by: Some(By {
                    device: "s-0000000000aa".into(),
                    key: bp.sign_key.clone(),
                    signature: self_sig,
                }),
                at,
            },
        ));
        let sig = bad.sign(approval_message(UID, &op.sign_key, &op.seal_key, at).as_bytes());
        a.rows.push((
            "s-0000000000bb".into(),
            Kept {
                name: "Second".into(),
                sign: op.sign_key.clone(),
                seal: op.seal_key.clone(),
                by: Some(By {
                    device: "s-0000000000aa".into(),
                    key: bp.sign_key.clone(),
                    signature: sig,
                }),
                at,
            },
        ));
        // And claims the Mac approved a third, with a signature the Mac never made.
        let third = DeviceKeys::for_test().public();
        a.rows.push((
            "s-0000000000cc".into(),
            Kept {
                name: "Third".into(),
                sign: third.sign_key,
                seal: third.seal_key,
                by: Some(By {
                    device: "s-000000000001".into(),
                    key: mac.sign(),
                    signature: other.sign(b"forged"),
                }),
                at,
            },
        ));
    }
    let seen = mac.check();
    let t = mac.trust();
    assert!(t.keys.is_empty(), "none of them is trusted");
    assert_eq!(seen.ask.len(), 3, "each one is put to the owner instead");
    assert_eq!(mac.open_cards().len(), 3);

    // No is remembered: not asked again.
    let card = mac
        .open_cards()
        .into_iter()
        .find(|c| c.title.starts_with("Intruder"))
        .unwrap();
    mac.answer(&card, "no");
    mac.check();
    assert!(mac.trust().declined.contains(&bp.sign_key));
    assert!(
        mac.open_cards()
            .iter()
            .all(|c| !c.title.starts_with("Intruder"))
    );
    assert!(!mac.trust().keys.contains_key(&bp.sign_key));
}

#[test]
fn trust_stays_when_the_site_drops_an_approval_and_a_new_key_starts_over() {
    let acct = Arc::new(Mutex::new(Account::default()));
    let mac = Machine::new(&acct, "s-000000000001", "Mac");
    mac.check();
    let zorin = Machine::new(&acct, "s-000000000002", "Zorin");
    zorin.check();
    mac.check();
    mac.answer(&mac.open_cards()[0], "yes");
    zorin.check();
    acct.lock().unwrap().row("s-000000000002").unwrap().by = None;
    let m = mac.check();
    assert!(m.ask.is_empty(), "a key this device approved stays trusted");

    // A trust file of another device key (a copied data folder) starts over.
    let mut t = mac.trust();
    t = t.for_("someone-else", UID);
    assert!(t.keys.is_empty() && t.me == "someone-else");
    // So does another account.
    let t = mac.trust().for_(&mac.sign(), "8");
    assert!(t.keys.is_empty());
}

#[test]
fn an_approval_for_another_account_does_not_count() {
    let mac = DeviceKeys::for_test();
    let new = DeviceKeys::for_test();
    let (mp, np) = (mac.public(), new.public());
    let row = |id: &str, p: &crate::device_keys::DevicePublic, by: Option<By>, this: bool| Row {
        id: id.into(),
        name: String::new(),
        sign_key: p.sign_key.clone(),
        seal_key: p.seal_key.clone(),
        approved_by: by,
        approved_at: 5,
        this,
    };
    let self_by = By {
        device: "s-1".into(),
        key: mp.sign_key.clone(),
        signature: mac.sign(approval_message(UID, &mp.sign_key, &mp.seal_key, 5).as_bytes()),
    };
    let wrong = By {
        device: "s-1".into(),
        key: mp.sign_key.clone(),
        signature: mac.sign(approval_message("8", &np.sign_key, &np.seal_key, 5).as_bytes()),
    };
    let rows = vec![
        row("s-1", &mp, Some(self_by), true),
        row("s-2", &np, Some(wrong), false),
    ];
    let mut t = Trust {
        me: mp.sign_key.clone(),
        uid: UID.into(),
        ..Default::default()
    };
    let seen = look(&mut t, &rows);
    assert!(seen.approved);
    assert!(t.keys.is_empty(), "signed for another account: not trusted");
    assert_eq!(seen.ask.len(), 1);
}

#[test]
fn the_code_is_six_digits_and_follows_the_keys() {
    let c = code("a", "b");
    assert_eq!(c.len(), 7);
    assert_eq!(c, code(" a ", "b"));
    assert_ne!(c, code("a", "c"));
}

/// PLAN-ACCOUNT-DEVICES 11: a device signed out of the account (its row gone from the list) loses its approval at the
/// next look; the others stay; signed in again with the same keys, it is asked about again.
#[test]
fn a_signed_out_device_loses_its_approval_and_the_others_stay() {
    let acct = Arc::new(Mutex::new(Account::default()));
    let mac = Machine::new(&acct, "s-000000000001", "Mac");
    mac.check();
    let zorin = Machine::new(&acct, "s-000000000002", "Zorin");
    let laptop = Machine::new(&acct, "s-000000000003", "Laptop");
    zorin.check();
    laptop.check();
    mac.check();
    for c in mac.open_cards() {
        mac.answer(&c, "yes");
    }
    mac.check();
    assert!(mac.trust().peer(&zorin.sign()).is_some());
    assert!(mac.trust().peer(&laptop.sign()).is_some());

    // Zorin is signed out on the website: its row leaves the list.
    let kept = {
        let mut a = acct.lock().unwrap();
        let i = a
            .rows
            .iter()
            .position(|(id, _)| id == "s-000000000002")
            .unwrap();
        a.rows.remove(i).1
    };
    let seen = mac.check();
    assert!(seen.changed);
    let t = mac.trust();
    assert!(t.peer(&zorin.sign()).is_none());
    assert!(!t.keys.contains_key(&zorin.sign()), "its approval went");
    assert!(
        t.peer(&laptop.sign()).is_some(),
        "a device still on the list stays"
    );

    // Signed in again with the same keys (no approval on the site any more): asked about again.
    acct.lock().unwrap().rows.push((
        "s-000000000004".into(),
        Kept {
            by: None,
            at: 0,
            ..kept
        },
    ));
    let seen = mac.check();
    assert_eq!(seen.ask.len(), 1);
    assert_eq!(seen.ask[0].sign_key, zorin.sign());
    assert!(mac.trust().peer(&zorin.sign()).is_none());
}

/// PLAN-ACCOUNT-DEVICES 11: the device that approved this one is signed out: this one stays approved (no waiting line)
/// and may still approve, but the signed-out key approves nothing new.
#[test]
fn a_device_stays_approved_when_its_approver_signs_out() {
    let acct = Arc::new(Mutex::new(Account::default()));
    let mac = Machine::new(&acct, "s-000000000001", "Mac");
    mac.check();
    let zorin = Machine::new(&acct, "s-000000000002", "Zorin");
    zorin.check();
    mac.check();
    mac.answer(&mac.open_cards()[0], "yes");
    assert!(zorin.check().approved);
    assert_eq!(zorin.trust().approver, mac.sign());

    // The Mac signs out; it still holds its key and signs a stranger's keys.
    let stranger = DeviceKeys::for_test();
    let sp = stranger.public();
    {
        let mut a = acct.lock().unwrap();
        a.rows.retain(|(id, _)| id != "s-000000000001");
        let mut k = Kept {
            name: "Stranger".into(),
            sign: sp.sign_key.clone(),
            seal: sp.seal_key.clone(),
            at: 200,
            ..Default::default()
        };
        let r = Row {
            id: "s-000000000009".into(),
            name: k.name.clone(),
            sign_key: k.sign.clone(),
            seal_key: k.seal.clone(),
            approved_by: None,
            approved_at: 200,
            this: false,
        };
        k.by = Some(By {
            device: "s-000000000001".into(),
            key: mac.sign(),
            signature: sign_approval(&mac.keys, UID, &r, 200),
        });
        a.rows.push(("s-000000000009".into(), k));
    }
    let seen = zorin.check();
    assert!(seen.approved, "still approved");
    assert!(zorin.waiting().is_none_or(|w| w.status != "open"));
    assert!(!zorin.trust().keys.contains_key(&mac.sign()));
    assert!(
        !zorin.trust().trusts(&sp.sign_key),
        "a signed-out key approves nothing new"
    );
    assert_eq!(seen.ask.len(), 1, "the stranger is only asked about");
}

/// PLAN-ACCOUNT-DEVICES 11: an answer that does not have this device on it takes no approval away.
#[test]
fn a_list_without_this_device_takes_nothing_away() {
    let acct = Arc::new(Mutex::new(Account::default()));
    let mac = Machine::new(&acct, "s-000000000001", "Mac");
    mac.check();
    let zorin = Machine::new(&acct, "s-000000000002", "Zorin");
    zorin.check();
    mac.check();
    mac.answer(&mac.open_cards()[0], "yes");
    mac.check();
    let mut t = mac.trust();
    look(&mut t, &[]);
    assert!(t.keys.contains_key(&zorin.sign()));
    assert!(t.listed.is_empty() && t.peer(&zorin.sign()).is_none());
}
