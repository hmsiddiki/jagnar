//! One master as the phone reaches it: the same lines as the desktop's relay connection (src-tauri/src/remote.rs,
//! start_relay): `{"id", "cmd", "args"}` out, `{"id", "ok"|"err"}` and `{"stream", "event"}` back. Lines go over
//! the direct link while one is up, else over the relay session, which stays open quietly and takes them again the
//! moment the direct link drops.

use crate::devices::AccountPeer;
use crate::relay_client::{Conversation, Paired};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
        let (tx, rx) = mpsc::channel::<String>();
        let inner = Arc::new(Inner {
            out: Mutex::new(Some(tx)),
            closed: AtomicBool::new(false),
            ended: Arc::new(AtomicBool::new(false)),
            told: AtomicBool::new(false),
            pending: Mutex::default(),
            streams: Mutex::default(),
            next: AtomicU64::new(0),
            direct: Default::default(),
            on_change: Arc::new(on_change),
        });
        // An older master leaves the ask, and everything stays on the relay.
        let _ = conversation.send_line(crate::direct::ASK);
        {
            let (out, ended, direct) = (
                conversation.sender(),
                inner.ended.clone(),
                inner.direct.clone(),
            );
            std::thread::spawn(move || {
                while !ended.load(Ordering::SeqCst) {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(line) => {
                            if crate::direct::try_send(&direct, line.as_bytes()) {
                                continue;
                            }
                            if out.send_line(&line).is_err() {
                                ended.store(true, Ordering::SeqCst);
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            out.close();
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
                match conversation.poll_line() {
                    Ok(Some(line)) => match line.strip_prefix(crate::direct::OFFER) {
                        Some(offer) => go_direct(&c, &conversation, &proof, offer),
                        None => c.on_line(&line),
                    },
                    Ok(None) => {}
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
        if let Err(e) = self.send(&json!({"id": id, "cmd": cmd, "args": args})) {
            lock(&self.inner.pending).remove(&id);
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
        } else if let Some(n) = msg["id"].as_u64()
            && let Some(tx) = lock(&self.pending).remove(&n)
        {
            let reply = match msg.get("err") {
                Some(e) => Err(e.as_str().unwrap_or("Error").to_string()),
                None => Ok(msg["ok"].clone()),
            };
            let _ = tx.send(reply);
        }
    }

    /// The session is over: waiting calls and streams end; the app is told once, unless it closed on purpose.
    fn finish(&self) {
        lock(&self.streams).clear();
        lock(&self.pending).clear();
        if !self.closed.load(Ordering::SeqCst) && !self.told.swap(true, Ordering::SeqCst) {
            (self.on_change)(Change::Ended);
        }
    }
}

/// The master offered a direct road: tried on a thread of its own (the relay session carries on meanwhile).
fn go_direct(c: &Arc<Inner>, conversation: &Conversation, proof: &Proof, offer: &str) {
    let Ok(offer) = serde_json::from_str::<crate::direct::Offer>(offer) else {
        return;
    };
    let (c, asker) = (c.clone(), conversation.sender());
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
                    let _ = asker.send_line(crate::direct::ASK);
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
