//! PLAN-MULTI-RELAY 3: a signed-in device keeps its account side (DeviceHello) open on a few relays at once: the one
//! in relay.json (its link is `run`'s, as before) and the nearest others from the relay list (relay_pick.rs), each on
//! a thread of its own with its own roads (own port first, 443 fallback, as `Link::connect` does for any relay). A
//! relay that is down is skipped and tried again later (a growing wait), without holding the others up. Only the
//! account's own devices are served on these links; pairings stay on relay.json's relay alone.
//!
//! Session ids: each relay numbers its sessions from 1, so a session on another relay's link is kept under its id
//! with that link's tag in bits 48..62 (relay.json's link has tag 0, home sessions have bit 63). The link's reader
//! adds the tag, its writer takes it off again.
//!
//! PLAN-MULTI-RELAY 4: each link times a ping now and then (relay_quality.rs keeps the samples and orders the relays);
//! an account session whose relay stalls or turns clearly slow moves to the next best relay (`Conversation::look_road`,
//! the app's side), and the other device's master keeps such a session waiting a while (parked, its lines held) until
//! it comes back on another relay (RESUME with the relay it was on). A call sent again after a move runs once (`Calls`).
//!
//! Step 5 builds on `RelayMaster::relay_table`, `relay_entry`, `open_order` and `Conversation::relay_now`.

use super::*;
use crate::relay_list::{RelayEntry, same_key};
use crate::relay_quality::{Chooser, PROBE_LIMIT, Row, SESSION_PROBE};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::AtomicU64;

const LOW: u64 = (1 << 48) - 1;
const HOME: u64 = 1 << 63;
const TAGS: u64 = 0x7fff;
/// The longest wait before trying a relay that is down again.
const RETRY_MAX: Duration = Duration::from_secs(60);
/// How often a link looks whether this device is still signed in.
const KEYS_LOOK: Duration = Duration::from_secs(5);
/// How often a link looks at its timed ping (and sends the next when it is due).
pub(super) const MEASURE_TICK: Duration = Duration::from_millis(500);
/// The most an account session holds while it has no relay road (beyond it, lines are refused as before).
pub(super) const HOLD_MAX: usize = 8 << 20;
/// How long an account session whose relay forgot it waits to be brought onto another relay.
pub(super) const PARK_FOR: Duration = Duration::from_secs(30);
/// How long the app waits for the other device to take the session up on another relay.
const MOVE_WAIT: Duration = Duration::from_secs(5);
/// How long the app reads what was still under way on the old relay after a move.
const DRAIN_WAIT: Duration = Duration::from_secs(2);
/// The answers an account session keeps for calls that may be sent again (by count and by size).
const ANSWERS_KEPT: usize = 64;
const ANSWERS_BYTES: usize = 8 << 20;

/// One relay this device keeps its account side open on.
#[derive(Clone, Debug, PartialEq)]
pub struct RelayLink {
    pub entry: RelayEntry,
    /// 0 for relay.json's link; the others' sessions carry it in their ids.
    pub tag: u64,
    pub up: bool,
    /// When `up` last changed.
    pub changed: Option<Instant>,
    /// Tries that failed since it was last up.
    pub tries: u32,
    pub error: String,
    /// What was measured (step 4).
    pub quality: Quality,
}

/// What is measured about a relay (step 4): its median round trip and the pings it dropped, over the last minutes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quality {
    pub rtt: Option<Duration>,
    pub drops: u32,
}

/// The link a session id belongs to (0: relay.json's, and home sessions).
pub(super) fn tag_of(id: u64) -> u64 {
    if id & HOME != 0 { 0 } else { (id >> 48) & TAGS }
}

/// The relay's own id of a session kept on another relay's link (None for relay.json's link and home sessions).
pub(super) fn relay_id(id: u64) -> Option<u64> {
    (tag_of(id) != 0).then_some(id & LOW)
}

/// The id `other` (as a relay numbers it) has on the link `session` is on.
pub(super) fn on_link_of(session: u64, other: u64) -> u64 {
    match tag_of(session) {
        0 => other,
        tag => tagged(tag, other).unwrap_or(other),
    }
}

fn tagged(tag: u64, session: u64) -> Option<u64> {
    (session != 0 && session <= LOW).then_some(session | (tag << 48))
}

fn next_tag() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let t = NEXT.fetch_add(1, Ordering::SeqCst);
    (t - 1) % TAGS + 1
}

/// `m` with its session id (if it has one) put through `f`.
fn retag(m: Msg, f: impl Fn(u64) -> u64) -> Msg {
    match m {
        Msg::Connect {
            master_id,
            pairing,
            nonce,
            session,
            device,
        } => Msg::Connect {
            master_id,
            pairing,
            nonce,
            session: f(session),
            device,
        },
        Msg::Accept {
            session,
            nonce,
            direct,
        } => Msg::Accept {
            session: f(session),
            nonce,
            direct,
        },
        Msg::Reject { session, reason } => Msg::Reject {
            session: f(session),
            reason,
        },
        Msg::Data {
            session,
            body,
            more,
        } => Msg::Data {
            session: f(session),
            body,
            more,
        },
        Msg::Close { session } => Msg::Close {
            session: f(session),
        },
        other => other,
    }
}

impl RelayMaster {
    /// Tests: the relay list and time zone to pick from, instead of the kept knowledge's and this computer's.
    pub fn use_relays(&self, list: Vec<RelayEntry>, zone: Option<&str>) {
        *self.pick.lock().unwrap_or_else(|e| e.into_inner()) = Some((list, zone.map(String::from)));
    }

    /// The relays this device keeps its account side open on, nearest first, relay.json's (tag 0) among them.
    pub fn relay_links(&self) -> Vec<RelayLink> {
        let connected = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .connected;
        let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for l in links.iter_mut().filter(|l| l.tag == 0) {
            l.up = connected;
        }
        let rows = self.relay_table();
        for l in links.iter_mut() {
            if let Some(r) = rows
                .iter()
                .find(|r| same_key(&r.address) == same_key(&l.entry.address))
            {
                l.quality = Quality {
                    rtt: r.rtt_ms.map(Duration::from_millis),
                    drops: r.drops,
                };
            }
        }
        links
    }

    /// PLAN-MULTI-RELAY 4 (for step 5): the measured table of the linked relays, in the time-zone order.
    pub fn relay_table(&self) -> Vec<Row> {
        self.quality
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rows(Instant::now())
    }

    /// PLAN-MULTI-RELAY 4 (for step 5): a linked relay's list entry (its name and region) by its address.
    pub fn relay_entry(&self, address: &str) -> Option<RelayEntry> {
        self.quality
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(address)
    }

    /// The relays to open another account device through: the linked ones that are up, best first (PLAN-MULTI-RELAY
    /// 4: by what was measured, nearest first until then), then relay.json's when it is not among them (step 5 picks
    /// the shared best one instead).
    pub fn open_order(&self) -> Vec<String> {
        let primary = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            check_relay_url(&i.config.relay).unwrap_or_else(|_| i.config.relay.clone())
        };
        let links = self.relay_links();
        let order = {
            let now = Instant::now();
            let mut q = self.quality.lock().unwrap_or_else(|e| e.into_inner());
            for l in &links {
                q.set_up(&l.entry.address, l.up, now);
            }
            q.order(now)
        };
        let up = |a: &str| {
            links
                .iter()
                .any(|l| l.up && same_key(&l.entry.address) == same_key(a))
        };
        let mut out: Vec<String> = order.into_iter().filter(|a| up(a)).collect();
        for l in links.iter().filter(|l| l.up) {
            if !out
                .iter()
                .any(|a| same_key(a) == same_key(&l.entry.address))
            {
                out.push(l.entry.address.clone());
            }
        }
        if !out.iter().any(|a| same_key(a) == same_key(&primary)) {
            out.push(primary);
        }
        out
    }

    /// PLAN-MULTI-RELAY 4: a link's timed ping: its answer or loss is kept for `address`, and the next goes when due.
    pub(super) fn measure(&self, link: &mut Link, address: &str, up: bool) -> Result<(), String> {
        let now = Instant::now();
        let probe = link.probe_result(PROBE_LIMIT);
        let due = {
            let mut q = self.quality.lock().unwrap_or_else(|e| e.into_inner());
            q.set_up(address, up, now);
            match probe {
                Probe::Answered(rtt) => q.record(address, now, Some(rtt)),
                Probe::Lost => q.record(address, now, None),
                Probe::Idle | Probe::Waiting => {}
            }
            up && probe != Probe::Waiting && q.probe_due(address, now)
        };
        if due {
            link.probe()?;
        }
        Ok(())
    }

    /// PLAN-MULTI-RELAY 4: the link to `address` ended.
    pub(super) fn link_down(&self, address: &str) {
        self.quality
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_up(address, false, Instant::now());
    }

    /// PLAN-MULTI-RELAY 4: a session's own ping on `address` (None: it went unanswered).
    fn session_sample(&self, address: &str, rtt: Option<Duration>) {
        self.quality
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record(address, Instant::now(), rtt);
    }

    /// PLAN-MULTI-RELAY 4: the id the session `old` (as the relay `from` numbers it) is kept under here; None when
    /// `from` is not one of this device's relays.
    pub(super) fn on_relay(&self, i: &Inner, from: &str, old: u64) -> Option<u64> {
        let primary = check_relay_url(&i.config.relay).unwrap_or_else(|_| i.config.relay.clone());
        if same_key(from) == same_key(&primary) {
            return Some(old);
        }
        let tag = self
            .links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|l| l.tag != 0 && same_key(&l.entry.address) == same_key(from))?
            .tag;
        tagged(tag, old)
    }

    /// PLAN-MULTI-RELAY 4: account sessions left waiting for a move longer than PARK_FOR end (one thread a master).
    pub(super) fn keep_sweeping(self: &Arc<Self>) {
        if self.sweeping.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(me) = me.upgrade() else {
                    return;
                };
                let ended: Vec<String> = {
                    let mut i = me.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let over: Vec<u64> = i
                        .sessions
                        .iter()
                        .filter(|(_, s)| {
                            s.parked.is_some_and(|p| p.elapsed() >= PARK_FOR)
                                && !crate::direct::is_up(&s.direct)
                        })
                        .map(|(id, _)| *id)
                        .collect();
                    over.into_iter()
                        .filter_map(|id| i.sessions.remove(&id))
                        .map(LiveSession::end)
                        .collect()
                };
                for device in ended {
                    me.note(&format!(
                        "{device}: the session did not come back on another relay"
                    ));
                    me.log(&device, "disconnected");
                }
            }
        });
    }

    /// PLAN-MULTI-RELAY 4: an account session opened by this device (on a relay, not the home network alone) learns
    /// how to move: the relays' measurements, its keys and the other device's.
    pub(super) fn give_road(&self, c: &mut Conversation, sign: &str, seal: &str) {
        let (Some(link), Some(keys), Some(me)) =
            (c.link.as_ref(), self.device_keys(), self.me.upgrade())
        else {
            return;
        };
        let relay = link.relay().to_string();
        c.road = Some(Box::new(Road {
            master: Arc::downgrade(&me),
            keys,
            sign: sign.to_string(),
            seal: seal.to_string(),
            chooser: Chooser::new(&relay),
            probed: Instant::now(),
            looked: Instant::now(),
        }));
    }

    /// Links this device's account side to its chosen relays for `generation` (once per generation; a signed-out
    /// device keeps none). relay.json's relay is kept by `run`; the others get a thread each here.
    pub(super) fn start_links(
        self: &Arc<Self>,
        generation: u64,
        master: &Arc<crate::master::Master>,
    ) {
        let signed = self.device_keys().is_some()
            && !crate::device_trust::Trust::read(self.dir()).uid.is_empty();
        {
            let mut running = self.links_for.lock().unwrap_or_else(|e| e.into_inner());
            if !signed {
                *running = None;
                self.links.lock().unwrap_or_else(|e| e.into_inner()).clear();
                return;
            }
            if *running == Some(generation) {
                return;
            }
            *running = Some(generation);
        }
        let given = self.pick.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (list, zone) =
            given.unwrap_or_else(|| (master.relay_list(), crate::relay_pick::local_zone()));
        let primary = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            check_relay_url(&i.config.relay).unwrap_or_else(|_| i.config.relay.clone())
        };
        let chosen = crate::relay_pick::choose(
            &list,
            &primary,
            zone.as_deref(),
            crate::relay_pick::COMPUTER_RELAYS,
        );
        // PLAN-MULTI-RELAY 4: measured in the same order (what was measured about relays kept stays).
        self.quality
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_relays(&chosen);
        let links: Vec<RelayLink> = chosen
            .into_iter()
            .map(|entry| RelayLink {
                tag: if same_key(&entry.address) == same_key(&primary) {
                    0
                } else {
                    next_tag()
                },
                entry,
                up: false,
                changed: None,
                tries: 0,
                error: String::new(),
                quality: Quality::default(),
            })
            .collect();
        let names: Vec<&str> = links.iter().map(|l| l.entry.name.as_str()).collect();
        self.note(&format!("account side on the relays: {}", names.join(", ")));
        let others: Vec<(u64, String)> = links
            .iter()
            .filter(|l| l.tag != 0)
            .map(|l| (l.tag, l.entry.address.clone()))
            .collect();
        *self.links.lock().unwrap_or_else(|e| e.into_inner()) = links;
        for (tag, address) in others {
            let (me, master) = (self.clone(), master.clone());
            std::thread::spawn(move || me.link_run(generation, tag, address, master));
        }
    }

    fn set_link(&self, tag: u64, f: impl FnOnce(&mut RelayLink)) {
        if let Some(l) = self
            .links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter_mut()
            .find(|l| l.tag == tag)
        {
            f(l);
        }
    }

    /// Keeps one other relay's link while `generation` lasts, trying again after a drop or a failed try.
    fn link_run(
        self: Arc<Self>,
        generation: u64,
        tag: u64,
        address: String,
        master: Arc<crate::master::Master>,
    ) {
        let mut wait = Duration::from_secs(1);
        while self.current(generation) {
            let result = self.link_loop(generation, tag, &address, &master);
            let mut was_up = false;
            self.set_link(tag, |l| {
                was_up = l.up;
                if l.up {
                    l.changed = Some(Instant::now());
                }
                l.up = false;
                l.tries += 1;
                if let Err(e) = &result {
                    l.error = e.clone();
                }
            });
            let ended = relay_forgot(
                &mut self.inner.lock().unwrap_or_else(|e| e.into_inner()),
                |id| tag_of(id) == tag,
            );
            for device in ended {
                self.log(&device, "disconnected");
            }
            match result {
                Ok(()) => return,
                Err(e) => self.note(&format!("link to {address} ended: {e}")),
            }
            if was_up {
                wait = Duration::from_secs(1);
            }
            let until = Instant::now() + wait;
            while Instant::now() < until && self.current(generation) {
                std::thread::sleep(Duration::from_millis(200));
            }
            wait = (wait * 2).min(RETRY_MAX);
        }
    }

    /// One link to another relay: says who this computer is there (its own id on that relay) and serves the
    /// account's devices that ask for it there. Ok when the generation changed or this device signed out.
    fn link_loop(
        &self,
        generation: u64,
        tag: u64,
        address: &str,
        master: &Arc<crate::master::Master>,
    ) -> Result<(), String> {
        let (id, secret) = self.link_id(address);
        let mut link = Link::connect(address)?;
        link.send(&Msg::HelloMaster {
            master_id: id,
            secret,
        })?;
        let (tx, rx) = channel::<Msg>();
        let ended = Arc::new(AtomicBool::new(false));
        let writer = {
            let (out, ended) = (link.sender(), ended.clone());
            std::thread::spawn(move || {
                while !ended.load(Ordering::SeqCst) {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(m) => {
                            if out.send(&retag(m, |s| s & LOW)).is_err() {
                                ended.store(true, Ordering::SeqCst);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
        };
        let mut looked = Instant::now();
        let mut measured = Instant::now();
        let result = loop {
            if !self.current(generation) {
                break Ok(());
            }
            if ended.load(Ordering::SeqCst) {
                break Err("The connection to the relay ended.".to_string());
            }
            if measured.elapsed() >= MEASURE_TICK {
                measured = Instant::now();
                let up = self
                    .links
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .any(|l| l.tag == tag && l.up);
                if let Err(e) = self.measure(&mut link, address, up) {
                    break Err(e);
                }
            }
            if looked.elapsed() > KEYS_LOOK {
                looked = Instant::now();
                if self.device_keys().is_none() {
                    let mut running = self.links_for.lock().unwrap_or_else(|e| e.into_inner());
                    if *running == Some(generation) {
                        *running = None;
                    }
                    break Ok(());
                }
            }
            match link.poll() {
                Ok(Some(m)) => {
                    if let Err(e) = self.link_message(tag, address, m, &tx, master) {
                        break Err(e);
                    }
                }
                Ok(None) => {}
                Err(e) => break Err(e),
            }
        };
        ended.store(true, Ordering::SeqCst);
        let _ = writer.join();
        self.link_down(address);
        result
    }

    fn link_message(
        &self,
        tag: u64,
        address: &str,
        m: Msg,
        tx: &Sender<Msg>,
        master: &Arc<crate::master::Master>,
    ) -> Result<(), String> {
        match m {
            Msg::Welcome {
                master_id, secret, ..
            } => {
                self.save_link_id(address, &master_id, &secret);
                if let Some(keys) = self.device_keys() {
                    let proof =
                        keys.sign(crate::relay::device_hello_message(&master_id).as_bytes());
                    let _ = tx.send(Msg::DeviceHello {
                        key: keys.public().sign_key,
                        proof,
                    });
                }
                let mut name = String::new();
                self.set_link(tag, |l| {
                    l.up = true;
                    l.changed = Some(Instant::now());
                    l.tries = 0;
                    l.error.clear();
                    name = l.entry.name.clone();
                });
                self.note(&format!("account side linked on {name} ({address})"));
            }
            Msg::Error { message } => self.set_link(tag, |l| l.error = message),
            Msg::Connect {
                pairing,
                nonce,
                session,
                device,
                ..
            } => {
                let Some(id) = tagged(tag, session) else {
                    return Ok(());
                };
                match pairing.strip_prefix(ACCOUNT) {
                    Some(peer) => {
                        return self.account_connect(peer, &device, &nonce, id, tx, master);
                    }
                    None => {
                        let _ = tx.send(Msg::Reject {
                            session: id,
                            reason: "That computer takes paired devices on its own relay only."
                                .into(),
                        });
                    }
                }
            }
            m @ (Msg::Data { .. } | Msg::Close { .. }) => {
                return self.on_message(retag(m, |s| tagged(tag, s).unwrap_or(0)), tx, master);
            }
            m @ Msg::PushGone { .. } => return self.on_message(m, tx, master),
            _ => {}
        }
        Ok(())
    }

    fn links_file(&self) -> PathBuf {
        self.dir().join("relay-links.json")
    }

    /// This computer's id and secret on another relay (empty before its first welcome there).
    fn link_id(&self, address: &str) -> (String, String) {
        std::fs::read_to_string(self.links_file())
            .ok()
            .and_then(|t| {
                serde_json::from_str::<std::collections::BTreeMap<String, (String, String)>>(&t)
                    .ok()
            })
            .and_then(|m| m.get(&same_key(address)).cloned())
            .unwrap_or_default()
    }

    fn save_link_id(&self, address: &str, id: &str, secret: &str) {
        let file = self.links_file();
        let mut all: std::collections::BTreeMap<String, (String, String)> =
            std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
        let entry = (id.to_string(), secret.to_string());
        if all.get(&same_key(address)) == Some(&entry) {
            return;
        }
        all.insert(same_key(address), entry);
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, "").is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            if std::fs::write(&tmp, serde_json::to_string_pretty(&all).unwrap_or_default()).is_ok()
            {
                let _ = std::fs::rename(&tmp, &file);
            }
        }
    }
}

/// PLAN-MULTI-RELAY 4: an account session's master side parks (waits for a move) instead of ending when its relay
/// forgets it: a proven session of one of the account's devices.
pub(super) fn parks(s: &LiveSession) -> bool {
    s.pairing.starts_with(ACCOUNT) && s.proof.is_none()
}

/// PLAN-MULTI-RELAY 4: the calls an account session took, by their ids: a call the app sends again after its session
/// moved to another relay (its answer had not come) runs only once; when its answer was sent already (and lost with
/// the old relay) that answer is sent again instead.
#[derive(Default)]
pub(super) struct Calls {
    running: HashSet<u64>,
    answers: VecDeque<(u64, Vec<u8>)>,
    bytes: usize,
}

/// The parts of a line that tell a call from an answer (the rest is skipped unread).
#[derive(serde::Deserialize)]
struct Head {
    id: Option<u64>,
    cmd: Option<serde::de::IgnoredAny>,
    stream: Option<serde::de::IgnoredAny>,
}

fn head(line: &[u8]) -> Option<Head> {
    serde_json::from_slice(line).ok()
}

/// A call's id (a line with a command and a numeric id).
pub(super) fn call_id(line: &[u8]) -> Option<u64> {
    head(line).filter(|h| h.cmd.is_some()).and_then(|h| h.id)
}

/// An answer's id (a line with an id and no command or stream).
pub(super) fn answer_id(line: &[u8]) -> Option<u64> {
    head(line)
        .filter(|h| h.cmd.is_none() && h.stream.is_none())
        .and_then(|h| h.id)
}

impl Calls {
    /// A line came in. None: pass it on (a new call, or not a call). Some(None): that call is running already (sent
    /// again): dropped. Some(Some(answer)): answered already: the answer goes again.
    pub(super) fn came(calls: &Mutex<Calls>, line: &[u8]) -> Option<Option<Vec<u8>>> {
        let id = call_id(line)?;
        let mut c = calls.lock().unwrap_or_else(|e| e.into_inner());
        if c.running.contains(&id) {
            return Some(None);
        }
        if let Some((_, answer)) = c.answers.iter().find(|(i, _)| *i == id) {
            return Some(Some(answer.clone()));
        }
        c.running.insert(id);
        None
    }

    /// A line the session sends: an answer to a running call is kept for a while.
    pub(super) fn note_answer(calls: &Mutex<Calls>, line: &[u8]) {
        if calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running
            .is_empty()
        {
            return;
        }
        let Some(id) = answer_id(line) else {
            return;
        };
        let mut c = calls.lock().unwrap_or_else(|e| e.into_inner());
        if !c.running.remove(&id) {
            return;
        }
        c.bytes += line.len();
        c.answers.push_back((id, line.to_vec()));
        while c.answers.len() > ANSWERS_KEPT || c.bytes > ANSWERS_BYTES {
            match c.answers.pop_front() {
                Some((_, a)) => c.bytes -= a.len(),
                None => break,
            }
        }
    }
}

/// PLAN-MULTI-RELAY 4: what an account session this device opened needs to move to another relay.
pub(super) struct Road {
    master: std::sync::Weak<RelayMaster>,
    keys: Arc<crate::device_keys::DeviceKeys>,
    sign: String,
    seal: String,
    chooser: Chooser,
    /// When the session last pinged its relay, and last looked at its road.
    probed: Instant,
    looked: Instant,
}

impl Conversation {
    /// PLAN-MULTI-RELAY 4 (for step 5): the relay this session is on now (its list entry when it is a linked relay;
    /// None on the home network alone).
    pub fn relay_now(&self) -> Option<RelayEntry> {
        let address = match &self.road {
            Some(road) => road.chooser.current().to_string(),
            None => self.link.as_ref()?.relay().to_string(),
        };
        let known = self
            .road
            .as_ref()
            .and_then(|r| r.master.upgrade())
            .and_then(|m| m.relay_entry(&address));
        Some(known.unwrap_or(RelayEntry {
            name: address.clone(),
            address,
            region: Default::default(),
            stopped: false,
        }))
    }

    /// PLAN-MULTI-RELAY 4: the reader calls this about once a second, and with `ended` when the relay session ended.
    /// The session pings its relay now and then; when it should be on another relay (its relay stalled or ended,
    /// stayed clearly slow, or the preferred relay has been good again for a while) it is opened there and the other
    /// device takes it up (RESUME with the relay it was on): answered is the moved session, carrying what was still
    /// under way on the old relay first. None: it stays (ended: there is nowhere to go, it ends as before). Nothing
    /// moves while a home link carries the lines.
    pub fn look_road(&mut self, ended: bool) -> Option<Conversation> {
        if self.cut.load(Ordering::SeqCst) || (!ended && crate::direct::is_up(&self.direct)) {
            return None;
        }
        if !ended
            && self
                .road
                .as_ref()
                .is_some_and(|r| r.looked.elapsed() < Duration::from_millis(900))
        {
            return None;
        }
        let mut road = self.road.take()?;
        road.looked = Instant::now();
        let fresh = self.next_road(&mut road, ended);
        match fresh {
            Some(mut fresh) => {
                fresh.road = Some(road);
                Some(fresh)
            }
            None => {
                self.road = Some(road);
                None
            }
        }
    }

    fn next_road(&mut self, road: &mut Road, ended: bool) -> Option<Conversation> {
        let master = road.master.upgrade()?;
        let current = road.chooser.current().to_string();
        let mut stalled = ended;
        if ended {
            master.session_sample(&current, None);
        } else {
            let link = self.link.as_mut()?;
            match link.probe_result(PROBE_LIMIT) {
                Probe::Answered(rtt) => master.session_sample(&current, Some(rtt)),
                Probe::Lost => {
                    master.session_sample(&current, None);
                    stalled = true;
                }
                Probe::Waiting => {}
                Probe::Idle if road.probed.elapsed() >= SESSION_PROBE => {
                    road.probed = Instant::now();
                    stalled |= link.probe().is_err();
                }
                Probe::Idle => {}
            }
        }
        let target = {
            let q = master.quality.lock().unwrap_or_else(|e| e.into_inner());
            road.chooser.next(&q, Instant::now(), stalled)
        }?;
        match self.move_to(road, &target, ended) {
            Some(fresh) => {
                master.note(&format!(
                    "a session moved from {current} to {target}{}",
                    if stalled { " (its relay stalled)" } else { "" }
                ));
                road.chooser.moved(&target);
                Some(fresh)
            }
            None => {
                // Not taken up there: it counts as a drop, so the next look tries another relay.
                master.session_sample(&target, None);
                None
            }
        }
    }

    /// Opens the session on `target` and has the other device take it up there.
    fn move_to(&mut self, road: &Road, target: &str, ended: bool) -> Option<Conversation> {
        let mut fresh = open_account_session(target, &road.keys, &road.sign, &road.seal).ok()?;
        let from = road.chooser.current();
        if fresh
            .send_line(&format!("{RESUME}{} {from}", self.session))
            .is_err()
        {
            fresh.close();
            return None;
        }
        let until = Instant::now() + MOVE_WAIT;
        loop {
            if Instant::now() > until {
                fresh.close();
                return None;
            }
            match fresh.poll_line() {
                Ok(Some(l)) if l == RESUMED => break,
                Ok(Some(l)) => fresh.early.push_back(l),
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        // What was still under way on the old relay comes first (its relay session ends with the other device's
        // close, which follows the last of it).
        let mut first: VecDeque<String> = std::mem::take(&mut self.early);
        if !ended {
            let until = Instant::now() + DRAIN_WAIT;
            while Instant::now() < until {
                match self.poll_relay(true) {
                    Ok(Some(l)) => first.push_back(l),
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        }
        first.extend(fresh.early.drain(..));
        fresh.early = first;
        fresh.direct = self.direct.clone();
        fresh.home = self.home.take();
        fresh.cut = self.cut.clone();
        Some(fresh)
    }

    /// PLAN-MULTI-RELAY 4: the lines that came before the reader looked (after a move: the old relay's last ones).
    pub fn take_early(&mut self) -> Vec<String> {
        self.early.drain(..).collect()
    }
}

#[cfg(test)]
#[path = "relay_links_tests.rs"]
mod tests;
