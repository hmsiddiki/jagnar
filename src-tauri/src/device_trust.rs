//! PLAN-ACCOUNT-DEVICES 4: a new device of the account is approved once, from a device the account already has.
//!
//! The site keeps each device's public keys and the approvals (step 3), but a device never takes the site's word: it
//! trusts its own key, the keys it approved itself, and keys whose approval signature checks out against a key it
//! already trusts. What it trusts is kept in `device-trust.json` in its data folder, so a site that later drops or
//! changes approvals cannot take trust away or add any.
//!
//! - The account's very first device approves itself (the site refuses that once any device is approved).
//! - A device that is approved (and trusted) shows one Inbox card per new device: "Zorin signed in. Let it reach your
//!   other machines?". Yes signs the new device's keys with this device's signing key and sends the signature to the
//!   site; No is remembered and not asked again.
//! - A new device shows a code in its own Inbox until it is approved; the card on the other devices shows the code of
//!   the keys it would approve, so a device the site made up shows a code nobody sees on a real screen.
//! - A new device has nothing to check its approver against yet: the first time it finds itself approved, it asks the
//!   owner on its own screen ("Zorin let this device in. Was that you?", with the approver's code, which the approver's
//!   card showed) and only after that Yes takes the chain of approvals that led to it (approver, the approver's
//!   approver, down to the device that approved itself), each signature checked. A site that made up an approver (or a
//!   stolen password that signed every device out and approved itself as the first) gets a No there, or no answer,
//!   and never a device that trusts it (PLAN-ACCOUNT-DEVICES 13). After that Yes, only signatures count.
//! - PLAN-ACCOUNT-DEVICES 11: a device signed out of the account (on the website or from another device) leaves the
//!   list, and with it its approval here: every device forgets its key at the next look (signing in again needs a new
//!   approval) and cuts the links it has with it. So the site can take a device out (a cut-off is the safe way), but it
//!   still cannot add one. The look runs every five minutes, and every 45 seconds while an account link is open.
//! - PLAN-ACCOUNT-DEVICES 16: a device whose sign-in passed the account's two-step code (`twoStep: true` on its row,
//!   which only the site sets) gets no card: an approved device signs its keys by itself at its next look, and the new
//!   device takes its approval chain with no "was that you". The approval is a signature as before, so every other
//!   device trusts it the usual way. A device signed in without the code gets the card as before.
//! - PLAN-ACCOUNT-DEVICES 13: a key dropped that way is remembered with the time of the approval it had, so the same
//!   approval shown again later (a broken-into site replaying it for a stolen laptop) does not bring it back; only a
//!   newer approval, a new Yes on one of the devices, does.
//!
//! The phone's core compiles this file too (phone_core, PLAN-ACCOUNT-DEVICES 8): the list reading, the codes, the
//! approvals and `look` are the same there; the Inbox cards and the data-folder checks below are the computers' own.

use crate::device_keys::{DeviceKeys, verify};
#[cfg(not(phone_core))]
use crate::store::Db;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(not(phone_core))]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The Inbox key of the card asking to approve a device (followed by its signing key).
pub const ASK_KEY: &str = "device-approve:";
/// The Inbox key of the note that a Yes did not go through (+ its signing key). Not under ASK_KEY: a look at the
/// account clears the cards it no longer asks about, and it took the note with them (step 20).
pub const FAILED_KEY: &str = "device-approve-failed:";
/// The Inbox key of this device's own "waiting for approval" line.
pub const WAIT_KEY: &str = "device-wait";
/// What is trusted, in the data folder.
pub const FILE: &str = "device-trust.json";
/// The longest approval chain a new device follows.
const CHAIN_MAX: usize = 32;

/// The account's devices as the site sees them (only what trust needs).
pub trait Site {
    /// GET devices: the site's device list.
    fn devices(&self) -> Result<Value, String>;
    /// POST devices/{id}/approve.
    fn approve(&self, id: &str, at: i64, signature: &str) -> Result<Value, String>;
    /// The account's user id (part of every approval).
    fn user_id(&self) -> Result<String, String>;
}

/// One approval as the site keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct By {
    pub device: String,
    pub key: String,
    pub signature: String,
}

/// One device of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub sign_key: String,
    pub seal_key: String,
    pub approved_by: Option<By>,
    pub approved_at: i64,
    pub this: bool,
    /// PLAN-ACCOUNT-DEVICES 16: the site says this sign-in passed the account's two-step code (only the site sets it).
    pub two_step: bool,
}

/// The site's device list, read.
pub fn rows(v: &Value) -> Vec<Row> {
    let s = |r: &Value, k: &str| r[k].as_str().unwrap_or("").trim().to_string();
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|r| Row {
                    id: s(r, "id"),
                    name: s(r, "name"),
                    sign_key: s(r, "signKey"),
                    seal_key: s(r, "sealKey"),
                    approved_by: r["approvedBy"].as_object().map(|_| By {
                        device: s(&r["approvedBy"], "device"),
                        key: s(&r["approvedBy"], "key"),
                        signature: s(&r["approvedBy"], "signature"),
                    }),
                    approved_at: r["approvedAt"].as_i64().unwrap_or(0),
                    this: r["this"].as_bool().unwrap_or(false),
                    two_step: r["twoStep"].as_bool().unwrap_or(false),
                })
                .filter(|r| !r.id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// What an approver signs (the site checks the same text): the account, the approved device's keys and the time.
pub fn approval_message(uid: &str, sign_key: &str, seal_key: &str, at: i64) -> String {
    format!("jagnar-device-approval-v1\n{uid}\n{sign_key}\n{seal_key}\n{at}")
}

/// The code a device's keys show on both screens (six digits).
pub fn code(sign_key: &str, seal_key: &str) -> String {
    let h = Sha256::new()
        .chain_update(b"jagnar device code\n")
        .chain_update(sign_key.trim().as_bytes())
        .chain_update(b"\n")
        .chain_update(seal_key.trim().as_bytes())
        .finalize();
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// Whether the row's approval is a valid signature (by whatever key it names).
fn signed(uid: &str, r: &Row) -> bool {
    r.approved_by.as_ref().is_some_and(|b| {
        !r.sign_key.is_empty()
            && !r.seal_key.is_empty()
            && verify(
                &b.key,
                approval_message(uid, &r.sign_key, &r.seal_key, r.approved_at).as_bytes(),
                &b.signature,
            )
    })
}

/// A key this device trusts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Known {
    pub seal: String,
    pub device: String,
    pub name: String,
    /// PLAN-ACCOUNT-DEVICES 13: the time of the approval this key was trusted by (0 = not known).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// What this device trusts, kept in its data folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Trust {
    /// This device's own signing key (a copied folder with another key starts over).
    pub me: String,
    /// The account this is for (another account starts over).
    pub uid: String,
    /// Trusted signing keys (not this device's own).
    pub keys: BTreeMap<String, Known>,
    /// Keys the owner said No to here: not asked again.
    pub declined: BTreeSet<String>,
    /// PLAN-ACCOUNT-DEVICES 6: the signing keys on the account's device list at the last look (a trusted key that
    /// left the list, signed out, cannot open a link).
    #[serde(default)]
    pub listed: BTreeSet<String>,
    /// PLAN-ACCOUNT-DEVICES 11: the key whose approval of this device was checked here once. The device stays
    /// approved when that approver is later signed out (its key is no longer trusted for anything new).
    #[serde(default)]
    pub approver: String,
    /// PLAN-ACCOUNT-DEVICES 13: keys dropped because their device left the list, with the time of the approval they
    /// had: an approval of the same key no newer than that is not taken again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub revoked: BTreeMap<String, i64>,
    /// PLAN-ACCOUNT-DEVICES 13: the approver key the owner confirmed on this device ("Was that you?"), so a new
    /// device takes its approval chain only after that.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub confirmed: String,
}

impl Trust {
    pub fn read(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dir.join(FILE)).map_err(|e| e.to_string())
    }

    /// Starts over for another device key or another account.
    pub fn for_(mut self, me: &str, uid: &str) -> Self {
        if self.me != me || self.uid != uid {
            self = Trust {
                me: me.to_string(),
                uid: uid.to_string(),
                ..Default::default()
            };
        }
        self
    }

    pub fn trusts(&self, key: &str) -> bool {
        !key.is_empty() && (key == self.me || self.keys.contains_key(key))
    }

    /// PLAN-ACCOUNT-DEVICES 6: another device of this account that may open a link with this one: its signing key is
    /// trusted (not this device's own), it was on the account's list at the last look, and its sealing key is known.
    pub fn peer(&self, sign_key: &str) -> Option<&Known> {
        if sign_key.is_empty() || sign_key == self.me || !self.listed.contains(sign_key) {
            return None;
        }
        self.keys.get(sign_key).filter(|k| !k.seal.is_empty())
    }

    /// The same, found by the device's id on the account (`s-…`) or by its signing key: (signing key, what is known).
    pub fn peer_named(&self, device: &str) -> Option<(String, Known)> {
        let device = device.trim();
        if let Some(k) = self.peer(device) {
            return Some((device.to_string(), k.clone()));
        }
        self.keys
            .iter()
            .filter(|(_, k)| !device.is_empty() && k.device == device)
            .find_map(|(s, _)| self.peer(s).map(|k| (s.clone(), k.clone())))
    }

    /// Trusts the device `r` (its keys as listed); false when it was trusted already.
    pub fn take(&mut self, r: &Row) -> bool {
        if r.sign_key.is_empty() || self.trusts(&r.sign_key) {
            return false;
        }
        self.declined.remove(&r.sign_key);
        self.revoked.remove(&r.sign_key);
        self.keys.insert(
            r.sign_key.clone(),
            Known {
                seal: r.seal_key.clone(),
                device: r.id.clone(),
                name: r.name.clone(),
                at: r.approved_at,
            },
        );
        true
    }

    /// PLAN-ACCOUNT-DEVICES 13: whether `r`'s approval is one this device dropped already (its device was signed out):
    /// no newer than the approval the key had then.
    fn replayed(&self, r: &Row) -> bool {
        self.revoked
            .get(&r.sign_key)
            .is_some_and(|t| r.approved_at <= *t)
    }
}

/// What one look at the list comes to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Look {
    /// No device of the account is approved: this one approves itself.
    pub approve_self: bool,
    /// This device is approved and trusts its approval: it may approve others.
    pub approved: bool,
    /// Devices to ask the owner about (keys not trusted, not declined).
    pub ask: Vec<Row>,
    /// PLAN-ACCOUNT-DEVICES 16: devices whose sign-in passed the account's two-step code: this device approves them
    /// itself, with no card (keys not trusted, not declined).
    pub let_in: Vec<Row>,
    /// PLAN-ACCOUNT-DEVICES 13: a new device found itself approved by this device (its row, or only its key when it
    /// left the list): the owner confirms here that it was them before the approval chain is taken.
    pub confirm: Option<Row>,
    /// The trust changed (write it).
    pub changed: bool,
}

/// Reads the list against what is trusted: takes a new device's chain once, adds keys signed by trusted keys, and
/// says what to do. `trust` must already be for this device and account.
pub fn look(trust: &mut Trust, rows: &[Row]) -> Look {
    let mut out = Look::default();
    // Who is on the list now: a link is opened only with a device that is (step 6).
    let listed: BTreeSet<String> = rows
        .iter()
        .filter(|r| !r.sign_key.is_empty())
        .map(|r| r.sign_key.clone())
        .collect();
    if trust.listed != listed {
        trust.listed = listed;
        out.changed = true;
    }
    let Some(me) = rows
        .iter()
        .find(|r| r.this && !r.sign_key.is_empty() && r.sign_key == trust.me)
    else {
        return out;
    };
    let uid = trust.uid.clone();
    if rows.iter().all(|r| r.approved_by.is_none()) {
        out.approve_self = true;
        return out;
    }
    // A new device (it trusts nobody yet and was never approved here) found approved: the chain that approved it,
    // each link checked.
    let first_sight = trust.keys.is_empty() && trust.approver.is_empty() && signed(&uid, me);
    let by_other = me
        .approved_by
        .as_ref()
        .filter(|b| b.key != me.sign_key)
        .map(|b| (b.key.clone(), b.device.clone()));
    // Step 16: a sign-in that passed the two-step code needs no "was that you": the code was the owner's word.
    if first_sight
        && !me.two_step
        && let Some((key, device)) = by_other.as_ref()
        && trust.confirmed != *key
    {
        // Step 13: not before the owner said here that it was them.
        if !trust.declined.contains(key) {
            out.confirm = Some(
                rows.iter()
                    .find(|r| r.sign_key == *key)
                    .cloned()
                    .unwrap_or(Row {
                        id: device.clone(),
                        name: String::new(),
                        sign_key: key.clone(),
                        seal_key: String::new(),
                        approved_by: None,
                        approved_at: 0,
                        this: false,
                        two_step: false,
                    }),
            );
        }
    } else if first_sight {
        let mut cur = me;
        for _ in 0..CHAIN_MAX {
            let Some(by) = cur.approved_by.as_ref() else {
                break;
            };
            if by.key == cur.sign_key {
                break;
            }
            let Some(next) = rows
                .iter()
                .find(|r| r.sign_key == by.key && signed(&uid, r))
            else {
                // Its approver left the account: its key is still the one that signed this device.
                out.changed |= trust.take(&Row {
                    id: by.device.clone(),
                    name: String::new(),
                    sign_key: by.key.clone(),
                    seal_key: String::new(),
                    approved_by: None,
                    approved_at: 0,
                    this: false,
                    two_step: false,
                });
                break;
            };
            out.changed |= trust.take(next);
            cur = next;
        }
    }
    // Step 11: the key whose approval of this device checks out is kept, so this device stays approved when that
    // approver is signed out below.
    if let Some(b) = me.approved_by.as_ref()
        && signed(&uid, me)
        && trust.trusts(&b.key)
        && trust.approver != b.key
    {
        trust.approver = b.key.clone();
        out.changed = true;
    }
    // Step 11: a trusted device that left the list was signed out: its approval goes with it, and it vouches for no
    // device from here on. Only read from a list that has this device on it, so an answer that is not the account's
    // list takes nothing away.
    // Step 13: the time of the approval each trusted key has now (keys trusted before it was kept get it here), and
    // a dropped key is remembered with it, so the same approval shown again later does not bring the key back.
    for r in rows {
        if signed(&uid, r)
            && r.approved_by.as_ref().is_some_and(|b| trust.trusts(&b.key))
            && let Some(k) = trust.keys.get_mut(&r.sign_key)
            && r.approved_at > k.at
        {
            k.at = r.approved_at;
            out.changed = true;
        }
    }
    let gone: Vec<(String, i64)> = trust
        .keys
        .iter()
        .filter(|(k, _)| !trust.listed.contains(*k))
        .map(|(k, v)| (k.clone(), if v.at > 0 { v.at } else { now() }))
        .collect();
    for (k, at) in gone {
        trust.keys.remove(&k);
        let floor = trust.revoked.entry(k).or_insert(at);
        *floor = (*floor).max(at);
        out.changed = true;
    }
    // Keys signed by a trusted key are trusted, as far as the signatures reach.
    loop {
        let mut more = false;
        for r in rows {
            if !trust.trusts(&r.sign_key)
                && !trust.replayed(r)
                && signed(&uid, r)
                && r.approved_by
                    .as_ref()
                    .is_some_and(|b| b.key != r.sign_key && trust.trusts(&b.key))
            {
                more |= trust.take(r);
            }
        }
        out.changed |= more;
        if !more {
            break;
        }
    }
    out.approved = signed(&uid, me)
        && me.approved_by.as_ref().is_some_and(|b| {
            trust.trusts(&b.key) || (!trust.approver.is_empty() && b.key == trust.approver)
        });
    if out.approved {
        let (two_step, ask): (Vec<Row>, Vec<Row>) = rows
            .iter()
            .filter(|r| {
                !r.this
                    && !r.sign_key.is_empty()
                    && !r.seal_key.is_empty()
                    && !trust.trusts(&r.sign_key)
                    && !trust.declined.contains(&r.sign_key)
            })
            .cloned()
            .partition(|r| r.two_step);
        out.ask = ask;
        out.let_in = two_step;
    }
    out
}

/// The signature approving `r` from this device, at `at`.
pub fn sign_approval(keys: &DeviceKeys, uid: &str, r: &Row, at: i64) -> String {
    keys.sign(approval_message(uid, &r.sign_key, &r.seal_key, at).as_bytes())
}

/// What the account's device checks work with.
#[cfg(not(phone_core))]
pub struct Ctx<'a> {
    pub db: &'a Db,
    pub dir: &'a Path,
    pub site: &'a dyn Site,
    pub keys: &'a DeviceKeys,
    /// Tells a change of the machine's Inbox to its windows.
    pub tell: &'a dyn Fn(&Value),
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// This device's trust, read and set for its key and account.
#[cfg(not(phone_core))]
fn trust_for(ctx: &Ctx) -> Result<Trust, String> {
    let me = ctx.keys.public().sign_key;
    let kept = Trust::read(ctx.dir);
    // The account id is asked once and kept (it does not change while the same sign-in lasts).
    let uid = if kept.me == me && !kept.uid.is_empty() {
        kept.uid.clone()
    } else {
        ctx.site.user_id()?
    };
    Ok(kept.for_(&me, &uid))
}

/// Forgets which account the trust is for, so the next look asks again (a new sign-in).
pub fn forget_account(dir: &Path) {
    let mut t = Trust::read(dir);
    if !t.uid.is_empty() {
        t.uid.clear();
        t.keys.clear();
        t.declined.clear();
        t.listed.clear();
        t.approver.clear();
        t.revoked.clear();
        t.confirmed.clear();
        let _ = t.write(dir);
    }
}

/// One look at the account's devices: approves itself when it is the first, shows a card per device to approve, and
/// its own waiting line until it is approved. Answers what it saw.
#[cfg(not(phone_core))]
pub fn check(ctx: &Ctx) -> Result<Look, String> {
    let mut list = rows(&ctx.site.devices()?);
    let mut trust = trust_for(ctx)?;
    let mut seen = look(&mut trust, &list);
    if seen.approve_self {
        let me = list
            .iter()
            .find(|r| r.this)
            .cloned()
            .ok_or("This device is not on the account's list.")?;
        let at = now();
        list = rows(&ctx.site.approve(
            &me.id,
            at,
            &sign_approval(ctx.keys, &trust.uid, &me, at),
        )?);
        seen = look(&mut trust, &list);
        seen.changed = true;
    }
    // Step 16: devices whose sign-in passed the two-step code are approved here with no card. One that fails (the
    // site down, the device gone) is tried again at the next look.
    for r in std::mem::take(&mut seen.let_in) {
        let at = now();
        if ctx
            .site
            .approve(&r.id, at, &sign_approval(ctx.keys, &trust.uid, &r, at))
            .is_ok()
        {
            trust.take(&Row {
                approved_at: at,
                ..r
            });
            seen.changed = true;
        } else {
            seen.let_in.push(r);
        }
    }
    if seen.changed {
        trust.write(ctx.dir)?;
    }
    // Cards for the devices to approve; the ones no longer asked about go.
    let mut open = BTreeSet::new();
    let my_code = list
        .iter()
        .find(|r| r.this)
        .map(|r| code(&r.sign_key, &r.seal_key))
        .unwrap_or_default();
    // Step 13: this new device found itself approved: the owner says here that it was them.
    if let Some(r) = &seen.confirm {
        let ikey = format!("{ASK_KEY}{}", r.sign_key);
        open.insert(ikey.clone());
        let name = if r.name.is_empty() {
            "Another device"
        } else {
            r.name.as_str()
        };
        let shown = if r.seal_key.is_empty() {
            String::new()
        } else {
            format!(
                " Its card there showed its own code: {}.",
                code(&r.sign_key, &r.seal_key)
            )
        };
        let item = crate::inbox::NewItem {
            kind_of: "answer".into(),
            kind: "sign-in".into(),
            title: format!("{name} let this device in. Was that you?"),
            text: format!(
                "{name} says Yes to this device reaching your other machines.{shown} Say Yes only if you just said Yes there yourself. If you did not, say No and change your Jagnar password: someone else may be signing devices in."
            ),
            key: Some(ikey),
            open: None,
            form: Some(
                json!({"choices": [{"id": "yes", "label": "Yes, that was me"}, {"id": "no", "label": "No"}]}),
            ),
            source: Some(
                json!({"kind": "device-approve", "confirm": true, "device": r.id, "signKey": r.sign_key, "sealKey": r.seal_key, "name": r.name}),
            ),
        };
        if let Ok((added, new)) = crate::inbox::add_new(ctx.db, &item)
            && new
        {
            (ctx.tell)(&json!({"change": "add", "item": added, "new": new}));
        }
    }
    for r in &seen.ask {
        let ikey = format!("{ASK_KEY}{}", r.sign_key);
        open.insert(ikey.clone());
        let name = if r.name.is_empty() {
            "A new device"
        } else {
            r.name.as_str()
        };
        let item = crate::inbox::NewItem {
            kind_of: "answer".into(),
            kind: "sign-in".into(),
            title: format!("{name} signed in. Let it reach your other machines?"),
            text: format!(
                "{name} signed in to your Jagnar account. It shows the code {} in its Inbox: say Yes only if that is the code there. Yes lets it reach your other machines; No leaves it out (it stays signed in until you sign it out on jagnar.com). After your Yes, {name} asks you to check this device's code: {}.",
                code(&r.sign_key, &r.seal_key),
                my_code,
            ),
            key: Some(ikey),
            open: None,
            form: Some(
                json!({"choices": [{"id": "yes", "label": "Yes, let it in"}, {"id": "no", "label": "No"}]}),
            ),
            source: Some(
                json!({"kind": "device-approve", "device": r.id, "signKey": r.sign_key, "sealKey": r.seal_key, "name": r.name}),
            ),
        };
        if let Ok((added, new)) = crate::inbox::add_new(ctx.db, &item)
            && new
        {
            (ctx.tell)(&json!({"change": "add", "item": added, "new": new}));
        }
    }
    let gone: Vec<String> = crate::inbox::list(ctx.db)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.status == "open")
        .filter_map(|i| i.key)
        .filter(|k| k.starts_with(ASK_KEY) && !open.contains(k))
        .collect();
    for k in gone {
        if crate::inbox::resolve(ctx.db, &k).unwrap_or(false) {
            (ctx.tell)(&json!({"change": "remove", "item": null}));
        }
    }
    // This device's own line: waiting, with its code, until it is approved.
    let me = list.iter().find(|r| r.this);
    if seen.approved || me.is_none() {
        if crate::inbox::resolve(ctx.db, WAIT_KEY).unwrap_or(false) {
            (ctx.tell)(&json!({"change": "remove", "item": null}));
        }
    } else if let Some(me) = me.filter(|m| !m.sign_key.is_empty()) {
        // Step 16: a sign-in that passed the two-step code is let in by the others themselves: no card to look for.
        let (title, text) = if me.two_step {
            (
                "Your other devices let this device in".to_string(),
                "This device signed in with your two-step code, so your approved devices let it reach your other machines by themselves, with no card, the next time one of them looks (within a few minutes while one is on).".to_string(),
            )
        } else {
            (
                "Approve this device from one of your others".to_string(),
                format!(
                    "This device is signed in to your Jagnar account but cannot reach your other machines yet. One of them shows a card for it: say Yes there if it shows the code {}.",
                    code(&me.sign_key, &me.seal_key)
                ),
            )
        };
        let item = crate::inbox::NewItem {
            kind_of: "info".into(),
            kind: "sign-in".into(),
            title,
            text,
            key: Some(WAIT_KEY.into()),
            open: None,
            form: None,
            source: Some(json!({"kind": "device-wait"})),
        };
        if let Ok((added, new)) = crate::inbox::add_new(ctx.db, &item)
            && new
        {
            (ctx.tell)(&json!({"change": "add", "item": added, "new": new}));
        }
    }
    Ok(seen)
}

/// The owner answered a card: Yes signs the device's keys and sends the approval, No is remembered. False when the
/// item is not such a card.
#[cfg(not(phone_core))]
pub fn answered(ctx: &Ctx, item: &crate::inbox::InboxItem) -> bool {
    let Some(src) = item
        .source
        .as_ref()
        .filter(|s| s["kind"] == "device-approve")
    else {
        return false;
    };
    let sign = src["signKey"].as_str().unwrap_or("").to_string();
    let yes = item.answer.as_ref().and_then(|a| a["choice"].as_str()) == Some("yes");
    let done = (|| -> Result<(), String> {
        let list = rows(&ctx.site.devices()?);
        let mut trust = trust_for(ctx)?;
        if !yes {
            trust.declined.insert(sign.clone());
            return trust.write(ctx.dir);
        }
        // Step 13: this device confirms the device that let it in; it takes the approval chain now.
        if src["confirm"] == true {
            trust.confirmed = sign.clone();
            let seen = look(&mut trust, &list);
            trust.write(ctx.dir)?;
            return if seen.approved {
                Ok(())
            } else {
                Err("This device's approval is no longer on the account's list.".into())
            };
        }
        // The device as it is now, with the same keys the card showed.
        let r = list
            .iter()
            .find(|r| r.sign_key == sign && r.seal_key == src["sealKey"].as_str().unwrap_or(""))
            .cloned()
            .ok_or("That device is not signed in with those keys any more.")?;
        let seen = look(&mut trust, &list);
        if !seen.approved {
            return Err("This device is not approved itself yet.".into());
        }
        let at = now();
        ctx.site
            .approve(&r.id, at, &sign_approval(ctx.keys, &trust.uid, &r, at))?;
        trust.take(&Row {
            approved_at: at,
            ..r
        });
        trust.write(ctx.dir)
    })();
    if let Err(e) = done {
        let note = crate::inbox::NewItem {
            kind_of: "problem".into(),
            kind: "sign-in".into(),
            title: "The device was not approved".into(),
            text: e,
            key: Some(format!("{FAILED_KEY}{sign}")),
            open: None,
            form: None,
            source: None,
        };
        if let Ok((added, new)) = crate::inbox::add_new(ctx.db, &note) {
            (ctx.tell)(&json!({"change": "add", "item": added, "new": new}));
        }
    }
    true
}

#[cfg(all(test, not(phone_core)))]
#[path = "device_trust_tests.rs"]
mod tests;
