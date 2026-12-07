//! The phone's open links to its paired masters (docs/PLAN-MOBILE.md step 6), one per master, kept here by the
//! master's id so the app only passes plain text: it opens a link with the kept pairing, calls commands by the
//! master's id, and hears each link's road (direct or relay) and its end on a callback.

use crate::master::{Change, Master};
use crate::relay_client::Paired;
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
    let p: Paired =
        serde_json::from_str(kept).map_err(|_| "This kept pairing could not be read.".to_string())?;
    if p.master_id.is_empty() || p.key.is_empty() || p.pairing.is_empty() {
        return Err("This kept pairing is not whole.".into());
    }
    Ok(p)
}

/// Opens the link to a paired master (a link already open to it is closed first) and gives its id. `on_change`
/// hears the road (Relay at once, Direct when the home network is taken, Relay again when it drops) and Closed
/// when the link ends by itself; never after `close` or a newer `open` for the same master.
pub fn open(kept: &str, on_change: impl Fn(Road) + Send + Sync + 'static) -> Result<String, String> {
    let p = paired(kept)?;
    let id = p.master_id.clone();
    close(&id);
    let round = {
        static ROUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        ROUND.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    };
    let on_change = Arc::new(on_change);
    let (tell, who) = (on_change.clone(), id.clone());
    let master = Master::connect(&p, move |c| {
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
    })?;
    let master = Arc::new(master);
    let road = if master.is_direct() { Road::Direct } else { Road::Relay };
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
        assert_eq!(call("nobody", "projects_list", Value::Null).unwrap_err(), NOT_OPEN);
        close("nobody");
        assert!(open("not json", |_| {}).is_err());
        assert!(open(r#"{"relay":"","master_id":"","master_name":"","pairing":"","key":""}"#, |_| {}).is_err());
    }
}
