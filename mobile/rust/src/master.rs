//! One master as the phone reaches it: the same lines as the desktop's relay connection (src-tauri/src/remote.rs,
//! start_relay): `{"id", "cmd", "args"}` out, `{"id", "ok"|"err"}` and `{"stream", "event"}` back. Lines go over
//! the direct link while one is up, else over the relay session, which stays open quietly and takes them again the
//! moment the direct link drops.
//!
//! PLAN-MULTI-RELAY 7: a session with one of the account's computers moves to another relay when its relay stalls or
//! drops, as a computer's does (relay_links.rs `look_road`, remote.rs): the computer keeps it waiting a while, takes
//! it up on the new relay (RESUME) and sends again what the old one swallowed; the calls still waiting for their
//! answer are sent again with their ids (the computer runs each once and sends a lost answer again).

use crate::devices::AccountPeer;
use crate::relay_client::{Conversation, ConversationSender, Paired, RoadHome};
use crate::relay_list::RelayEntry;
use crate::roads::Roads;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Reply = Result<Value, String>;

/// Where a call's events go (a run's progress, a chat's words) while the caller listens.
pub type Events = mpsc::Sender<Value>;

/// What the app is told about a connection without asking.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// The road changed: true straight over the home network, false back on the relay.
    Road { direct: bool },
    /// The connection ended by itself (network gone, the master stopped or removed this phone). Not told after
    /// `close`.
    Ended,
}

type OnChange = Arc<dyn Fn(Change) + Send + Sync>;
/// Where lines go over the relay now (a session that moves to another relay gets a new one).
type RelayOut = Arc<Mutex<ConversationSender>>;

const GONE: &str = "The connection to the master has ended.";
/// How long a failed or dropped direct link waits before it is asked for again (as on the desktop).
const ASK_AGAIN_AFTER_DROP: Duration = Duration::from_secs(60);
const ASK_AGAIN_AFTER_FAIL: Duration = Duration::from_secs(300);

/// Pairs this phone with the master showing `code` on `relay`. Keep what comes back (the key in the phone's secure
/// store, step 4): it is all `Master::connect` needs. `phone_id`: this phone's id on the Jagnar account (its row on
/// jagnar.com), so removing the phone there cuts it off from this master too.
pub fn pair(relay: &str, code: &str, phone_name: &str, phone_id: &str) -> Result<Paired, String> {
    crate::relay_client::pair(relay, code, phone_name, phone_id)
}

/// What proves both sides on a direct link: the pairing key, or both devices' keys on the account.
#[derive(Clone)]
enum Proof {
    Pairing(Paired),
    Account(AccountPeer),
}

struct Inner {
    /// Lines to the master (one sender thread takes them to the direct link or the relay).
    out: Mutex<Option<mpsc::Sender<String>>>,
    /// Closed on purpose (`close`, dropped).
    closed: AtomicBool,
    /// The session is over, either way.
    ended: Arc<AtomicBool>,
    /// The app was told of the end.
    told: AtomicBool,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    streams: Mutex<HashMap<String, Events>>,
    next: AtomicU64,
    direct: crate::direct::Slot,
    on_change: OnChange,
    /// PLAN-MULTI-RELAY 7: an account session's calls still waiting for their answer (their lines, and when each
    /// went), sent again after a move; None for a paired master (its session does not move).
    unanswered: Mutex<Option<HashMap<u64, (String, Instant)>>>,
    /// The relay the session is on now (None: not known).
    relay: Mutex<Option<RelayEntry>>,
    /// What an account session measured about its relays, and its log (None for a paired master).
    roads: Option<Arc<Roads>>,
    /// The push token last given (sent again after a move: a line the old relay swallowed is not sent again by
    /// itself, and the master keeps it once more harmlessly).
    push: Mutex<Option<String>>,
    /// A direct road was asked for and no offer has come yet (asked again after a move, for the same reason).
    asking: AtomicBool,
    /// PLAN-MULTI-RELAY 9: until when the relay road is looked at as if a call were late (a check asked for).
    check_until: Mutex<Option<Instant>>,
}

/// A live connection to one master. Dropping it closes it.
pub struct Master {
    inner: Arc<Inner>,
}

impl Master {
    /// Opens a sealed session with a paired master and asks for a direct road (taken when the master offers one
    /// this phone can reach). `on_change` hears road changes and the end.
    pub fn connect(
        paired: &Paired,
        on_change: impl Fn(Change) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let conversation = crate::relay_client::open_session(paired)?;
        Ok(Self::start(
            conversation,
            Proof::Pairing(paired.clone()),
            on_change,
        ))
    }

    /// PLAN-ACCOUNT-DEVICES 8: a computer of this phone's Jagnar account, over a sealed account link that is already
    /// open (devices.rs `open_link`, which gives `peer` too). The same lines and the same direct road as with a paired
    /// master.
    pub fn connect_account(
        conversation: Conversation,
        peer: AccountPeer,
        on_change: impl Fn(Change) + Send + Sync + 'static,
    ) -> Self {
        Self::start(conversation, Proof::Account(peer), on_change)
    }

    fn start(
        mut conversation: Conversation,
        proof: Proof,
        on_change: impl Fn(Change) + Send + Sync + 'static,
    ) -> Self {
        // PLAN-MULTI-RELAY 7: a session with one of the account's computers moves to another relay when its own gets
        // bad; what it measures and the relays it may go to are kept here.
        let roads = match &proof {
            Proof::Account(peer) => {
                let current = conversation
                    .relay_now()
                    .map(|r| r.address)
                    .unwrap_or_default();
                let roads = Arc::new(Roads::new(&peer.sign, &current));
                let home: Arc<dyn RoadHome> = roads.clone();
                conversation.set_road(
                    Arc::downgrade(&home),
                    peer.keys.clone(),
                    &peer.sign,
                    &peer.seal,
                );
                Some(roads)
            }
            Proof::Pairing(_) => None,
        };
        let moves = roads.is_some();
        let (tx, rx) = mpsc::channel::<String>();
        let inner = Arc::new(Inner {
            out: Mutex::new(Some(tx)),
            closed: AtomicBool::new(false),
            ended: Arc::new(AtomicBool::new(false)),
            told: AtomicBool::new(false),
            pending: Mutex::default(),
            streams: Mutex::default(),
            next: AtomicU64::new(0),
            // The conversation's own slot: a session that moves keeps it, and does not move while it is up.
            direct: conversation.direct_slot(),
            on_change: Arc::new(on_change),
            unanswered: Mutex::new(moves.then(HashMap::new)),
            relay: Mutex::new(conversation.relay_now()),
            roads,
            push: Mutex::default(),
            asking: AtomicBool::new(true),
            check_until: Mutex::default(),
        });
        // An older master leaves the ask, and everything stays on the relay.
        let _ = conversation.send_line(crate::direct::ASK);
        let relay_out: RelayOut = Arc::new(Mutex::new(conversation.sender()));
        {
            let (relay_out, ended, direct) =
                (relay_out.clone(), inner.ended.clone(), inner.direct.clone());
            std::thread::spawn(move || {
                while !ended.load(Ordering::SeqCst) {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(line) => {
                            if crate::direct::try_send(&direct, line.as_bytes()) {
                                continue;
                            }
                            // PLAN-MULTI-RELAY 7: an account session's line that finds its relay gone is not the
                            // end: the reader moves the session, and a call among them is sent again there.
                            let out = lock(&relay_out).clone();
                            if out.send_line(&line).is_err() && !moves {
                                ended.store(true, Ordering::SeqCst);
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            lock(&relay_out).close();
                            ended.store(true, Ordering::SeqCst);
                        }
                    }
                }
            });
        }
        let c = inner.clone();
        std::thread::spawn(move || {
            loop {
                if c.closed.load(Ordering::SeqCst) {
                    conversation.close();
                    break;
                }
                if c.ended.load(Ordering::SeqCst) {
                    break;
                }
                // PLAN-MULTI-RELAY 7: the session moves to a better relay when its own gets bad; a call unanswered
                // too long has it check its road at once.
                if moves
                    && let Some(fresh) = conversation
                        .look_road(false, c.call_late(crate::relay_client::CALL_LATE) || c.checking())
                {
                    conversation = fresh;
                    c.moved(&mut conversation, &relay_out);
                    continue;
                }
                match conversation.poll_line() {
                    Ok(Some(line)) => match line.strip_prefix(crate::direct::OFFER) {
                        Some(offer) => {
                            c.asking.store(false, Ordering::SeqCst);
                            go_direct(&c, &conversation, &relay_out, &proof, offer)
                        }
                        None => c.on_line(&line),
                    },
                    Ok(None) => {}
                    // PLAN-MULTI-RELAY 7: its relay session ended: it goes on on another relay (none: it ends).
                    Err(_) if moves => match conversation.look_road(true, false) {
                        Some(fresh) => {
                            conversation = fresh;
                            c.moved(&mut conversation, &relay_out);
                        }
                        None => break,
                    },
                    Err(_) => break,
                }
            }
            c.ended.store(true, Ordering::SeqCst);
            c.finish();
        });
        Self { inner }
    }

    /// Calls a master command and waits for its answer (as long as it takes: a run can be long; it ends with an
    /// error when the connection does). With `events`, what the command streams goes there until it is dropped.
    pub fn call(&self, cmd: &str, args: Value, events: Option<Events>) -> Result<Value, String> {
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst) + 1;
        let mut args = args;
        if let Some(ch) = events {
            let name = format!("s{id}");
            lock(&self.inner.streams).insert(name.clone(), ch);
            if !args.is_object() {
                args = json!({});
            }
            args["onEvent"] = json!(name);
        }
        let (tx, rx) = mpsc::channel();
        lock(&self.inner.pending).insert(id, tx);
        let msg = json!({"id": id, "cmd": cmd, "args": args});
        if let Some(kept) = lock(&self.inner.unanswered).as_mut() {
            kept.insert(id, (msg.to_string(), Instant::now()));
        }
        if let Err(e) = self.send(&msg) {
            lock(&self.inner.pending).remove(&id);
            if let Some(kept) = lock(&self.inner.unanswered).as_mut() {
                kept.remove(&id);
            }
            return Err(e);
        }
        rx.recv().unwrap_or_else(|_| Err(GONE.into()))
    }

    /// Sends a command without waiting for its answer.
    pub fn tell(&self, cmd: &str, args: Value) -> Result<(), String> {
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(&json!({"id": id, "cmd": cmd, "args": args}))
    }

    /// True while lines go straight to the master over the home network.
    pub fn is_direct(&self) -> bool {
        crate::direct::is_up(&self.inner.direct)
    }

    /// Ends the direct link only, as a network that went away does: lines go over the relay again (for the tests).
    #[doc(hidden)]
    pub fn drop_direct(&self) {
        crate::direct::close_slot(&self.inner.direct);
    }

    pub fn is_open(&self) -> bool {
        !self.inner.ended.load(Ordering::SeqCst)
    }

    /// PLAN-MULTI-RELAY 7: the relay the session is on now (its list entry as the computer named it; None when not
    /// known).
    pub fn relay_now(&self) -> Option<RelayEntry> {
        lock(&self.inner.relay).clone()
    }

    /// PLAN-MULTI-RELAY 9: the app came back to the front (where Android may have let the link die): the direct link
    /// is pinged and ends when it does not answer; an account session's relay road is pinged at once and moves when it
    /// does not answer (instead of at the next ping, up to 10 s later). A dead paired session ends as before.
    pub fn check(&self) {
        if self.inner.ended.load(Ordering::SeqCst) {
            return;
        }
        crate::direct::check(&self.inner.direct);
        *lock(&self.inner.check_until) = Some(
            Instant::now() + crate::relay_quality::PROBE_LIMIT + Duration::from_secs(2),
        );
    }

    /// PLAN-MULTI-RELAY 7: what an account session logged about its relays (moves), oldest first.
    pub fn road_notes(&self) -> Vec<String> {
        self.inner
            .roads
            .as_ref()
            .map(|r| r.notes())
            .unwrap_or_default()
    }

    /// Ends the connection (the master's session ends too). Waiting calls get an error; nothing is told.
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.ended.store(true, Ordering::SeqCst);
        lock(&self.inner.out).take();
        if let Some(out) = lock(&self.inner.direct).take() {
            out.close();
        }
        self.inner.finish();
    }

    /// Mobile step 11: gives the master this phone's push token (empty: no pushes for this phone). It is a line of
    /// its own that the master keeps with this pairing; an older master leaves it.
    pub fn push_token(&self, token: &str) -> Result<(), String> {
        let token = crate::relay_client::push_token(token).ok_or("This is not a push token.")?;
        if self.inner.ended.load(Ordering::SeqCst) {
            return Err(GONE.into());
        }
        *lock(&self.inner.push) = Some(token.to_string());
        lock(&self.inner.out)
            .as_ref()
            .ok_or(GONE)?
            .send(format!("{}{token}", crate::relay_client::PUSH_LINE))
            .map_err(|_| GONE.to_string())
    }

    fn send(&self, msg: &Value) -> Result<(), String> {
        if self.inner.ended.load(Ordering::SeqCst) {
            return Err(GONE.into());
        }
        let out = lock(&self.inner.out);
        out.as_ref()
            .ok_or(GONE)?
            .send(msg.to_string())
            .map_err(|_| GONE.to_string())
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        self.close();
    }
}

impl Inner {
    /// One line from the master: an answer to a call, or an event for a stream.
    fn on_line(&self, line: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if let Some(stream) = msg["stream"].as_str() {
            let mut streams = lock(&self.streams);
            // A stream nobody listens to any more is forgotten.
            if let Some(sink) = streams.get(stream)
                && sink.send(msg["event"].clone()).is_err()
            {
                streams.remove(stream);
            }
        } else if let Some(n) = msg["id"].as_u64() {
            if let Some(kept) = lock(&self.unanswered).as_mut() {
                kept.remove(&n);
            }
            if let Some(tx) = lock(&self.pending).remove(&n) {
                let reply = match msg.get("err") {
                    Some(e) => Err(e.as_str().unwrap_or("Error").to_string()),
                    None => Ok(msg["ok"].clone()),
                };
                let _ = tx.send(reply);
            }
        }
    }

    /// PLAN-MULTI-RELAY 7: the session moved to another relay: what was still under way on the old one is read first,
    /// then the calls whose answers have not come are sent again, in order (as remote.rs `moved` does on a computer).
    fn moved(&self, conversation: &mut Conversation, relay_out: &RelayOut) {
        *lock(&self.relay) = conversation.relay_now();
        let out = conversation.sender();
        *lock(relay_out) = out.clone();
        for line in conversation.take_early() {
            self.on_line(&line);
        }
        let mut again: Vec<(u64, String)> = lock(&self.unanswered)
            .iter()
            .flatten()
            .map(|(id, (line, _))| (*id, line.clone()))
            .collect();
        again.sort();
        for (_, line) in again {
            let _ = out.send_line(&line);
        }
        // What was told without an answer may have been lost with the old relay: the push token and a direct ask
        // still unanswered go again (a direct link that is up keeps the session from moving at all).
        if let Some(token) = lock(&self.push).clone() {
            let _ = out.send_line(&format!("{}{token}", crate::relay_client::PUSH_LINE));
        }
        if self.asking.load(Ordering::SeqCst) && !crate::direct::is_up(&self.direct) {
            let _ = out.send_line(crate::direct::ASK);
        }
    }

    /// PLAN-MULTI-RELAY 9: a check asked for is under way.
    fn checking(&self) -> bool {
        let mut until = lock(&self.check_until);
        match *until {
            Some(t) if Instant::now() < t => true,
            Some(_) => {
                *until = None;
                false
            }
            None => false,
        }
    }

    /// PLAN-MULTI-RELAY 7: a call has waited longer than `limit` for its answer.
    fn call_late(&self, limit: Duration) -> bool {
        lock(&self.unanswered)
            .iter()
            .flatten()
            .any(|(_, (_, at))| at.elapsed() > limit)
    }

    /// The session is over: waiting calls and streams end; the app is told once, unless it closed on purpose.
    fn finish(&self) {
        lock(&self.streams).clear();
        lock(&self.pending).clear();
        if let Some(kept) = lock(&self.unanswered).as_mut() {
            kept.clear();
        }
        if !self.closed.load(Ordering::SeqCst) && !self.told.swap(true, Ordering::SeqCst) {
            (self.on_change)(Change::Ended);
        }
    }
}

/// The master offered a direct road: tried on a thread of its own (the relay session carries on meanwhile). The ask
/// again later goes on the relay the session is on then (it may have moved).
fn go_direct(
    c: &Arc<Inner>,
    conversation: &Conversation,
    relay_out: &RelayOut,
    proof: &Proof,
    offer: &str,
) {
    let Ok(offer) = serde_json::from_str::<crate::direct::Offer>(offer) else {
        return;
    };
    let (c, asker) = (c.clone(), relay_out.clone());
    let (proof, session) = (proof.clone(), conversation.session());
    std::thread::spawn(move || {
        let ask_later = |wait: Duration| {
            let (c, asker) = (c.clone(), asker.clone());
            move || {
                if c.closed.load(Ordering::SeqCst) || c.ended.load(Ordering::SeqCst) {
                    return;
                }
                (c.on_change)(Change::Road { direct: false });
                std::thread::sleep(wait);
                if !c.closed.load(Ordering::SeqCst) && !c.ended.load(Ordering::SeqCst) {
                    c.asking.store(true, Ordering::SeqCst);
                    let _ = lock(&asker).send_line(crate::direct::ASK);
                }
            }
        };
        let dropped = ask_later(ASK_AGAIN_AFTER_DROP);
        let tried = match &proof {
            Proof::Pairing(paired) => join_paired(&c, paired, &offer, session, dropped),
            Proof::Account(peer) => join_account(&c, peer, &offer, session, dropped),
        };
        match tried {
            // Closed while the link was being made: it ends too.
            Ok(()) if c.closed.load(Ordering::SeqCst) => crate::direct::close_slot(&c.direct),
            Ok(()) => (c.on_change)(Change::Road { direct: true }),
            Err(_) => ask_later(ASK_AGAIN_AFTER_FAIL)(),
        }
    });
}

/// A direct link proven by the pairing key. `dropped` is called when it ends.
fn join_paired(
    c: &Arc<Inner>,
    paired: &Paired,
    offer: &crate::direct::Offer,
    session: u64,
    dropped: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let key = crate::relay::unb64(&paired.key)?;
    let key = <[u8; 32]>::try_from(key).map_err(|_| "This kept pairing is not whole.")?;
    let lines = c.clone();
    crate::direct::connect(
        offer,
        &key,
        &paired.pairing,
        session,
        &c.direct,
        move |l| lines.on_line(&String::from_utf8_lossy(&l)),
        dropped,
    )
    .map(|_| ())
}

/// A direct link to a computer of the same account, proven by both device keys (home.rs), as between two computers.
/// `dropped` is called when it ends.
fn join_account(
    c: &Arc<Inner>,
    peer: &AccountPeer,
    offer: &crate::direct::Offer,
    session: u64,
    dropped: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let mut last = "no address offered".to_string();
    for ip in offer.addrs.iter().filter_map(|a| a.parse().ok()) {
        let addr = std::net::SocketAddr::new(ip, offer.port);
        match crate::home::link(&peer.keys, &peer.sign, &peer.seal, addr, session, &c.direct) {
            Ok((incoming, _)) => {
                let lines = c.clone();
                std::thread::spawn(move || {
                    // Ends when the link does.
                    for l in incoming {
                        lines.on_line(&String::from_utf8_lossy(&l));
                    }
                    dropped();
                });
                return Ok(());
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
