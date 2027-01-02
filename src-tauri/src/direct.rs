//! sl1 S3: direct links on the same network. Two paired computers at home reach each other in a few ms instead of
//! going out to the relay and back (~120 ms a call). Nothing is set up by anyone: once a relay session is open the app
//! asks for a direct road inside it (sealed, so the relay sees nothing), the master answers with its private-network
//! addresses and port, and the app tries them. Only a paired app gets in: both sides prove they hold the pairing key
//! before a line passes. The relay session stays open, quiet, and takes the lines again the moment the direct link
//! drops. PLAN-ACCOUNT-DEVICES 1: the direct link does not fall with its relay session (every home internet stall
//! ended the relay sessions, and the direct links with them); it carries the session alone while the app opens a new
//! relay session underneath and joins it to the same session (relay_client::RESUME).

use crate::relay::{Session, b64, random_bytes, unb64};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The first port a master listens on for direct links; the next ones are tried when it is taken. The installer's
/// private-network firewall rule covers PORT..PORT+PORTS.
pub const PORT: u16 = 47444;
pub const PORTS: u16 = 11;
/// The app's ask inside a relay session, and the start of the master's answer (an Offer as JSON after it). Neither is
/// JSON, so an older master's core leaves the ask, and an older app never asks.
pub const ASK: &str = "\u{2}direct?";
pub const OFFER: &str = "\u{2}direct ";
/// How long a quiet direct link waits before it pings, and how long it may stay silent before it counts as dead.
/// PLAN-MULTI-RELAY 8: a ping is answered now, so once the other side has answered one the link pings after 10 s
/// and is dead after 20 s silent (a phone leaving the house notices in 20 s, not 45 s, and the computer's side does
/// too); with an older side, which never answers, it keeps the old 15 s pings and 45 s.
const QUIET: Duration = Duration::from_secs(15);
const DEAD_OLD: Duration = Duration::from_secs(45);
const PING_ANSWERED: Duration = Duration::from_secs(10);
const DEAD_ANSWERED: Duration = Duration::from_secs(20);
/// How often the reader looks at the time while nothing comes.
const TICK: Duration = Duration::from_secs(1);
/// An empty frame that comes within this of our ping is its answer.
const ANSWER_WINDOW: Duration = Duration::from_secs(3);
/// A ping is answered only when this side has sent nothing for this long (else what it sent serves, and an answer
/// is never answered in turn).
const ANSWER_GAP: Duration = Duration::from_secs(3);
pub(crate) const TRY_LIMIT: Duration = Duration::from_millis(300);
pub(crate) const HANDSHAKE_LIMIT: Duration = Duration::from_secs(3);
pub(crate) const HELLO_MAX: usize = 4096;
const FRAME_MAX: usize = (512 << 20) + 1024;
const PROOF_APP: &[u8] = b"jagnar direct link: app";
const PROOF_MASTER: &[u8] = b"jagnar direct link: master";
/// Failed tries from one address before it is held off, and for how long.
const FAILS: usize = 5;
const HOLD_OFF: Duration = Duration::from_secs(60);

/// Where a master can be reached directly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub port: u16,
    pub addrs: Vec<String>,
}

/// A private-network (or this computer's own) address: the only kind offered and the only kind let in.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback(),
        IpAddr::V6(a) => {
            a.is_loopback()
                || (a.segments()[0] & 0xfe00) == 0xfc00
                || a.to_ipv4_mapped()
                    .is_some_and(|m| m.is_private() || m.is_loopback())
        }
    }
}

/// This computer's private-network addresses (the ones its traffic leaves from; no packet is sent to find them).
pub fn local_addresses() -> Vec<IpAddr> {
    let mut out = Vec::new();
    for (bind, to) in [("0.0.0.0:0", "198.51.100.1:9"), ("[::]:0", "[fd00::1]:9")] {
        if let Ok(s) = UdpSocket::bind(bind)
            && s.connect(to).is_ok()
            && let Ok(a) = s.local_addr()
            && private(a.ip())
            && !a.ip().is_loopback()
            && !out.contains(&a.ip())
        {
            out.push(a.ip());
        }
    }
    if cfg!(test) || loopback_only() {
        out.push(IpAddr::from([127, 0, 0, 1]));
    }
    if loopback_only() {
        out.retain(|a| a.is_loopback());
    }
    out
}

/// For checks with two masters on one computer (scripts/sl1-measure.mjs): direct links stay on this computer's own
/// address, so no firewall is asked about a scratch program.
fn loopback_only() -> bool {
    std::env::var_os("JAGNAR_DIRECT_LOOPBACK").is_some()
}

pub(crate) fn write_frame(w: &mut impl Write, b: &[u8]) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4 + b.len());
    buf.extend_from_slice(&(b.len() as u32).to_be_bytes());
    buf.extend_from_slice(b);
    w.write_all(&buf)?;
    w.flush()
}

pub(crate) fn read_frame(r: &mut impl Read, max: usize) -> std::io::Result<Vec<u8>> {
    let mut n = [0u8; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_be_bytes(n) as usize;
    if n > max {
        return Err(std::io::Error::other("frame too long"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    Ok(b)
}

/// The sending half of a direct link (one line a frame, packed when long, sealed).
pub struct Out {
    id: u64,
    stream: TcpStream,
    crypto: Session,
    /// When this side last sent anything on the link.
    sent: Instant,
    /// PLAN-MULTI-RELAY 9: a check asked for now (the app came back to the front): when its ping went.
    check_at: Option<Instant>,
}

impl Out {
    pub fn send_line(&mut self, line: &[u8]) -> Result<(), String> {
        let packed = crate::relay_client::pack(line);
        let sealed = self.crypto.seal(packed.as_deref().unwrap_or(line))?;
        self.sent = Instant::now();
        write_frame(&mut self.stream, &sealed).map_err(|e| e.to_string())
    }

    /// Ends the link both ways (its reader on either side hears the end at once).
    pub fn close(self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    fn ping(&mut self) -> Result<(), String> {
        self.send_line(b"")
    }
}

/// Where a session's lines go directly while a direct link is up (None: over the relay).
pub type Slot = Arc<Mutex<Option<Out>>>;

/// Sends a line on the direct link when there is one; false means the caller sends it over the relay (a link that
/// failed just now is taken out of the slot first).
pub fn try_send(slot: &Slot, line: &[u8]) -> bool {
    let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
    match s.as_mut().map(|o| o.send_line(line)) {
        Some(Ok(())) => true,
        Some(Err(_)) => {
            *s = None;
            false
        }
        None => false,
    }
}

/// Ends the session's direct link, if one is up: its reader stops, so nothing more comes in on it.
pub fn close_slot(slot: &Slot) {
    if let Some(o) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
        o.close();
    }
}

/// PLAN-MULTI-RELAY 9: checks the direct link now (the phone came back to the front, where Android may have let it
/// die): it is pinged, and with a side that answers pings it ends when no answer comes within ANSWER_WINDOW.
pub fn check(slot: &Slot) {
    let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(o) = s.as_mut() {
        match o.ping() {
            Ok(()) => o.check_at = Some(Instant::now()),
            Err(_) => *s = None,
        }
    }
}

pub fn is_up(slot: &Slot) -> bool {
    slot.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// PLAN-MULTI-RELAY 8: what a direct link's reader does about silence, by the clock.
#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Ping,
    Dead,
}

struct Quiet {
    heard: Instant,
    pinged: Option<Instant>,
    /// The other side has answered a ping (a side built since PLAN-MULTI-RELAY 8).
    answers: bool,
}

impl Quiet {
    fn new(now: Instant) -> Self {
        Self {
            heard: now,
            pinged: None,
            answers: false,
        }
    }

    /// Something came (`empty`: a ping or an answer).
    fn heard(&mut self, now: Instant, empty: bool) {
        if empty
            && self
                .pinged
                .is_some_and(|p| now.saturating_duration_since(p) <= ANSWER_WINDOW)
        {
            self.answers = true;
        }
        self.pinged = None;
        self.heard = now;
    }

    fn next(&mut self, now: Instant) -> Step {
        let (ping_after, dead_after) = if self.answers {
            (PING_ANSWERED, DEAD_ANSWERED)
        } else {
            (QUIET, DEAD_OLD)
        };
        let silent = now.saturating_duration_since(self.heard);
        if silent >= dead_after {
            return Step::Dead;
        }
        let since_ping = self.pinged.map(|p| now.saturating_duration_since(p));
        if silent >= ping_after && since_ping.is_none_or(|d| d >= ping_after) {
            self.pinged = Some(now);
            return Step::Ping;
        }
        Step::Wait
    }
}

/// Reads a direct link's lines until it ends (pinging while it is quiet), then takes it out of the slot if it is
/// still the one there. Empty lines are pings and are not passed on.
fn read_lines(
    mut stream: TcpStream,
    mut crypto: Session,
    slot: Slot,
    id: u64,
    mut on_line: impl FnMut(Vec<u8>),
) {
    let _ = stream.set_read_timeout(Some(TICK));
    let watching = watch_network(&stream);
    let mut quiet = Quiet::new(Instant::now());
    loop {
        let now = match read_frame(&mut stream, FRAME_MAX) {
            Ok(f) => {
                let Ok(plain) = crypto.open(&f) else { break };
                let now = Instant::now();
                quiet.heard(now, plain.is_empty());
                if plain.is_empty() {
                    // A ping (or the answer to ours): answered when this side has been quiet itself.
                    let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
                    // The answer to a check's ping (`check`) shows the other side answers too.
                    if let Some(at) = s.as_ref().filter(|o| o.id == id).and_then(|o| o.check_at)
                        && now.saturating_duration_since(at) <= ANSWER_WINDOW
                    {
                        quiet.answers = true;
                    }
                    if let Some(o) = s.as_mut().filter(|o| o.id == id)
                        && o.sent.elapsed() >= ANSWER_GAP
                        && o.ping().is_err()
                    {
                        *s = None;
                        break;
                    }
                    continue;
                }
                match crate::relay_client::unpack(plain) {
                    Ok(line) => on_line(line),
                    Err(_) => break,
                }
                now
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Instant::now()
            }
            Err(_) => break,
        };
        // A check asked for (`check`): an answer, or anything at all, must have come within the window.
        let checked = {
            let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
            match s.as_mut().filter(|o| o.id == id) {
                Some(o) => match o.check_at {
                    Some(at) if now.saturating_duration_since(at) >= ANSWER_WINDOW => {
                        o.check_at = None;
                        // Heard a moment before the check: the other side sent then, so it does not answer the ping
                        // (ANSWER_GAP), and it was there.
                        !(quiet.answers && quiet.heard + ANSWER_GAP + TICK < at)
                    }
                    _ => true,
                },
                None => true,
            }
        };
        if !checked {
            break;
        }
        match quiet.next(now) {
            Step::Wait => {}
            Step::Dead => break,
            Step::Ping => {
                let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(o) = s.as_mut().filter(|o| o.id == id)
                    && o.ping().is_err()
                {
                    *s = None;
                    break;
                }
            }
        }
    }
    watching.store(false, std::sync::atomic::Ordering::SeqCst);
    let _ = stream.shutdown(std::net::Shutdown::Both);
    let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
    if s.as_ref().is_some_and(|o| o.id == id) {
        *s = None;
    }
}

/// Waits `wait`, or less (PLAN-LIVE-VIEW step 5): it ends early when `addrs` (this computer's network addresses)
/// changes, so a failed direct link is tried again soon after moving to another network, and when `stop` says the
/// link ended. Looks every `step`.
pub fn wait_or_moved(
    wait: Duration,
    step: Duration,
    addrs: impl Fn() -> Vec<IpAddr>,
    stop: impl Fn() -> bool,
) {
    let start = Instant::now();
    let was = addrs();
    while start.elapsed() < wait && !stop() {
        std::thread::sleep(step.min(wait.saturating_sub(start.elapsed())));
        if addrs() != was {
            return;
        }
    }
}

/// ST1 flow 24 nb2: a direct link notices that this computer changed network (Wi-Fi to a hotspot) within a few
/// seconds, as relay links do since d2. It waited for three quiet times (45 s) instead, and lines sent meanwhile went
/// into a dead socket. A changed route shuts the socket, so the reader ends and the session goes on over the relay.
/// The returned flag stops the watch when the reader ends by itself.
fn watch_network(stream: &TcpStream) -> Arc<std::sync::atomic::AtomicBool> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let on = Arc::new(AtomicBool::new(true));
    let ends = stream
        .local_addr()
        .ok()
        .map(|a| a.ip().to_canonical())
        .zip(stream.peer_addr().ok());
    let (Some((local, peer)), Ok(sock)) = (ends, stream.try_clone()) else {
        return on;
    };
    let still = on.clone();
    std::thread::spawn(move || {
        while still.load(Ordering::SeqCst) {
            std::thread::sleep(crate::relay_client::NET_LOOK);
            if still.load(Ordering::SeqCst)
                && crate::relay_client::moved(local, crate::relay_client::route_to(peer))
            {
                let _ = sock.shutdown(std::net::Shutdown::Both);
                break;
            }
        }
    });
    on
}

/// The app's first frame on a direct link. PLAN-ACCOUNT-DEVICES 7: a device of the same account names itself in
/// `pairing` (relay_client::ACCOUNT, then its signing key) and the device it wants in `device`; `session` is 0 for a
/// new session on the home network, or the relay session it joins.
#[derive(Serialize, Deserialize)]
pub struct Hello {
    pub pairing: String,
    pub session: u64,
    pub nonce: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct HelloBack {
    pub nonce: String,
}

fn new_id() -> u64 {
    random_bytes::<8>()
        .map(u64::from_le_bytes)
        .unwrap_or_default()
}

// The app's side -------------------------------------------------------------------------------------------------------

/// Tries the master's addresses one by one (TRY_LIMIT each) and proves the link both ways. On success the link is
/// put into `slot` and its lines go to `on_line` (on a thread of its own) until it ends; `on_end` is then told.
pub fn connect(
    offer: &Offer,
    key: &[u8; 32],
    pairing: &str,
    session: u64,
    slot: &Slot,
    on_line: impl FnMut(Vec<u8>) + Send + 'static,
    on_end: impl FnOnce() + Send + 'static,
) -> Result<SocketAddr, String> {
    let mut last = "no address offered".to_string();
    for a in &offer.addrs {
        let Ok(ip) = a.parse::<IpAddr>() else {
            continue;
        };
        if !private(ip) {
            continue;
        }
        let addr = SocketAddr::new(ip, offer.port);
        let stream = match TcpStream::connect_timeout(&addr, TRY_LIMIT) {
            Ok(s) => s,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        match prove_app(&stream, key, pairing, session) {
            Ok((out, inn)) => {
                start_link(stream, out, inn, slot, on_line, on_end)?;
                return Ok(addr);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// A proven link goes into `slot` (its sealed lines go out there) and its lines are read on a thread of its own and
/// given to `on_line` until it ends; `on_end` is then told.
pub(crate) fn start_link(
    stream: TcpStream,
    out: Session,
    inn: Session,
    slot: &Slot,
    on_line: impl FnMut(Vec<u8>) + Send + 'static,
    on_end: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let id = new_id();
    let reader = stream.try_clone().map_err(|e| e.to_string())?;
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Out {
        id,
        stream,
        crypto: out,
        sent: Instant::now(),
        check_at: None,
    });
    let slot = slot.clone();
    std::thread::spawn(move || {
        read_lines(reader, inn, slot, id, on_line);
        on_end();
    });
    Ok(())
}

fn prove_app(
    stream: &TcpStream,
    key: &[u8; 32],
    pairing: &str,
    session: u64,
) -> Result<(Session, Session), String> {
    let mut s = stream;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HANDSHAKE_LIMIT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_LIMIT));
    let mine = random_bytes::<16>()?;
    let hello = Hello {
        pairing: pairing.to_string(),
        session,
        nonce: b64(&mine),
        device: String::new(),
    };
    let io = |e: std::io::Error| e.to_string();
    write_frame(
        &mut s,
        serde_json::to_string(&hello).unwrap_or_default().as_bytes(),
    )
    .map_err(io)?;
    let back: HelloBack = serde_json::from_slice(&read_frame(&mut s, HELLO_MAX).map_err(io)?)
        .map_err(|_| "The master did not take the direct link.".to_string())?;
    let theirs = unb64(&back.nonce)?;
    let mut out = Session::new(key, &mine, &theirs, false)?;
    let mut inn = Session::new(key, &mine, &theirs, false)?;
    write_frame(&mut s, &out.seal(PROOF_APP)?).map_err(io)?;
    let proof = inn.open(&read_frame(&mut s, HELLO_MAX).map_err(io)?)?;
    if proof != PROOF_MASTER {
        return Err("The other side could not prove it is the paired computer.".into());
    }
    let _ = stream.set_write_timeout(None);
    Ok((out, inn))
}

// The master's side ----------------------------------------------------------------------------------------------------

/// What a master hands a proven direct link: the pairing key to prove it with, where its lines go in, the slot the
/// session's answers go out through, and what to tell when the link ends (PLAN-ACCOUNT-DEVICES 1: a session the relay
/// already forgot ends with its direct link).
pub struct Attach {
    pub key: [u8; 32],
    pub input: Sender<Vec<u8>>,
    pub slot: Slot,
    pub ended: Box<dyn FnOnce() + Send>,
}

/// A master's open relay sessions, as the direct listener needs them.
pub trait Sessions: Send + Sync {
    /// The session `session` when it is open and belongs to `pairing`.
    fn attach(&self, session: u64, pairing: &str) -> Option<Attach>;
    /// PLAN-ACCOUNT-DEVICES 7: a device of the same account came in on the home network (its hello names it with
    /// relay_client::ACCOUNT); the master proves both sides by their device keys (home.rs) or refuses.
    fn account(&self, _stream: TcpStream, _hello: Hello) -> Result<(), String> {
        Err("not an account device".into())
    }
}

/// Listens for direct links from PORT on (port 0 = any free one, for tests). Answers the port it got, None when no
/// port could be had (then no direct road is offered and everything stays on the relay).
pub fn serve(sessions: Arc<dyn Sessions>, from: u16) -> Option<u16> {
    let tries: Vec<u16> = if from == 0 {
        vec![0]
    } else {
        (from..from.saturating_add(PORTS)).collect()
    };
    let (v4, port) = tries.into_iter().find_map(|p| {
        // Port 0 is only asked by tests: they stay on this computer (a listener on every address makes Windows
        // show its firewall question, which waits for somebody at the screen).
        let any = if loopback_only() || from == 0 {
            "127.0.0.1"
        } else {
            "0.0.0.0"
        };
        let l = TcpListener::bind((any, p)).ok()?;
        let port = l.local_addr().ok()?.port();
        Some((l, port))
    })?;
    let fails: Arc<Mutex<HashMap<IpAddr, Vec<Instant>>>> = Arc::default();
    let mut listeners = vec![v4];
    // IPv6 on the same port when there is any (home networks with ULA addresses).
    if !loopback_only()
        && from != 0
        && let Ok(l) = TcpListener::bind(("::", port))
    {
        listeners.push(l);
    }
    for l in listeners {
        let (sessions, fails) = (sessions.clone(), fails.clone());
        std::thread::spawn(move || {
            for stream in l.incoming().map_while(Result::ok) {
                let Ok(peer) = stream.peer_addr() else {
                    continue;
                };
                if !private(peer.ip()) || held_off(&fails, peer.ip()) {
                    continue;
                }
                let (sessions, fails) = (sessions.clone(), fails.clone());
                std::thread::spawn(move || {
                    if prove_master(stream, sessions.as_ref()).is_err() {
                        let mut f = fails.lock().unwrap_or_else(|e| e.into_inner());
                        f.entry(peer.ip()).or_default().push(Instant::now());
                    }
                });
            }
        });
    }
    Some(port)
}

fn held_off(fails: &Mutex<HashMap<IpAddr, Vec<Instant>>>, ip: IpAddr) -> bool {
    let mut f = fails.lock().unwrap_or_else(|e| e.into_inner());
    let list = f.entry(ip).or_default();
    list.retain(|t| t.elapsed() < HOLD_OFF);
    list.len() >= FAILS
}

fn prove_master(stream: TcpStream, sessions: &dyn Sessions) -> Result<(), String> {
    let mut s = &stream;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HANDSHAKE_LIMIT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_LIMIT));
    let io = |e: std::io::Error| e.to_string();
    let hello: Hello = serde_json::from_slice(&read_frame(&mut s, HELLO_MAX).map_err(io)?)
        .map_err(|_| "not a direct link".to_string())?;
    if hello.pairing.starts_with(crate::relay_client::ACCOUNT) {
        return sessions.account(stream, hello);
    }
    let attach = sessions
        .attach(hello.session, &hello.pairing)
        .ok_or("no such session")?;
    let theirs = unb64(&hello.nonce)?;
    let mine = random_bytes::<16>()?;
    let back = HelloBack { nonce: b64(&mine) };
    write_frame(
        &mut s,
        serde_json::to_string(&back).unwrap_or_default().as_bytes(),
    )
    .map_err(io)?;
    let mut inn = Session::new(&attach.key, &theirs, &mine, true)?;
    let mut out = Session::new(&attach.key, &theirs, &mine, true)?;
    if inn.open(&read_frame(&mut s, HELLO_MAX).map_err(io)?)? != PROOF_APP {
        return Err("the app could not prove the pairing".into());
    }
    write_frame(&mut s, &out.seal(PROOF_MASTER)?).map_err(io)?;
    let _ = stream.set_write_timeout(None);
    let input = attach.input;
    start_link(
        stream,
        out,
        inn,
        &attach.slot,
        move |mut line| {
            line.push(b'\n');
            let _ = input.send(line);
        },
        attach.ended,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wait_for_another_try_ends_early_when_the_network_changes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let looks = AtomicUsize::new(0);
        let start = Instant::now();
        // The addresses change at the third look.
        wait_or_moved(
            Duration::from_secs(30),
            Duration::from_millis(5),
            || {
                let n = looks.fetch_add(1, Ordering::SeqCst);
                vec![
                    if n < 3 { "192.168.0.2" } else { "10.0.0.7" }
                        .parse()
                        .unwrap(),
                ]
            },
            || false,
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        // Nothing changes: the whole wait, unless the link ended.
        let start = Instant::now();
        wait_or_moved(
            Duration::from_millis(40),
            Duration::from_millis(5),
            Vec::new,
            || false,
        );
        assert!(start.elapsed() >= Duration::from_millis(40));
        let start = Instant::now();
        wait_or_moved(
            Duration::from_secs(30),
            Duration::from_millis(5),
            Vec::new,
            || true,
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    use super::*;

    #[test]
    fn a_silent_direct_link_is_dead_after_20_s_once_the_other_side_answers_pings_and_45_s_before() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        // An older side never answers: pings after 15 s and 30 s, dead at 45 s, as before.
        let mut q = Quiet::new(t0);
        assert_eq!(q.next(at(14)), Step::Wait);
        assert_eq!(q.next(at(15)), Step::Ping);
        assert_eq!(q.next(at(29)), Step::Wait);
        assert_eq!(q.next(at(30)), Step::Ping);
        assert_eq!(q.next(at(44)), Step::Wait);
        assert_eq!(q.next(at(45)), Step::Dead);
        // Its own ping, long after ours, is no answer.
        let mut q = Quiet::new(t0);
        assert_eq!(q.next(at(15)), Step::Ping);
        q.heard(at(19), true);
        assert!(!q.answers);
        // A side that answers at once: from then on a ping after 10 s, dead at 20 s silent.
        let mut q = Quiet::new(t0);
        assert_eq!(q.next(at(15)), Step::Ping);
        q.heard(at(15), true);
        assert!(q.answers);
        assert_eq!(q.next(at(24)), Step::Wait);
        assert_eq!(q.next(at(25)), Step::Ping);
        q.heard(at(25), true);
        assert_eq!(q.next(at(35)), Step::Ping);
        assert_eq!(q.next(at(44)), Step::Wait);
        assert_eq!(q.next(at(45)), Step::Dead);
        // Lines keep it alive without pings.
        let mut q = Quiet::new(t0);
        q.answers = true;
        for s in (5..60).step_by(5) {
            q.heard(at(s), false);
            assert_eq!(q.next(at(s)), Step::Wait);
        }
    }
    use std::sync::mpsc::channel;

    struct One {
        key: [u8; 32],
        input: Sender<Vec<u8>>,
        slot: Slot,
    }

    impl Sessions for One {
        fn attach(&self, session: u64, pairing: &str) -> Option<Attach> {
            (session == 5 && pairing == "p1").then(|| Attach {
                key: self.key,
                input: self.input.clone(),
                slot: self.slot.clone(),
                ended: Box::new(|| {}),
            })
        }
    }

    #[test]
    fn only_private_addresses_count() {
        for a in [
            "192.168.0.230",
            "10.1.2.3",
            "172.16.0.9",
            "127.0.0.1",
            "fd12::1",
            "::1",
        ] {
            assert!(private(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "165.99.219.195", "2001:4860::8888", "172.32.0.1"] {
            assert!(!private(a.parse().unwrap()), "{a}");
        }
        assert!(local_addresses().iter().all(|a| private(*a)));
    }

    #[test]
    fn a_paired_app_links_directly_both_ways_and_others_are_refused() {
        let key = [9u8; 32];
        let (input, from_app) = channel();
        let master_slot: Slot = Arc::default();
        let port = serve(
            Arc::new(One {
                key,
                input,
                slot: master_slot.clone(),
            }),
            0,
        )
        .unwrap();
        let offer = Offer {
            port,
            addrs: vec!["127.0.0.1".into()],
        };
        // The wrong key, an unknown pairing, or a session not open: no link, nothing in the slots.
        let app_slot: Slot = Arc::default();
        assert!(connect(&offer, &[1u8; 32], "p1", 5, &app_slot, |_| {}, || {}).is_err());
        assert!(connect(&offer, &key, "p2", 5, &app_slot, |_| {}, || {}).is_err());
        assert!(connect(&offer, &key, "p1", 6, &app_slot, |_| {}, || {}).is_err());
        assert!(!is_up(&app_slot) && !is_up(&master_slot));
        // The paired app: lines go both ways (a long one packed), pings are not passed on.
        let (heard_tx, heard) = channel();
        let (ended_tx, ended) = channel();
        connect(
            &offer,
            &key,
            "p1",
            5,
            &app_slot,
            move |l| {
                let _ = heard_tx.send(l);
            },
            move || {
                let _ = ended_tx.send(());
            },
        )
        .unwrap();
        assert!(is_up(&app_slot));
        let wait = Duration::from_secs(5);
        let mut i = 0;
        while !is_up(&master_slot) {
            i += 1;
            assert!(i < 100, "the master did not take the link");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(try_send(&app_slot, br#"{"id":1,"cmd":"hello"}"#));
        assert_eq!(
            from_app.recv_timeout(wait).unwrap(),
            b"{\"id\":1,\"cmd\":\"hello\"}\n"
        );
        let long: Vec<u8> = (0..3000)
            .flat_map(|i| format!("{{\"line\":{i}}}").into_bytes())
            .collect();
        assert!(try_send(&master_slot, &long));
        assert_eq!(heard.recv_timeout(wait).unwrap(), long);
        assert!(app_slot.lock().unwrap().as_mut().unwrap().ping().is_ok());
        assert!(try_send(&master_slot, b"after"));
        assert_eq!(heard.recv_timeout(wait).unwrap(), b"after");
        // The master's side goes: the app hears the end, its slot empties, and sends fall back to the relay.
        master_slot.lock().unwrap().take().unwrap().close();
        ended.recv_timeout(wait).unwrap();
        assert!(!is_up(&app_slot));
        assert!(!try_send(&app_slot, b"x"));
    }

    #[test]
    fn an_idle_direct_link_between_two_sides_that_answer_pings_stays_up() {
        let key = [8u8; 32];
        let (input, _from_app) = channel();
        let master_slot: Slot = Arc::default();
        let port = serve(
            Arc::new(One {
                key,
                input,
                slot: master_slot.clone(),
            }),
            0,
        )
        .unwrap();
        let offer = Offer {
            port,
            addrs: vec!["127.0.0.1".into()],
        };
        let app_slot: Slot = Arc::default();
        let (ended_tx, ended) = channel();
        connect(
            &offer,
            &key,
            "p1",
            5,
            &app_slot,
            |_| {},
            move || {
                let _ = ended_tx.send(());
            },
        )
        .unwrap();
        // Nothing is said for longer than the old 45 s limit: the pings and their answers keep both ends up (the faster
        // 20 s limit, taken once a side has answered, never drops a link that is only quiet).
        assert!(ended.recv_timeout(Duration::from_secs(50)).is_err());
        assert!(is_up(&app_slot) && is_up(&master_slot));
        assert!(try_send(&master_slot, b"still"));
    }

    /// A TCP relay between two ends that can go silent without closing (a network that died under a link).
    fn freezable_proxy(to: u16) -> (u16, Arc<std::sync::atomic::AtomicBool>) {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, Ordering};
        let frozen = Arc::new(AtomicBool::new(false));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let f = frozen.clone();
        std::thread::spawn(move || {
            for inc in listener.incoming() {
                let Ok(a) = inc else { return };
                let Ok(b) = TcpStream::connect(("127.0.0.1", to)) else {
                    return;
                };
                for (mut from, mut to) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)]
                {
                    let f = f.clone();
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 65536];
                        while let Ok(n) = from.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            if !f.load(Ordering::SeqCst) && to.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    });
                }
            }
        });
        (port, frozen)
    }

    #[test]
    fn a_check_finds_a_direct_link_that_went_silent_in_seconds() {
        let key = [6u8; 32];
        let (input, _from_app) = channel();
        let master_slot: Slot = Arc::default();
        let port = serve(
            Arc::new(One {
                key,
                input,
                slot: master_slot.clone(),
            }),
            0,
        )
        .unwrap();
        let (proxy, frozen) = freezable_proxy(port);
        let offer = Offer {
            port: proxy,
            addrs: vec!["127.0.0.1".into()],
        };
        let app_slot: Slot = Arc::default();
        let (ended_tx, ended) = channel();
        connect(
            &offer,
            &key,
            "p1",
            5,
            &app_slot,
            |_| {},
            move || {
                let _ = ended_tx.send(());
            },
        )
        .unwrap();
        std::thread::sleep(Duration::from_secs(5));
        // A check on a live link: the other side answers, and the link stays.
        check(&app_slot);
        assert!(ended.recv_timeout(Duration::from_secs(5)).is_err());
        assert!(is_up(&app_slot));
        // The way goes silent (nothing closes); a check finds it within its window, not at the 20 s limit.
        frozen.store(true, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(5));
        let at = Instant::now();
        check(&app_slot);
        ended.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(
            at.elapsed() < ANSWER_WINDOW + Duration::from_secs(3),
            "{:?}",
            at.elapsed()
        );
        assert!(!is_up(&app_slot));
    }
}
