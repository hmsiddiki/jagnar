//! The phone's open links to its paired masters (docs/PLAN-MOBILE.md step 6), one per master, kept here by the
//! master's id so the app only passes plain text: it opens a link with the kept pairing, calls commands by the
//! master's id, and hears each link's road (direct or relay) and its end on a callback.
//!
//! PLAN-ACCOUNT-DEVICES 8: one of the account's own computers opens the same way, with no pairing: its "kept" text
//! names only the device (`{"account": {"device": "s-…"}}`), its link id is `account:` and that id, and the core
//! takes its keys from what the phone trusts (devices.rs), never from the app.

use crate::master::{Change, Master};
use crate::relay_client::Paired;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// A link's road as the app shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Road {
    /// Straight over the home network.
    Direct,
    /// Through the relay.
    Relay,
    /// Not open (never opened, closed, or ended by itself).
    Closed,
}

pub const NOT_OPEN: &str = "Not connected to this computer.";

struct OpenLink {
    master: Arc<Master>,
    /// Bumped each time the link is opened again, so an old link's end is not taken for the new one's.
    round: u64,
}

fn links() -> &'static Mutex<HashMap<String, OpenLink>> {
    static LINKS: OnceLock<Mutex<HashMap<String, OpenLink>>> = OnceLock::new();
    LINKS.get_or_init(Mutex::default)
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, OpenLink>> {
    links().lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads a kept pairing (as `read_kept_machine` keeps it).
pub fn paired(kept: &str) -> Result<Paired, String> {
    let p: Paired = serde_json::from_str(kept)
        .map_err(|_| "This kept pairing could not be read.".to_string())?;
    if p.master_id.is_empty() || p.key.is_empty() || p.pairing.is_empty() {
        return Err("This kept pairing is not whole.".into());
    }
    Ok(p)
}

/// The link id of one of the account's devices starts with this.
pub const ACCOUNT_ID: &str = "account:";

/// One of the account's devices as the app passes it: the device's id on the account, and the relay to reach it
/// through (empty: Jagnar's own).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountKept {
    pub device: String,
    #[serde(default)]
    pub relay: String,
}

#[derive(Serialize, Deserialize)]
struct AccountText {
    account: AccountKept,
}

/// The text the app passes to open the account's device `device` (its id on the account).
pub fn account_kept(device: &str, relay: &str) -> String {
    serde_json::to_string(&AccountText {
        account: AccountKept {
            device: device.to_string(),
            relay: relay.to_string(),
        },
    })
    .unwrap_or_default()
}

/// The account's device a kept text names, if it is one.
pub fn account(kept: &str) -> Option<AccountKept> {
    serde_json::from_str::<AccountText>(kept)
        .ok()
        .map(|t| t.account)
        .filter(|a| !a.device.trim().is_empty())
}

/// The id a kept text's link goes by: the master's id for a pairing, `account:<device id>` for an account device.
pub fn link_id(kept: &str) -> Result<String, String> {
    match account(kept) {
        Some(a) => Ok(format!("{ACCOUNT_ID}{}", a.device)),
        None => paired(kept).map(|p| p.master_id),
    }
}

/// Opens the link to a paired master or one of the account's devices (a link already open to it is closed first)
/// and gives its id. `on_change` hears the road (Relay at once, Direct when the home network is taken, Relay again
/// when it drops) and Closed when the link ends by itself; never after `close` or a newer `open` for the same master.
pub fn open(
    kept: &str,
    on_change: impl Fn(Road) + Send + Sync + 'static,
) -> Result<String, String> {
    let id = link_id(kept)?;
    close(&id);
    let round = {
        static ROUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        ROUND.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    };
    let on_change = Arc::new(on_change);
    let (tell, who) = (on_change.clone(), id.clone());
    let changed = move |c| {
        // Only the current link of this master speaks.
        if lock().get(&who).is_none_or(|l| l.round != round) {
            return;
        }
        match c {
            Change::Road { direct } => tell(if direct { Road::Direct } else { Road::Relay }),
            Change::Ended => {
                lock().remove(&who);
                tell(Road::Closed)
            }
        }
    };
    let master = match account(kept) {
        Some(a) => {
            let relay = crate::relay_client::check_relay_url(&a.relay)?;
            let (conversation, peer) = crate::devices::open_link_now(&relay, &a.device)?;
            Master::connect_account(conversation, peer, changed)
        }
        None => Master::connect(&paired(kept)?, changed)?,
    };
    let master = Arc::new(master);
    let road = if master.is_direct() {
        Road::Direct
    } else {
        Road::Relay
    };
    lock().insert(id.clone(), OpenLink { master, round });
    on_change(road);
    Ok(id)
}

/// The road of the link to `id`.
pub fn road(id: &str) -> Road {
    match lock().get(id) {
        Some(l) if l.master.is_open() => {
            if l.master.is_direct() {
                Road::Direct
            } else {
                Road::Relay
            }
        }
        _ => Road::Closed,
    }
}

/// Calls a command on the master `id` and waits for its answer.
pub fn call(id: &str, cmd: &str, args: Value) -> Result<Value, String> {
    let master = lock().get(id).map(|l| l.master.clone()).ok_or(NOT_OPEN)?;
    if !master.is_open() {
        return Err(NOT_OPEN.into());
    }
    master.call(cmd, args, None)
}

/// Mobile step 11: gives the master `id` this phone's push token (empty: no pushes for this phone).
pub fn push_token(id: &str, token: &str) -> Result<(), String> {
    let master = lock().get(id).map(|l| l.master.clone()).ok_or(NOT_OPEN)?;
    master.push_token(token)
}

/// Calls a command that streams (a `*_watch`), gives its answer, and hands each event it streams to `on_event` on a
/// thread of its own until `on_event` says false (nobody listens) or the link ends.
pub fn watch(
    id: &str,
    cmd: &str,
    args: Value,
    on_event: impl Fn(Value) -> bool + Send + 'static,
) -> Result<Value, String> {
    let master = lock().get(id).map(|l| l.master.clone()).ok_or(NOT_OPEN)?;
    if !master.is_open() {
        return Err(NOT_OPEN.into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let answer = master.call(cmd, args, Some(tx))?;
    std::thread::spawn(move || {
        // Ends when the link's streams are dropped (closed or ended), or when nobody listens any more.
        while let Ok(event) = rx.recv() {
            if !on_event(event) {
                break;
            }
        }
    });
    Ok(answer)
}

/// PLAN-MULTI-RELAY 9: checks every open link now (the app came back to the front).
pub fn check_all() {
    for l in lock().values() {
        l.master.check();
    }
}

/// Closes the link to `id` (nothing is told).
pub fn close(id: &str) {
    let gone = lock().remove(id);
    if let Some(l) = gone {
        l.master.close();
    }
}

/// Closes every link (the app is going away).
pub fn close_all() {
    let all: Vec<OpenLink> = lock().drain().map(|(_, l)| l).collect();
    for l in all {
        l.master.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_open_answers_plainly() {
        assert_eq!(road("nobody"), Road::Closed);
        assert_eq!(
            call("nobody", "projects_list", Value::Null).unwrap_err(),
            NOT_OPEN
        );
        close("nobody");
        assert!(open("not json", |_| {}).is_err());
        assert!(
            open(
                r#"{"relay":"","master_id":"","master_name":"","pairing":"","key":""}"#,
                |_| {}
            )
            .is_err()
        );
    }

    #[test]
    fn an_account_device_goes_by_its_own_id_and_needs_no_pairing() {
        let kept = account_kept("s-12", "");
        assert_eq!(link_id(&kept).unwrap(), "account:s-12");
        assert_eq!(account(&kept).unwrap().device, "s-12");
        assert!(account(r#"{"account":{"device":" "}}"#).is_none());
        // Not signed in (no keys handed in): refused plainly, nothing kept open.
        assert!(open(&kept, |_| {}).is_err());
        assert_eq!(road("account:s-12"), Road::Closed);
    }
}
