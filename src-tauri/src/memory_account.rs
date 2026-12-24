//! Synced memory through the Jagnar account (O1-M): the memory disk's third place. About me and Tools and models are
//! sealed with the account's memory key (memory_key.rs) and kept by the account site, which cannot open them; each
//! device writes its own file and takes in the others' (memory_disk.rs does the merging, newest wins).
//!
//! Nothing to type. Turning it on: the first device of the account makes the key; any later one asks for it, and every
//! device that has it puts one question in its Inbox ("Laptop wants your synced memory"); a Yes there hands the key
//! over sealed for the asking device only. The recovery code is the other way in.
//!
//! A signed-in machine with it on looks every 30 seconds (one call): it syncs when another device wrote or its own
//! memory changed, asks the Inbox about new requests, and takes an answer to its own. The machine keeps how it went
//! (`memoryAccount` in its settings) for the window; it never changes the window's `memoryDisk` choice itself.

use crate::memory_disk::{self, Device, Lock, Place, Report};
use crate::memory_key::{self, KeyStore, MemKey};
use crate::store::Db;
use base64::Engine;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::Path;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
/// How it went, kept by the machine for the window.
pub const STATUS_KEY: &str = "memoryAccount";
/// What the last sync saw (other devices' file times, the newest local change), so the next look knows if it is due.
const SEEN_KEY: &str = "memoryAccountSeen";
/// How often a machine with it on looks at the account.
pub const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
/// The Inbox questions about requests: this, then the asking device's id.
const ASK_KEY: &str = "memory-key-";
/// The note that a key was not handed over: not under ASK_KEY, or the next look clears it with the old questions.
const FAILED_KEY: &str = "memory-handover-failed-";

/// The account's memory API as this machine's sign-in (the real site, or a stand-in in tests).
pub trait Site {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String>;
}

/// The real site: this machine's Jagnar account.
pub struct Live<'a> {
    pub accounts: &'a crate::account::Accounts,
    pub site: String,
    pub client: String,
}

impl Site for Live<'_> {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        self.accounts
            .memory_call(&self.site, &self.client, method, path, body)
    }
}

/// The account as a place for memory files.
struct AccountPlace<'a> {
    site: &'a dyn Site,
    key_id: String,
}

impl Place for AccountPlace<'_> {
    fn list(&self) -> Result<Vec<String>, String> {
        let st = self.site.call("GET", "memory", None)?;
        Ok(files(&st).into_iter().map(|(n, _)| n).collect())
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        let v = self
            .site
            .call("GET", &format!("memory/files/{name}"), None)?;
        B64.decode(v["data"].as_str().unwrap_or(""))
            .map_err(|_| "The site sent a memory file that is not base64.".to_string())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let body = json!({"data": B64.encode(bytes), "key_id": self.key_id});
        self.site
            .call("PUT", &format!("memory/files/{name}"), Some(&body))
            .map(|_| ())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        self.site
            .call("DELETE", &format!("memory/files/{name}"), None)
            .map(|_| ())
    }
}

/// The files the site lists: (name, time).
fn files(st: &Value) -> Vec<(String, i64)> {
    st["files"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    Some((
                        f["name"].as_str()?.to_string(),
                        f["at"].as_i64().unwrap_or(0),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What a machine works with.
pub struct Ctx<'a> {
    pub db: &'a Db,
    pub dir: &'a Path,
    pub site: &'a dyn Site,
    pub keys: &'a KeyStore,
    /// Tells a change of the machine's Inbox to its windows.
    pub tell: &'a dyn Fn(&Value),
}

/// How the machine's synced memory is (kept for the window).
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// "off", "ready" (synced), "asking" (waiting for a Yes on another device), "no-answer" (said no, or ran out),
    /// "deleted" (deleted on the website), "signed-out", "problem".
    pub state: String,
    /// While asking: the code the other devices show.
    pub code: String,
    /// The other devices whose memory was read at the last sync.
    pub devices: Vec<String>,
    pub error: String,
    pub at: i64,
}

fn status_is(state: &str) -> Status {
    Status {
        state: state.into(),
        at: crate::store::now(),
        ..Status::default()
    }
}

/// Whether the machine's settings choose the account as its memory disk.
pub fn is_on(settings: &Map<String, Value>) -> bool {
    settings
        .get("memoryDisk")
        .is_some_and(|d| d["mode"].as_str() == Some("account"))
}

/// How it went at the last look (no call to the site).
pub fn status(db: &Db) -> Status {
    let kept = crate::settings::get_all(db).unwrap_or_default();
    match kept.get(STATUS_KEY) {
        Some(v) if is_on(&kept) => Status {
            state: v["state"].as_str().unwrap_or("off").into(),
            code: v["code"].as_str().unwrap_or("").into(),
            devices: v["devices"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|d| d.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            error: v["error"].as_str().unwrap_or("").into(),
            at: v["at"].as_i64().unwrap_or(0),
        },
        // Not turned on here yet (at 0).
        _ => Status {
            state: "off".into(),
            ..Status::default()
        },
    }
}

fn keep(db: &Db, key: &str, v: Value) {
    let mut m = Map::new();
    m.insert(key.into(), v);
    let _ = crate::settings::set_many(db, &m);
}

fn keep_status(ctx: &Ctx, st: &Status) -> Status {
    keep(
        ctx.db,
        STATUS_KEY,
        serde_json::to_value(st).unwrap_or(Value::Null),
    );
    st.clone()
}

/// This machine's file on the account goes by its lasting memory-disk id and its own name (not "This PC": every
/// desktop is one, and the account shows them side by side).
fn me(dir: &Path) -> Device {
    Device {
        name: crate::master::hostname(),
        ..memory_disk::device(dir)
    }
}

/// The newest change of the account memory here.
fn newest_local(db: &Db) -> i64 {
    memory_disk::all(db)
        .map(|v| v.iter().map(|s| s.entry.updated_at).max().unwrap_or(0))
        .unwrap_or(0)
}

/// Whether a sync is due: another device's file changed, or the memory here, since the last sync.
fn due(ctx: &Ctx, st: &Value) -> bool {
    let seen = crate::settings::get_all(ctx.db)
        .unwrap_or_default()
        .get(SEEN_KEY)
        .cloned()
        .unwrap_or(Value::Null);
    let own = format!("{}.qxm", memory_disk::device(ctx.dir).id);
    let others: Vec<(String, i64)> = files(st)
        .into_iter()
        .filter(|(n, _)| n.ends_with(".qxm") && *n != own)
        .collect();
    seen["local"].as_i64() != Some(newest_local(ctx.db))
        || others.len() != seen["files"].as_object().map_or(0, |m| m.len())
        || others
            .iter()
            .any(|(n, at)| seen["files"][n].as_i64() != Some(*at))
}

fn sync_now(ctx: &Ctx, key: &MemKey) -> Result<Report, String> {
    let _one = memory_disk::BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let place = AccountPlace {
        site: ctx.site,
        key_id: key.id(),
    };
    let result = memory_disk::sync_with(ctx.db, &place, &Lock::Key(key), &me(ctx.dir), true);
    match &result {
        Ok(r) => {
            memory_disk::keep_last(ctx.db, Some(r), "");
            // What was seen, for the next look: the files as the site lists them now (this machine's write included).
            let st = ctx.site.call("GET", "memory", None).unwrap_or(Value::Null);
            let own = format!("{}.qxm", memory_disk::device(ctx.dir).id);
            let mut f = Map::new();
            for (n, at) in files(&st) {
                if n.ends_with(".qxm") && n != own {
                    f.insert(n, json!(at));
                }
            }
            keep(
                ctx.db,
                SEEN_KEY,
                json!({"files": f, "local": newest_local(ctx.db)}),
            );
        }
        Err(e) => memory_disk::keep_last(ctx.db, None, e),
    }
    result
}

fn forget_seen(ctx: &Ctx) {
    keep(ctx.db, SEEN_KEY, Value::Null);
}

/// Sends a request for the key; answers the status "asking" with its code.
fn ask(ctx: &Ctx) -> Result<Status, String> {
    let r = memory_key::new_request()?;
    ctx.site.call(
        "POST",
        "memory/key/request",
        Some(&json!({"public": r.public})),
    )?;
    ctx.keys.set_asking(Some(r.secret.clone()))?;
    Ok(keep_status(
        ctx,
        &Status {
            code: memory_key::match_code(&r.public),
            ..status_is("asking")
        },
    ))
}

/// The code of the open request, from its secret half.
fn asking_code(secret: &str) -> String {
    B64.decode(secret)
        .ok()
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .map(|b| {
            let public = x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(b));
            memory_key::match_code(&B64.encode(public.as_bytes()))
        })
        .unwrap_or_default()
}

fn ready(ctx: &Ctx, report: Option<&Report>) -> Status {
    let before = status(ctx.db);
    keep_status(
        ctx,
        &Status {
            devices: report.map(|r| r.devices.clone()).unwrap_or(before.devices),
            ..status_is("ready")
        },
    )
}

/// Turning it on (the window chose "Your Jagnar account"): the first device makes the key; a later one asks for it;
/// one that has the account's key syncs at once.
pub fn turn_on(ctx: &Ctx) -> Result<Status, String> {
    let st = ctx.site.call("GET", "memory", None)?;
    let key_id = st["key_id"].as_str().unwrap_or("");
    if key_id.is_empty() {
        // The first device (or the first since the synced memory was deleted on the website): a new key.
        let key = MemKey::new()?;
        ctx.site
            .call("PUT", "memory/key", Some(&json!({"key_id": key.id()})))?;
        ctx.keys.set_key(Some(&key))?;
        ctx.keys.set_asking(None)?;
        forget_seen(ctx);
        let r = sync_now(ctx, &key)?;
        return Ok(ready(ctx, Some(&r)));
    }
    if let Some(key) = ctx.keys.key().filter(|k| k.id() == key_id) {
        let r = sync_now(ctx, &key)?;
        return Ok(ready(ctx, Some(&r)));
    }
    if let Some(secret) = ctx.keys.asking()
        && st["asked"].as_bool() == Some(true)
    {
        return Ok(keep_status(
            ctx,
            &Status {
                code: asking_code(&secret),
                ..status_is("asking")
            },
        ));
    }
    ask(ctx)
}

/// One look (every 30 seconds while it is on, and when the window asks): takes an answer, follows a start-over,
/// tells the Inbox about requests, syncs when due.
pub fn look(ctx: &Ctx) -> Status {
    let settings = crate::settings::get_all(ctx.db).unwrap_or_default();
    if !is_on(&settings) {
        return status_is("off");
    }
    let before = status(ctx.db);
    if before.state == "deleted" || before.state == "off" {
        // Deleted on the website (or never turned on here): nothing until the owner turns it on again.
        return before;
    }
    match look_once(ctx) {
        Ok(s) => s,
        Err(e) if crate::account::is_signed_out_by_site(&e) || e == "Not signed in." => {
            keep_status(ctx, &status_is("signed-out"))
        }
        Err(e) => keep_status(
            ctx,
            &Status {
                error: e,
                code: before.code,
                ..status_is("problem")
            },
        ),
    }
}

fn look_once(ctx: &Ctx) -> Result<Status, String> {
    let st = ctx.site.call("GET", "memory", None)?;
    let key_id = st["key_id"].as_str().unwrap_or("").to_string();
    if key_id.is_empty() && ctx.keys.key().is_none() && ctx.keys.asking().is_none() {
        // Turned on, but the first try did not get through: this is the account's first device.
        return turn_on(ctx);
    }
    if key_id.is_empty() {
        // The synced memory was deleted on the website: this machine keeps its memory and stops.
        tell_note(
            ctx,
            "memory-deleted",
            "Synced memory deleted on the website",
            "Your synced memory was deleted from your Jagnar account. This machine keeps its own memory; turn syncing on again in Memory, Memory disk to start anew.",
        );
        return Ok(keep_status(ctx, &status_is("deleted")));
    }
    let key = ctx.keys.key().filter(|k| k.id() == key_id);
    let Some(key) = key else {
        return waiting(ctx, &st, &key_id);
    };
    ask_inbox(ctx, &st, &key);
    // O1-S: this machine's set-up copy, written when its settings, tools or keys changed.
    #[cfg(not(test))]
    let written = crate::setup_copy::keep_written(ctx, &key, &st);
    #[cfg(test)]
    let written = crate::setup_copy::keep_written_with(ctx, &key, &st, tests::keys_for_tests());
    if let Err(e) = written {
        eprintln!("Set-up copy not written: {e}");
    }
    let _ = crate::inbox::resolve(ctx.db, "memory-key-changed");
    let auto = memory_disk::auto_on(&crate::settings::get_all(ctx.db).unwrap_or_default());
    if auto && due(ctx, &st) {
        let r = sync_now(ctx, &key)?;
        return Ok(ready(ctx, Some(&r)));
    }
    Ok(ready(ctx, None))
}

/// Without the account's key: takes the answer when it came, asks when the key changed elsewhere.
fn waiting(ctx: &Ctx, st: &Value, key_id: &str) -> Result<Status, String> {
    let secret = ctx.keys.asking();
    if let (Some(secret), Some(answer)) = (&secret, st.get("answer").filter(|a| a.is_object())) {
        let key = memory_key::open_answer(secret, answer["sealed"].as_str().unwrap_or(""))?;
        if key.id() != key_id {
            // An answer with an older key (it started over since): ask again.
            ctx.keys.set_asking(None)?;
            return ask(ctx);
        }
        ctx.keys.set_key(Some(&key))?;
        ctx.keys.set_asking(None)?;
        forget_seen(ctx);
        let r = sync_now(ctx, &key)?;
        return Ok(ready(ctx, Some(&r)));
    }
    match secret {
        Some(secret) if st["asked"].as_bool() == Some(true) => Ok(keep_status(
            ctx,
            &Status {
                code: asking_code(&secret),
                ..status_is("asking")
            },
        )),
        Some(_) => Ok(keep_status(ctx, &status_is("no-answer"))),
        None if ctx.keys.key().is_some() => {
            // It had a key, the account has another: started over on another device. This machine asks for the new
            // one by itself and says so once.
            tell_note(
                ctx,
                "memory-key-changed",
                "Synced memory started over on another device",
                "Your synced memory was started over on another of your devices. This machine asked for the new key: say Yes in the Inbox of a device that has it.",
            );
            ask(ctx)
        }
        None => ask(ctx),
    }
}

fn tell_note(ctx: &Ctx, key: &str, title: &str, text: &str) {
    let item = crate::inbox::NewItem {
        kind_of: "info".into(),
        kind: "memory".into(),
        title: title.into(),
        text: text.into(),
        key: Some(key.into()),
        open: None,
        form: None,
        source: None,
    };
    if let Ok((added, new)) = crate::inbox::add_new(ctx.db, &item)
        && new
    {
        (ctx.tell)(&json!({"change": "add", "item": added, "new": new}));
    }
}

/// One Inbox question per device asking for the key; questions of requests that are gone (answered elsewhere, said
/// no, signed out) go.
fn ask_inbox(ctx: &Ctx, st: &Value, key: &MemKey) {
    let requests = st["requests"].as_array().cloned().unwrap_or_default();
    let mut open = std::collections::HashSet::new();
    for r in &requests {
        let (Some(device), Some(public)) = (r["device"].as_str(), r["public"].as_str()) else {
            continue;
        };
        let name = r["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or("A new device");
        let code = memory_key::match_code(public);
        let ikey = format!("{ASK_KEY}{device}");
        open.insert(ikey.clone());
        let item = crate::inbox::NewItem {
            kind_of: "answer".into(),
            kind: "memory".into(),
            title: format!("{name} wants your synced memory"),
            text: format!(
                "{name}, signed in to your Jagnar account, asks for the key to your synced memory (About me, Tools and models). It shows the code {code}: say Yes only if that is the code on its screen."
            ),
            key: Some(ikey),
            open: None,
            form: Some(
                json!({"choices": [{"id": "yes", "label": "Yes, give it the key"}, {"id": "no", "label": "No"}]}),
            ),
            source: Some(
                json!({"kind": "memory-key-request", "device": device, "public": public, "keyId": key.id()}),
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
        .filter_map(|i| i.key)
        .filter(|k| k.starts_with(ASK_KEY) && !open.contains(k))
        .collect();
    for k in gone {
        if crate::inbox::resolve(ctx.db, &k).unwrap_or(false) {
            (ctx.tell)(&json!({"change": "remove", "item": null}));
        }
    }
}

/// The Inbox question was answered: Yes hands the key over (sealed for that device only), No turns it down.
pub fn answered(ctx: &Ctx, item: &crate::inbox::InboxItem) -> bool {
    let Some(src) = item
        .source
        .as_ref()
        .filter(|s| s["kind"] == "memory-key-request")
    else {
        return false;
    };
    let device = src["device"].as_str().unwrap_or("").to_string();
    if crate::account::device_id(&device).is_err() {
        return true;
    }
    let yes = item.answer.as_ref().and_then(|a| a["choice"].as_str()) == Some("yes");
    let done = if yes {
        match ctx.keys.key() {
            Some(key) => memory_key::seal_for(&key, src["public"].as_str().unwrap_or("")).and_then(
                |sealed| {
                    ctx.site.call(
                        "PUT",
                        &format!("memory/key/requests/{device}"),
                        Some(&json!({"sealed": sealed, "key_id": key.id()})),
                    )
                },
            ),
            None => Err("This machine does not have the memory key any more.".into()),
        }
    } else {
        ctx.site
            .call("DELETE", &format!("memory/key/requests/{device}"), None)
    };
    if let Err(e) = done {
        tell_note(
            ctx,
            &format!("{FAILED_KEY}{device}"),
            "The memory key was not handed over",
            &e,
        );
    }
    true
}

/// Sync now (the window's button): looks, and syncs even when nothing seems changed.
pub fn sync(ctx: &Ctx) -> Result<Report, String> {
    let st = ctx.site.call("GET", "memory", None)?;
    let key_id = st["key_id"].as_str().unwrap_or("");
    let key =
        ctx.keys.key().filter(|k| k.id() == key_id).ok_or_else(|| {
            "This device does not have your account's memory key yet.".to_string()
        })?;
    let r = sync_now(ctx, &key)?;
    ready(ctx, Some(&r));
    Ok(r)
}

/// Ask again (after a No, or a request that ran out).
pub fn ask_again(ctx: &Ctx) -> Result<Status, String> {
    ctx.keys.set_asking(None)?;
    ask(ctx)
}

/// The recovery code of this machine's key (to keep somewhere safe).
pub fn recovery_code(ctx: &Ctx) -> Result<String, String> {
    ctx.keys
        .key()
        .map(|k| k.recovery_code())
        .ok_or_else(|| "This device does not have your account's memory key.".into())
}

/// The key from a recovery code: it must be the account's.
pub fn use_recovery_code(ctx: &Ctx, code: &str) -> Result<Status, String> {
    let key = MemKey::from_recovery_code(code)?;
    let st = ctx.site.call("GET", "memory", None)?;
    if st["key_id"].as_str() != Some(key.id().as_str()) {
        return Err("That recovery code is not for your account's synced memory as it is now (it may have been started over since).".into());
    }
    ctx.keys.set_key(Some(&key))?;
    ctx.keys.set_asking(None)?;
    forget_seen(ctx);
    let r = sync_now(ctx, &key)?;
    Ok(ready(ctx, Some(&r)))
}

/// Start over (no device has the key any more, or the owner wants a new one): the site's files go, a new key, and
/// this machine writes its memory again. The other devices ask for the new key by themselves.
pub fn start_over(ctx: &Ctx) -> Result<Status, String> {
    let key = MemKey::new()?;
    ctx.site.call(
        "PUT",
        "memory/key",
        Some(&json!({"key_id": key.id(), "start_over": true})),
    )?;
    ctx.keys.set_key(Some(&key))?;
    ctx.keys.set_asking(None)?;
    forget_seen(ctx);
    let r = sync_now(ctx, &key)?;
    Ok(ready(ctx, Some(&r)))
}

/// This machine's kept versions on the account.
pub fn versions(ctx: &Ctx) -> Result<Vec<memory_disk::Version>, String> {
    let place = AccountPlace {
        site: ctx.site,
        key_id: String::new(),
    };
    memory_disk::versions(&place, &memory_disk::device(ctx.dir))
}

/// Restores one of them, then syncs so the other devices follow.
pub fn restore(ctx: &Ctx, name: &str) -> Result<usize, String> {
    let st = ctx.site.call("GET", "memory", None)?;
    let key_id = st["key_id"].as_str().unwrap_or("");
    let key =
        ctx.keys.key().filter(|k| k.id() == key_id).ok_or_else(|| {
            "This device does not have your account's memory key yet.".to_string()
        })?;
    let place = AccountPlace {
        site: ctx.site,
        key_id: key.id(),
    };
    let n = {
        let _one = memory_disk::BUSY.lock().unwrap_or_else(|e| e.into_inner());
        memory_disk::restore_with(ctx.db, &place, &Lock::Key(&key), name)?
    };
    sync_now(ctx, &key)?;
    Ok(n)
}

/// Marks it as turned on (before the first look), so a look does not stop at "never turned on here".
pub fn mark_on(db: &Db) {
    keep(
        db,
        STATUS_KEY,
        serde_json::to_value(status_is("starting")).unwrap_or(Value::Null),
    );
}

#[cfg(test)]
#[path = "memory_account_tests.rs"]
pub(crate) mod tests;
