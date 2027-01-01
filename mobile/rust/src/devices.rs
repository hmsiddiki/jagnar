//! PLAN-ACCOUNT-DEVICES 8: the phone joins the account's devices the same way a computer does.
//!
//! - The phone has its own device keys (device_keys.rs, the desktop's file): made once, the private halves kept in the
//!   Android Keystore with the sign-in (the app hands them in at start and writes back each change, as for the
//!   sign-in), never in a plain file. Its public halves go with its device report (api/account.rs).
//! - It reads the account's device list as a computer does (device_trust.rs `look`): the very first device approves
//!   itself, a new phone shows its own six-digit code until a computer says Yes on its card, and an approved phone
//!   can say Yes to a new device itself. What it trusts is kept in the Keystore too (`device:trust`).
//! - Your devices are the ones it trusts that are on the account's list (account_list.rs), and one opens over a sealed
//!   account link through the relay (relay_client.rs `open_account_session`), with no pairing.

use crate::account_list::{self, Device};
use crate::device_keys::{DeviceKeys, Keep, load_or_make};
use crate::device_trust::{Look, Row, Site, Trust, code, look, rows, sign_approval};
use crate::kept::accounts;
use crate::relay_client::Conversation;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// The prefix of the device's own kept items in the app's secret store.
pub const DEVICE_PREFIX: &str = "device:";
/// The device's key pair (both private halves), kept in the Keystore.
pub const KEY_ITEM: &str = "device:key";
/// What the phone trusts (device_trust.rs `Trust`), kept in the Keystore.
pub const TRUST_ITEM: &str = "device:trust";

/// Where the phone's trust is kept (the Keystore; tests: memory).
pub trait TrustKeep {
    fn read(&self) -> Trust;
    fn write(&self, t: &Trust) -> Result<(), String>;
}

/// What one look at the account's devices comes to, for the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// Your devices: this phone first, then the others it trusts that are on the account's list.
    pub devices: Vec<Device>,
    /// This phone is approved (and trusts its approval): it reaches your computers and may approve others.
    pub approved: bool,
    /// This phone's code (the one the computers' cards show for it), empty when it is not on the list.
    pub code: String,
    /// New devices waiting for a Yes (shown only once this phone is approved).
    pub ask: Vec<Row>,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The trust for this phone's key and the account (asked once, kept while the same sign-in lasts).
fn trust_for(site: &dyn Site, keys: &DeviceKeys, keep: &dyn TrustKeep) -> Result<Trust, String> {
    let me = keys.public().sign_key;
    let kept = keep.read();
    let uid = if kept.me == me && !kept.uid.is_empty() {
        kept.uid.clone()
    } else {
        site.user_id()?
    };
    Ok(kept.for_(&me, &uid))
}

/// One look at the account's devices: approves this phone when it is the account's first device, keeps what it now
/// trusts, and answers the list, its own code and the devices waiting for a Yes.
pub fn refresh(
    site: &dyn Site,
    keys: &DeviceKeys,
    keep: &dyn TrustKeep,
    at: i64,
) -> Result<Seen, String> {
    let mut v = site.devices()?;
    let mut list = rows(&v);
    let mut trust = trust_for(site, keys, keep)?;
    let mut seen: Look = look(&mut trust, &list);
    if seen.approve_self {
        let me = list
            .iter()
            .find(|r| r.this)
            .cloned()
            .ok_or("This phone is not on the account's list.")?;
        v = site.approve(&me.id, at, &sign_approval(keys, &trust.uid, &me, at))?;
        list = rows(&v);
        seen = look(&mut trust, &list);
        seen.changed = true;
    }
    // PLAN-ACCOUNT-DEVICES 16: a device whose sign-in passed the two-step code is approved here with no card; one that
    // fails is tried again at the next look.
    let mut let_in = false;
    for r in std::mem::take(&mut seen.let_in) {
        if let Ok(after) = site.approve(&r.id, at, &sign_approval(keys, &trust.uid, &r, at)) {
            v = after;
            trust.take(&Row {
                approved_at: at,
                ..r
            });
            let_in = true;
        }
    }
    if let_in {
        list = rows(&v);
        seen = look(&mut trust, &list);
        seen.changed = true;
    }
    if seen.changed {
        keep.write(&trust)?;
    }
    let code = list
        .iter()
        .find(|r| r.this && !r.sign_key.is_empty())
        .map(|r| code(&r.sign_key, &r.seal_key))
        .unwrap_or_default();
    Ok(Seen {
        devices: account_list::build(&v, &trust, &[], at),
        approved: seen.approved,
        code,
        // PLAN-ACCOUNT-DEVICES 13: a new phone found itself approved: the device that let it in comes first, as a card
        // the owner confirms here before the phone trusts it.
        ask: seen.confirm.into_iter().chain(seen.ask).collect(),
    })
}

/// The owner answered a new device's card on the phone: Yes signs its keys (as listed now, the same the card showed)
/// and sends the approval; No is remembered and not asked again. Answers the list as it is then.
pub fn answer(
    site: &dyn Site,
    keys: &DeviceKeys,
    keep: &dyn TrustKeep,
    sign_key: &str,
    seal_key: &str,
    yes: bool,
    at: i64,
) -> Result<Seen, String> {
    let list = rows(&site.devices()?);
    let mut trust = trust_for(site, keys, keep)?;
    if !yes {
        trust.declined.insert(sign_key.to_string());
        keep.write(&trust)?;
        return refresh(site, keys, keep, at);
    }
    // PLAN-ACCOUNT-DEVICES 13: the card of the device that let this phone in: Yes takes its approval chain, with no
    // call to the site.
    let mut probe = trust.clone();
    if look(&mut probe, &list)
        .confirm
        .is_some_and(|c| !sign_key.is_empty() && c.sign_key == sign_key)
    {
        trust.confirmed = sign_key.to_string();
        look(&mut trust, &list);
        keep.write(&trust)?;
        return refresh(site, keys, keep, at);
    }
    let r = list
        .iter()
        .find(|r| !sign_key.is_empty() && r.sign_key == sign_key && r.seal_key == seal_key)
        .cloned()
        .ok_or("That device is not signed in with those keys any more.")?;
    if !look(&mut trust, &list).approved {
        return Err("This phone is not approved itself yet.".into());
    }
    site.approve(&r.id, at, &sign_approval(keys, &trust.uid, &r, at))?;
    trust.take(&r);
    keep.write(&trust)?;
    refresh(site, keys, keep, at)
}

/// What proves this phone and the other device to each other on a direct link: the phone's keys and the device's two
/// public keys, from what the phone trusts.
#[derive(Clone)]
pub struct AccountPeer {
    pub keys: Arc<DeviceKeys>,
    pub sign: String,
    pub seal: String,
}

/// Opens a sealed account link with the device `device` (its id on the account or its signing key) through `relay`.
/// Only a device this phone trusts and saw on the account's list at the last look; its keys come from what the phone
/// trusts, never from the app. PLAN-MULTI-RELAY 7: once the device told its relays (roads.rs), the link opens on the
/// best two of them the way a computer's does (`open_on_best`: the faster round trip kept).
pub fn open_link(
    relay: &str,
    keys: &Arc<DeviceKeys>,
    trust: &Trust,
    device: &str,
) -> Result<(Conversation, AccountPeer), String> {
    if trust.uid.is_empty() || trust.me != keys.public().sign_key {
        return Err("This phone is not signed in to a Jagnar account yet.".into());
    }
    let (sign, known) = trust
        .peer_named(device)
        .ok_or("That device is not one of your approved devices on this account.")?;
    crate::roads::refresh_public();
    let relays = crate::roads::open_order(&sign, relay);
    let conversation = crate::relay_client::open_on_best(&relays, keys, &sign, &known.seal)?;
    let peer = AccountPeer {
        keys: keys.clone(),
        sign,
        seal: known.seal,
    };
    Ok((conversation, peer))
}

// The Keystore through the app's kept items ----------------------------------------------------------------------------

/// The key pair in the app's secret store.
struct KeystoreKey;

impl Keep for KeystoreKey {
    fn read(&self) -> Option<String> {
        crate::kept::keep().get(KEY_ITEM)
    }
    fn write(&self, text: &str) -> Result<(), String> {
        crate::kept::keep().put(KEY_ITEM, Some(text))
    }
    fn delete(&self) -> Result<(), String> {
        crate::kept::keep().put(KEY_ITEM, None)
    }
}

/// The trust in the app's secret store.
pub(crate) struct KeystoreTrust;

impl TrustKeep for KeystoreTrust {
    fn read(&self) -> Trust {
        crate::kept::keep()
            .get(TRUST_ITEM)
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    fn write(&self, t: &Trust) -> Result<(), String> {
        let text = serde_json::to_string(t).map_err(|e| e.to_string())?;
        crate::kept::keep().put(TRUST_ITEM, Some(&text))
    }
}

static KEYS: Mutex<Option<Arc<DeviceKeys>>> = Mutex::new(None);

/// The account id the phone's trust was kept for (empty before the first look).
pub fn kept_uid() -> String {
    let t = KeystoreTrust.read();
    match keys() {
        Ok(k) if t.me == k.public().sign_key => t.uid,
        _ => String::new(),
    }
}

/// This phone's keys, made and kept the first time. Asked only after the app handed in its kept items (a key made
/// before that could not be kept, and is refused rather than used). The Keystore is the phone's own (a backup does
/// not carry its items to another phone), so no machine id is bound in.
pub fn keys() -> Result<Arc<DeviceKeys>, String> {
    let mut held = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = held.as_ref() {
        return Ok(k.clone());
    }
    let k = Arc::new(load_or_make(&KeystoreKey, "")?);
    *held = Some(k.clone());
    Ok(k)
}

/// Signed out: what the phone trusted is forgotten (the next sign-in starts again); its key stays.
pub fn forget_account() {
    let _ = crate::kept::keep().put(TRUST_ITEM, None);
}

/// One look now, through the phone's sign-in and Keystore.
pub fn refresh_now(site: &dyn Site) -> Result<Seen, String> {
    refresh(site, &*keys()?, &KeystoreTrust, now())
}

/// An answer to a card now, through the phone's sign-in and Keystore.
pub fn answer_now(
    site: &dyn Site,
    sign_key: &str,
    seal_key: &str,
    yes: bool,
) -> Result<Seen, String> {
    answer(
        site,
        &*keys()?,
        &KeystoreTrust,
        sign_key,
        seal_key,
        yes,
        now(),
    )
}

/// The phone's sign-in as device_trust.rs asks the site.
pub(crate) struct Live;

impl crate::device_trust::Site for Live {
    fn devices(&self) -> Result<Value, String> {
        let (site, client) = crate::api::account::site();
        accounts().devices(&site, &client)
    }
    fn approve(&self, id: &str, at: i64, signature: &str) -> Result<Value, String> {
        let (site, client) = crate::api::account::site();
        accounts().device_approve(&site, &client, id, at, signature)
    }
    fn user_id(&self) -> Result<String, String> {
        let (site, client) = crate::api::account::site();
        accounts().me_at(&site, &client).map(|a| a.user_id)
    }
}

/// Opens an account link now, with the phone's keys and trust.
pub fn open_link_now(relay: &str, device: &str) -> Result<(Conversation, AccountPeer), String> {
    open_link(relay, &keys()?, &KeystoreTrust.read(), device)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::cell::RefCell;

    #[derive(Default)]
    struct MemKey(RefCell<Option<String>>);
    impl Keep for MemKey {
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

    #[derive(Default)]
    struct MemTrust(RefCell<Trust>);
    impl TrustKeep for MemTrust {
        fn read(&self) -> Trust {
            self.0.borrow().clone()
        }
        fn write(&self, t: &Trust) -> Result<(), String> {
            *self.0.borrow_mut() = t.clone();
            Ok(())
        }
    }

    /// The account's list as jagnar.com keeps it: approvals are checked as the site checks them.
    struct FakeSite {
        rows: RefCell<Vec<Value>>,
        me: String,
        approved: RefCell<Vec<String>>,
    }

    impl FakeSite {
        fn list(&self) -> Value {
            Value::Array(
                self.rows
                    .borrow()
                    .iter()
                    .map(|r| {
                        let mut r = r.clone();
                        r["this"] = json!(r["id"] == self.me);
                        r
                    })
                    .collect(),
            )
        }
    }

    impl Site for FakeSite {
        fn devices(&self) -> Result<Value, String> {
            Ok(self.list())
        }
        fn approve(&self, id: &str, at: i64, signature: &str) -> Result<Value, String> {
            let me = self
                .rows
                .borrow()
                .iter()
                .find(|r| r["id"] == self.me)
                .cloned()
                .unwrap();
            for r in self.rows.borrow_mut().iter_mut() {
                if r["id"] == id {
                    r["approvedAt"] = json!(at);
                    r["approvedBy"] =
                        json!({"device": self.me, "key": me["signKey"], "signature": signature});
                }
            }
            self.approved.borrow_mut().push(id.into());
            Ok(self.list())
        }
        fn user_id(&self) -> Result<String, String> {
            Ok("7".into())
        }
    }

    fn device(id: &str, name: &str, kind: &str, k: &DeviceKeys, by: Option<&DeviceKeys>) -> Value {
        let p = k.public();
        let mut r = json!({"id": id, "name": name, "kind": kind, "system": "", "signKey": p.sign_key,
            "sealKey": p.seal_key, "seen": 0, "machine": id});
        if let Some(by) = by {
            let row = Row {
                id: id.into(),
                name: name.into(),
                sign_key: p.sign_key.clone(),
                seal_key: p.seal_key.clone(),
                approved_by: None,
                approved_at: 100,
                this: false,
                two_step: false,
            };
            let sig = sign_approval(by, "7", &row, 100);
            r["approvedAt"] = json!(100);
            r["approvedBy"] = json!({"device": "", "key": by.public().sign_key, "signature": sig});
        }
        r
    }

    fn fresh() -> DeviceKeys {
        load_or_make(&MemKey::default(), "").unwrap()
    }

    #[test]
    fn the_phones_key_is_made_once_in_its_store() {
        let store = MemKey::default();
        let a = load_or_make(&store, "").unwrap();
        let b = load_or_make(&store, "").unwrap();
        assert_eq!(a.public(), b.public());
        // The kept text holds the private halves; nothing the app shows does.
        assert!(store.read().unwrap().contains("\"sign\""));
    }

    #[test]
    fn a_first_phone_approves_itself_and_a_new_phone_waits_with_its_code() {
        let phone = fresh();
        let site = FakeSite {
            rows: RefCell::new(vec![device("s-1", "Phone", "phone", &phone, None)]),
            me: "s-1".into(),
            approved: RefCell::default(),
        };
        let keep = MemTrust::default();
        let seen = refresh(&site, &phone, &keep, 200).unwrap();
        assert_eq!(*site.approved.borrow(), vec!["s-1".to_string()]);
        assert!(seen.approved);
        assert_eq!(seen.devices.len(), 1);
        assert!(seen.devices[0].this);

        // A second phone signs in on an account whose Mac is approved: it waits, shows its code, opens nothing.
        let (mac, phone2) = (fresh(), Arc::new(fresh()));
        let site = FakeSite {
            rows: RefCell::new(vec![
                device("s-1", "Mac", "desktop", &mac, Some(&mac)),
                device("s-2", "Phone", "phone", &phone2, None),
            ]),
            me: "s-2".into(),
            approved: RefCell::default(),
        };
        let keep = MemTrust::default();
        let seen = refresh(&site, &phone2, &keep, 200).unwrap();
        assert!(!seen.approved && seen.ask.is_empty());
        assert!(
            site.approved.borrow().is_empty(),
            "never approves itself on an account that has devices"
        );
        let p = phone2.public();
        assert_eq!(seen.code, code(&p.sign_key, &p.seal_key));
        assert_eq!(
            seen.devices
                .iter()
                .map(|d| d.id.as_str())
                .collect::<Vec<_>>(),
            ["s-2"]
        );
        assert!(open_link("ws://127.0.0.1:9", &phone2, &keep.read(), "s-1").is_err());

        // The Mac says Yes: the phone asks first whether that was the owner (PLAN-ACCOUNT-DEVICES 13), then takes the
        // chain and lists the Mac as one of yours.
        site.approved.borrow_mut().clear();
        {
            let sig = {
                let r = rows(&site.list())
                    .into_iter()
                    .find(|r| r.id == "s-2")
                    .unwrap();
                sign_approval(&mac, "7", &r, 300)
            };
            let mut all = site.rows.borrow_mut();
            all[1]["approvedAt"] = json!(300);
            all[1]["approvedBy"] =
                json!({"device": "s-1", "key": mac.public().sign_key, "signature": sig});
        }
        let seen = refresh(&site, &phone2, &keep, 400).unwrap();
        assert!(
            !seen.approved && keep.read().keys.is_empty(),
            "nothing trusted on first sight"
        );
        let m = mac.public();
        assert_eq!(
            seen.ask.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["s-1"]
        );
        let seen = answer(&site, &phone2, &keep, &m.sign_key, &m.seal_key, true, 400).unwrap();
        assert!(
            site.approved.borrow().is_empty(),
            "the confirmation is no call to the site"
        );
        assert!(seen.approved);
        let ids: Vec<&str> = seen.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["s-2", "s-1"]);
        assert!(keep.read().peer_named("s-1").is_some());
    }

    #[test]
    fn an_approved_phone_says_yes_or_no_to_a_new_device_and_forged_approvals_are_not_taken() {
        let (mac, phone, zorin, fake) = (fresh(), fresh(), fresh(), fresh());
        let site = FakeSite {
            rows: RefCell::new(vec![
                device("s-1", "Mac", "desktop", &mac, Some(&mac)),
                device("s-2", "Phone", "phone", &phone, Some(&mac)),
                device("s-3", "Zorin", "desktop", &zorin, None),
                // "Approved" by a key nobody trusts: the site's word alone.
                device("s-4", "Stranger", "desktop", &fake, Some(&fake)),
            ]),
            me: "s-2".into(),
            approved: RefCell::default(),
        };
        let keep = MemTrust::default();
        // The owner confirmed on the phone that the Mac let it in (PLAN-ACCOUNT-DEVICES 13).
        keep.write(&Trust {
            me: phone.public().sign_key,
            uid: "7".into(),
            confirmed: mac.public().sign_key,
            ..Default::default()
        })
        .unwrap();
        let seen = refresh(&site, &phone, &keep, 200).unwrap();
        assert!(seen.approved);
        let asked: Vec<&str> = seen.ask.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(asked, ["s-3", "s-4"]);
        assert!(
            !seen.devices.iter().any(|d| d.id == "s-4"),
            "a forged approval is not trusted"
        );

        // A card whose keys changed since: refused.
        let z = zorin.public();
        assert!(answer(&site, &phone, &keep, &z.sign_key, "other", true, 300).is_err());
        // Yes to Zorin: signed by this phone, trusted here, listed.
        let seen = answer(&site, &phone, &keep, &z.sign_key, &z.seal_key, true, 300).unwrap();
        assert_eq!(*site.approved.borrow(), vec!["s-3".to_string()]);
        assert!(seen.devices.iter().any(|d| d.id == "s-3"));
        // No to the stranger: not asked again.
        let f = fake.public();
        let seen = answer(&site, &phone, &keep, &f.sign_key, &f.seal_key, false, 300).unwrap();
        assert!(seen.ask.is_empty());
        assert!(keep.read().declined.contains(&f.sign_key));
    }

    /// PLAN-ACCOUNT-DEVICES 16: a sign-in that passed the two-step code: no card on the approved phone, no "was that
    /// you" on a new phone.
    #[test]
    fn a_two_step_sign_in_is_let_in_with_no_card_on_the_phone() {
        let (mac, phone, zorin, win) = (fresh(), fresh(), fresh(), fresh());
        let mut z = device("s-3", "Zorin", "desktop", &zorin, None);
        z["twoStep"] = json!(true);
        let site = FakeSite {
            rows: RefCell::new(vec![
                device("s-1", "Mac", "desktop", &mac, Some(&mac)),
                device("s-2", "Phone", "phone", &phone, Some(&mac)),
                z,
                device("s-4", "Windows", "desktop", &win, None),
            ]),
            me: "s-2".into(),
            approved: RefCell::default(),
        };
        let keep = MemTrust::default();
        keep.write(&Trust {
            me: phone.public().sign_key,
            uid: "7".into(),
            confirmed: mac.public().sign_key,
            ..Default::default()
        })
        .unwrap();
        let seen = refresh(&site, &phone, &keep, 200).unwrap();
        assert_eq!(
            *site.approved.borrow(),
            vec!["s-3".to_string()],
            "approved with no card"
        );
        let asked: Vec<&str> = seen.ask.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(asked, ["s-4"], "a sign-in without the code still asks");
        assert!(seen.devices.iter().any(|d| d.id == "s-3"));
        assert!(keep.read().keys.contains_key(&zorin.public().sign_key));

        // A new phone whose own sign-in passed the code takes the Mac's approval with no "was that you".
        let phone2 = fresh();
        let mut p2 = device("s-5", "Phone", "phone", &phone2, Some(&mac));
        p2["twoStep"] = json!(true);
        let site = FakeSite {
            rows: RefCell::new(vec![device("s-1", "Mac", "desktop", &mac, Some(&mac)), p2]),
            me: "s-5".into(),
            approved: RefCell::default(),
        };
        let keep = MemTrust::default();
        let seen = refresh(&site, &phone2, &keep, 300).unwrap();
        assert!(seen.approved && seen.ask.is_empty());
        assert!(keep.read().keys.contains_key(&mac.public().sign_key));
    }

    #[test]
    fn a_phone_that_is_not_approved_cannot_approve() {
        let (mac, phone, zorin) = (fresh(), fresh(), fresh());
        let site = FakeSite {
            rows: RefCell::new(vec![
                device("s-1", "Mac", "desktop", &mac, Some(&mac)),
                device("s-2", "Phone", "phone", &phone, None),
                device("s-3", "Zorin", "desktop", &zorin, None),
            ]),
            me: "s-2".into(),
            approved: RefCell::default(),
        };
        let keep = MemTrust::default();
        let z = zorin.public();
        assert!(answer(&site, &phone, &keep, &z.sign_key, &z.seal_key, true, 300).is_err());
        assert!(site.approved.borrow().is_empty());
    }
}
