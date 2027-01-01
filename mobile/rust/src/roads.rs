//! PLAN-MULTI-RELAY 7: the relays a session with one of the account's computers may move between, and what the phone
//! measured about them. A computer keeps links on a few relays and measures each (relay_links.rs); a phone keeps none
//! (battery, mobile data), so it learns the relays from the computer itself (its RELAYS answer: the relays it is on)
//! and measures them by its session's own pings. A relay that failed the session is tried again a while later, as a
//! computer's link to it would be.
//!
//! The relays a computer told are kept for the next opening too (by the computer's signing key, in memory and in the
//! app's store, so they outlive an app start), and the link opens on the best two of them the way a computer's does
//! (`open_on_best`). Before a computer told any, the phone goes by Jagnar's public relay list (the signed public
//! knowledge every Jagnar reads, fetched by the phone itself and kept the same way): nothing rests on one computer.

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

/// The app's store item the relays a computer told are kept in (the computer's signing key follows).
pub const TOLD_ITEM: &str = "device:relays:";
/// The app's store item the public relay list is kept in (its signed release, checked again when read).
pub const PUBLIC_ITEM: &str = "device:relays-public";
/// Where the public relay list is published (the desktop's knowledge_pack.rs DEFAULT_URL; `.sig` beside it).
pub const PUBLIC_URL: &str = "https://download.jagnar.com/releases/knowledge2.json";
/// The key it is signed with (the desktop's knowledge.rs PUBLIC_KEY; a test checks they are the same).
pub const PUBLIC_KEY: &str = "ZVkoC8pbZs5CvTyph593L5rYW4NUKdR/c0rTsXUOfaY=";
/// How often the public list is fetched again while the app runs.
const PUBLIC_AGAIN: Duration = Duration::from_secs(6 * 3600);
/// A release bigger than this is refused.
const PUBLIC_MAX: usize = 1024 * 1024;

/// The relays the computer `peer` told last (none before the first session with it, or from an older computer):
/// from memory, else from the app's store (the last app start's).
pub fn known(peer: &str) -> Vec<RelayEntry> {
    if let Some(told) = lock(known_all()).get(peer) {
        return told.clone();
    }
    let told: Vec<RelayEntry> = crate::kept::keep()
        .get(&format!("{TOLD_ITEM}{peer}"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if !told.is_empty() {
        lock(known_all()).insert(peer.to_string(), told.clone());
    }
    told
}

/// Keeps the relays `peer` told, in memory and (when they changed) in the app's store. A store that is not ready
/// (the tests, or before the app handed it in) keeps them in memory only.
fn keep_told(peer: &str, told: &[RelayEntry]) {
    if known(peer) == told {
        return;
    }
    lock(known_all()).insert(peer.to_string(), told.to_vec());
    if let Ok(text) = serde_json::to_string(told) {
        let _ = crate::kept::keep().put(&format!("{TOLD_ITEM}{peer}"), Some(&text));
    }
}

/// The public list fetched this run, and when it was last asked for.
type Fetched = Option<(Vec<RelayEntry>, Instant)>;

fn public_now() -> &'static Mutex<Fetched> {
    static PUBLIC: OnceLock<Mutex<Fetched>> = OnceLock::new();
    PUBLIC.get_or_init(Mutex::default)
}

/// Reads a signed release of the public knowledge: the signature must be Jagnar's (`key`), and its relays are
/// checked as a computer checks them (`relay_list::check_item`; a broken one refuses the whole list). Answers the
/// usable relays, Jagnar's own first; None when the release is not whole or brings no relays.
pub fn public_from(body: &str, sig: &str, key: &str) -> Option<Vec<RelayEntry>> {
    use base64::Engine;
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let b64 = base64::engine::general_purpose::STANDARD;
    let key: [u8; 32] = b64.decode(key.trim()).ok()?.try_into().ok()?;
    let sig: [u8; 64] = b64.decode(sig.trim()).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&key)
        .ok()?
        .verify(body.as_bytes(), &Signature::from_bytes(&sig))
        .ok()?;
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let items = v["parts"]["relays"]["items"].as_array()?;
    let mut listed = Vec::new();
    for it in items {
        crate::relay_list::check_item(it).ok()?;
        listed.push(serde_json::from_value::<RelayEntry>(it.clone()).ok()?);
    }
    Some(crate::relay_list::usable(&listed))
}

/// Jagnar's public relays as the phone knows them: fetched this run, else the kept release (checked again), else
/// none (the app's relay alone is used then).
pub fn public() -> Vec<RelayEntry> {
    if let Some((list, _)) = lock(public_now()).as_ref()
        && !list.is_empty()
    {
        return list.clone();
    }
    crate::kept::keep()
        .get(PUBLIC_ITEM)
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|k| public_from(k["body"].as_str()?, k["sig"].as_str()?, PUBLIC_KEY))
        .unwrap_or_default()
}

fn fetch_text(url: &str) -> Option<String> {
    let mut res = crate::account::agent().get(url).call().ok()?;
    if res.status().as_u16() != 200 {
        return None;
    }
    let text = res
        .body_mut()
        .with_config()
        .limit(PUBLIC_MAX as u64)
        .read_to_string()
        .ok()?;
    Some(text)
}

/// Fetches the public relay list again when it was not fetched this run or a while ago, on a thread of its own
/// (an opening never waits for it); a good one is kept for the next start too.
pub fn refresh_public() {
    // Tests on local relays keep to them (the real list would bring relays on the internet into the test).
    if std::env::var_os("JAGNAR_PUBLIC_RELAYS_OFF").is_some() {
        return;
    }
    {
        let mut now = lock(public_now());
        if now
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() < PUBLIC_AGAIN)
        {
            return;
        }
        // Marked at once so two openings do not both fetch; what the store keeps stands meanwhile.
        let meanwhile = now.take().map(|(l, _)| l).unwrap_or_default();
        *now = Some((meanwhile, Instant::now()));
    }
    std::thread::spawn(|| {
        let got = fetch_text(PUBLIC_URL).and_then(|body| {
            let sig = fetch_text(&format!("{PUBLIC_URL}.sig"))?;
            let list = public_from(&body, &sig, PUBLIC_KEY)?;
            Some((body, sig.trim().to_string(), list))
        });
        let mut now = lock(public_now());
        match got {
            Some((body, sig, list)) => {
                let kept = serde_json::json!({"body": body, "sig": sig}).to_string();
                let _ = crate::kept::keep().put(PUBLIC_ITEM, Some(&kept));
                *now = Some((list, Instant::now()));
            }
            // Not fetched: the kept one is used, and the next opening tries again.
            None => {
                *now = None;
            }
        }
    });
}

/// The relays to open a link to the computer `peer` through, best first: `relay` (the one the app passes, Jagnar's
/// own when empty), then the others the computer told last; before it told any, Jagnar's public ones.
pub fn open_order(peer: &str, relay: &str) -> Vec<String> {
    let mut out = vec![relay.to_string()];
    let mut others = known(peer);
    if others.is_empty() {
        others = public();
    }
    for e in others {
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
        let told = known(peer);
        entries.extend(if told.is_empty() { public() } else { told });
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
            keep_told(&self.peer, &told);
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

    fn signed(body: &str) -> (String, String) {
        use base64::Engine;
        use ed25519_dalek::{Signer, SigningKey};
        let b64 = base64::engine::general_purpose::STANDARD;
        let key = SigningKey::from_bytes(&[7u8; 32]);
        (
            b64.encode(key.sign(body.as_bytes()).to_bytes()),
            b64.encode(key.verifying_key().to_bytes()),
        )
    }

    const RELEASE: &str = r#"{"format":2,"version":5,"published":"2026-12-24","parts":{"relays":{"needs":"0.1.119",
        "items":[{"address":"wss://relay.jagnar.com","name":"Jagnar relay Singapore","region":{"country":"SG","place":"Singapore"}},
        {"address":"wss://de.relay.example","name":"Germany","region":{"country":"DE","place":"Falkenstein"}},
        {"address":"wss://old.relay.example","name":"Old","region":{"country":"US","place":"Old"},"stopped":true}]}}}"#;

    #[test]
    fn the_public_relay_list_is_taken_only_when_jagnar_signed_it() {
        let (sig, key) = signed(RELEASE);
        let list = public_from(RELEASE, &sig, &key).unwrap();
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        // Jagnar's own first (with the listed name), a stopped one left out.
        assert_eq!(names, ["Jagnar relay Singapore", "Germany"]);
        // Changed after signing, signed by another key, or with a broken relay: not taken at all.
        assert!(public_from(&RELEASE.replace("Germany", "Elsewhere"), &sig, &key).is_none());
        assert!(public_from(RELEASE, &sig, PUBLIC_KEY).is_none());
        let broken = RELEASE.replace("\"DE\"", "\"Germany\"");
        let (bsig, _) = signed(&broken);
        assert!(public_from(&broken, &bsig, &key).is_none());
        // No relays part: nothing.
        let none = r#"{"format":2,"parts":{}}"#;
        let (nsig, _) = signed(none);
        assert!(public_from(none, &nsig, &key).is_none());
    }

    #[test]
    fn the_relays_a_computer_told_outlive_an_app_start() {
        let peer = "roads-test-kept-peer";
        let told = vec![
            plain_entry("ws://127.0.0.1:5"),
            plain_entry("ws://127.0.0.1:6"),
        ];
        // What the last app start wrote to the app's store, handed in at this start.
        crate::kept::keep().items.lock().unwrap().insert(
            format!("{TOLD_ITEM}{peer}"),
            serde_json::to_string(&told).unwrap(),
        );
        assert_eq!(known(peer), told);
        assert_eq!(
            open_order(peer, "ws://127.0.0.1:5"),
            ["ws://127.0.0.1:5", "ws://127.0.0.1:6"]
        );
        let roads = Roads::new(peer, "ws://127.0.0.1:5");
        assert!(
            roads
                .table()
                .lock()
                .unwrap()
                .entry("ws://127.0.0.1:6")
                .is_some()
        );
    }

    #[test]
    #[ignore = "reaches download.jagnar.com"]
    fn the_published_relay_list_reads() {
        let body = fetch_text(PUBLIC_URL).unwrap();
        let sig = fetch_text(&format!("{PUBLIC_URL}.sig")).unwrap();
        let list = public_from(&body, &sig, PUBLIC_KEY).unwrap();
        assert!(list.len() >= 2, "{list:?}");
    }
}
