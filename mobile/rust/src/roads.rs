//! PLAN-MULTI-RELAY 7: the relays a session with one of the account's computers may move between, and what the phone
//! measured about them. A computer keeps links on a few relays and measures each (relay_links.rs); a phone keeps none
//! (battery, mobile data), so it learns the relays from the computer itself (its RELAYS answer: the relays it is on)
//! and measures them by its session's own pings. A relay that failed the session is tried again a while later, as a
//! computer's link to it would be.
//!
//! The relays a computer told are kept for the next opening too (in memory, by the computer's signing key), so the
//! link opens on the best two of them the way a computer's does (`open_on_best`).

use crate::relay_client::{RoadHome, check_relay_url};
use crate::relay_list::{Region, RelayEntry, same_key};
use crate::relay_quality::{Row, Table};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a relay that failed the session waits before it may be tried again.
pub const TRY_AGAIN_AFTER: Duration = Duration::from_secs(30);
/// How many log lines a session keeps (tests and the app's details read them).
const NOTES_KEPT: usize = 50;

/// One session's relays and what was measured about them.
pub struct Roads {
    /// The other device's signing key (the relays it told are kept under it).
    peer: String,
    table: Mutex<Table>,
    /// When each relay last failed the session (by `same_key`), with its address.
    failed: Mutex<HashMap<String, (String, Instant)>>,
    notes: Mutex<VecDeque<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn known_all() -> &'static Mutex<HashMap<String, Vec<RelayEntry>>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Vec<RelayEntry>>>> = OnceLock::new();
    KNOWN.get_or_init(Mutex::default)
}

/// The relays the computer `peer` told last (none before the first session with it, or from an older computer).
pub fn known(peer: &str) -> Vec<RelayEntry> {
    lock(known_all()).get(peer).cloned().unwrap_or_default()
}

/// The relays to open a link to the computer `peer` through, best first: `relay` (the one the app passes, Jagnar's
/// own when empty), then the others the computer told last.
pub fn open_order(peer: &str, relay: &str) -> Vec<String> {
    let mut out = vec![relay.to_string()];
    for e in known(peer) {
        if !out.iter().any(|a| same_key(a) == same_key(&e.address)) {
            out.push(e.address);
        }
    }
    out
}

fn plain_entry(address: &str) -> RelayEntry {
    RelayEntry {
        address: address.to_string(),
        name: address.to_string(),
        region: Region::default(),
        stopped: false,
    }
}

impl Roads {
    /// A session to the computer `peer` on `current`: the relays it told before may be moved to at once.
    pub fn new(peer: &str, current: &str) -> Self {
        let roads = Self {
            peer: peer.to_string(),
            table: Mutex::default(),
            failed: Mutex::default(),
            notes: Mutex::default(),
        };
        let mut entries = vec![plain_entry(current)];
        entries.extend(known(peer));
        roads.set(entries);
        roads
    }

    /// The relays to measure and move between (the session's own first); all may be tried.
    fn set(&self, entries: Vec<RelayEntry>) {
        let mut list: Vec<RelayEntry> = Vec::new();
        for e in entries {
            let Ok(address) = check_relay_url(&e.address) else {
                continue;
            };
            match list
                .iter_mut()
                .find(|l| same_key(&l.address) == same_key(&address))
            {
                // A named entry beats the bare address the session started with.
                Some(l) if l.name == l.address => *l = RelayEntry { address, ..e },
                Some(_) => {}
                None => list.push(RelayEntry { address, ..e }),
            }
        }
        let now = Instant::now();
        let mut t = lock(&self.table);
        t.set_relays(&list);
        for e in &list {
            t.set_up(&e.address, true, now);
        }
    }

    /// The log lines kept, oldest first.
    pub fn notes(&self) -> Vec<String> {
        lock(&self.notes).iter().cloned().collect()
    }
}

impl RoadHome for Roads {
    fn table(&self) -> &Mutex<Table> {
        &self.table
    }

    fn note(&self, line: &str) {
        let mut n = lock(&self.notes);
        n.push_back(line.to_string());
        while n.len() > NOTES_KEPT {
            n.pop_front();
        }
    }

    fn sample(&self, address: &str, rtt: Option<Duration>) {
        let now = Instant::now();
        lock(&self.table).record(address, now, rtt);
        let mut failed = lock(&self.failed);
        match rtt {
            None => {
                failed.insert(same_key(address), (address.to_string(), now));
            }
            Some(_) => {
                failed.remove(&same_key(address));
            }
        }
    }

    /// The computer's relays (the ones it is on): the session may move to any of them, and the next opening tries
    /// them too.
    fn peer_relays(&self, current: &str, rows: &[Row]) {
        let told: Vec<RelayEntry> = rows
            .iter()
            .filter(|r| r.up && !r.address.is_empty())
            .map(|r| RelayEntry {
                address: r.address.clone(),
                name: if r.name.is_empty() {
                    r.address.clone()
                } else {
                    r.name.clone()
                },
                region: Region {
                    country: r.country.clone(),
                    place: r.place.clone(),
                },
                stopped: false,
            })
            .collect();
        if !told.is_empty() {
            lock(known_all()).insert(self.peer.clone(), told.clone());
        }
        let mut entries = vec![plain_entry(current)];
        entries.extend(told);
        self.set(entries);
    }

    /// A relay that failed the session a while ago may be tried again (what was measured about it is forgotten).
    fn before_look(&self) {
        let again: Vec<String> = {
            let mut failed = lock(&self.failed);
            let due: Vec<String> = failed
                .iter()
                .filter(|(_, (_, at))| at.elapsed() >= TRY_AGAIN_AFTER)
                .map(|(k, _)| k.clone())
                .collect();
            due.into_iter()
                .filter_map(|k| failed.remove(&k).map(|(a, _)| a))
                .collect()
        };
        let mut t = lock(&self.table);
        for address in again {
            t.forget(&address);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(address: &str, name: &str, up: bool) -> Row {
        Row {
            address: address.into(),
            name: name.into(),
            up,
            ..Default::default()
        }
    }

    #[test]
    fn the_relays_a_computer_tells_are_tried_next_time_and_a_failed_one_again_later() {
        let peer = "roads-test-peer";
        assert_eq!(open_order(peer, "ws://127.0.0.1:1"), ["ws://127.0.0.1:1"]);
        let roads = Roads::new(peer, "ws://127.0.0.1:1");
        roads.peer_relays(
            "ws://127.0.0.1:1",
            &[
                row("ws://127.0.0.1:1", "SG", true),
                row("ws://127.0.0.1:2", "DE", true),
                row("ws://127.0.0.1:3", "BD", false),
            ],
        );
        // The relays the computer is on, the session's own first; one it is not on is left out.
        assert_eq!(
            open_order(peer, "ws://127.0.0.1:1"),
            ["ws://127.0.0.1:1", "ws://127.0.0.1:2"]
        );
        let now = Instant::now();
        let t = roads.table().lock().unwrap().clone();
        assert_eq!(t.entry("ws://127.0.0.1:2").unwrap().name, "DE");
        assert!(!t.stalled("ws://127.0.0.1:2", now));
        // A relay that failed the session is stalled until it may be tried again.
        roads.sample("ws://127.0.0.1:2", None);
        roads.before_look();
        assert!(
            roads
                .table()
                .lock()
                .unwrap()
                .stalled("ws://127.0.0.1:2", now)
        );
        lock(&roads.failed)
            .values_mut()
            .for_each(|(_, at)| *at = at.checked_sub(TRY_AGAIN_AFTER).unwrap_or(*at));
        roads.before_look();
        assert!(
            !roads
                .table()
                .lock()
                .unwrap()
                .stalled("ws://127.0.0.1:2", now)
        );
        // A new session to that computer knows its relays at once.
        let next = Roads::new(peer, "ws://127.0.0.1:2");
        assert!(
            next.table()
                .lock()
                .unwrap()
                .entry("ws://127.0.0.1:1")
                .is_some()
        );
        roads.note("moved");
        assert_eq!(roads.notes(), ["moved"]);
    }
}
