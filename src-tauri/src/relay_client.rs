//! Both ends of a relay connection (Milestone 20). A handler (the laptop or phone) pairs with a code and opens
//! encrypted sessions; a master (the computer being reached) stays connected to the relay, answers pairings, and serves
//! each session with the same commands as over SSH (master.rs), keeping an activity log and a way to stop everything.

#[cfg(not(phone_core))]
use crate::relay::new_id;
use crate::relay::{
    Code, HandlerCard, MasterCard, Msg, Session, b64, open_once, pair_finish, pair_start,
    random_bytes, seal_once, unb64,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(phone_core))]
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// A WebSocket to the relay. sl1: sends go out at once from any thread (LinkSender). The reader waits on the socket
/// itself (a peek, the WebSocket not held), so a send never waits for the reader's wait to end.
pub struct Link {
    ws: Arc<Mutex<Ws>>,
    /// The socket under the WebSocket (a second handle to it), for the reader's wait; None for a stream kind with no
    /// TCP socket to reach (then the reader waits inside the read, as before sl1).
    sock: Option<TcpStream>,
    /// The relay's saved address (24rl R3: what it tells about its own port is kept under this).
    relay: String,
    /// rl1: when the relay was last heard from, and last pinged; a link quiet for too long has died.
    heard: Instant,
    pinged: Instant,
    ping_every: Duration,
    silent: Duration,
    /// d2: this end's address and the relay's, to notice that this computer moved to another network (the link is
    /// then dead, and waiting for the relay's silence cost about a minute of "reconnecting").
    ends: Option<(std::net::IpAddr, std::net::SocketAddr)>,
    looked: Instant,
    /// PLAN-MULTI-RELAY 4: the timed ping waiting for its pong (what it carried, when it went), and the round trip of
    /// the last one answered (not yet taken).
    probing: Option<(Vec<u8>, Instant)>,
    answered: Option<Duration>,
}

/// PLAN-MULTI-RELAY 4: what became of a link's timed ping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Probe {
    /// None was sent (or its result was taken already).
    Idle,
    Waiting,
    Answered(Duration),
    /// Not answered within the limit.
    Lost,
}

/// d2: how often a link looks whether this computer's network changed (asked of the system; nothing is sent).
pub(crate) const NET_LOOK: Duration = Duration::from_secs(3);

/// d2: the address this computer would use to reach `peer` now (None: no way there at the moment).
pub(crate) fn route_to(peer: std::net::SocketAddr) -> Option<std::net::IpAddr> {
    let bind = if peer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let s = std::net::UdpSocket::bind(bind).ok()?;
    s.connect(peer).ok()?;
    s.local_addr().ok().map(|a| a.ip().to_canonical())
}

/// d2: whether a link on `local` is left behind: no way to the relay now, or another address would be used. An IPv6
/// address on the same /64 is the same network (temporary addresses change by themselves).
pub(crate) fn moved(local: std::net::IpAddr, now: Option<std::net::IpAddr>) -> bool {
    use std::net::IpAddr::V6;
    match (local, now) {
        (_, None) => true,
        (V6(a), Some(V6(b))) => a.segments()[..4] != b.segments()[..4],
        (a, Some(b)) => a != b,
    }
}

/// 24rl A1: Jagnar's relay, used whenever no relay is given (nobody types an address for the default).
pub const DEFAULT_RELAY: &str = "wss://relay.jagnar.com";

/// The relay address to use: an empty one means Jagnar's relay (24rl A1).
pub fn check_relay_url(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/');
    if u.is_empty() {
        return Ok(DEFAULT_RELAY.to_string());
    }
    let (base, pin) = split_pin(u);
    if pin.is_some_and(|p| !pin_ok(p)) || (u.contains('#') && pin.is_none()) {
        return Err(
            "The relay address has a broken #pin= part (copy the whole address the relay printed)."
                .into(),
        );
    }
    if pin.is_some() && !base.to_ascii_lowercase().starts_with("wss://") {
        return Err("A relay address with #pin= must start with wss://.".into());
    }
    let lower = base.to_ascii_lowercase();
    let local = lower.starts_with("ws://127.0.0.1") || lower.starts_with("ws://localhost");
    if (lower.starts_with("wss://") && base.len() > 6 || local)
        && u.len() <= 300
        && !u.chars().any(|c| c.is_whitespace() || "\"<>\\".contains(c))
    {
        Ok(u.to_string())
    } else {
        Err(
            "The relay address must start with wss:// (ws:// only for this computer, for testing)."
                .into(),
        )
    }
}

/// Relay kit K2: an address may end in `#pin=<sha256 of the relay's certificate, base64url>`, for a relay with a
/// certificate it made itself (an IP address and no domain). The pin is never sent to the relay.
pub fn split_pin(url: &str) -> (&str, Option<&str>) {
    match url.split_once('#') {
        Some((base, frag)) => (base, frag.strip_prefix("pin=")),
        None => (url, None),
    }
}

fn pin_ok(pin: &str) -> bool {
    pin.len() == 43
        && pin
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The pin of a certificate (DER): its SHA-256, base64url without padding.
pub fn pin_of(der: &[u8]) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(der))
}

/// Takes the relay's certificate only when its pin matches; the TLS signatures are still checked as usual.
#[derive(Debug)]
struct PinVerifier {
    pin: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if pin_of(end_entity.as_ref()) == self.pin {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "this is not the relay you set up (its certificate does not match the address's pin)".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn pinned_config(pin: &str) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier {
            pin: pin.to_string(),
            provider,
        }))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// A pinned relay's TLS, set up here so an IP address (IPv6 too) is the server name; tungstenite would take
/// "[2001:db8::5]" with its brackets as a DNS name and refuse it.
fn pinned_tls(
    host: &str,
    pin: &str,
    stream: TcpStream,
) -> Result<MaybeTlsStream<TcpStream>, String> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| format!("{host}: {e}"))?;
    let conn =
        rustls::ClientConnection::new(pinned_config(pin)?, name).map_err(|e| e.to_string())?;
    Ok(MaybeTlsStream::Rustls(rustls::StreamOwned::new(
        conn, stream,
    )))
}

/// 24rl R3: how this computer reaches each relay: the relay's own TLS address (learned from the relay), until when
/// that port is not tried (it did not answer here), and which road the last link took.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Road {
    #[serde(default)]
    pub direct: String,
    /// Unix seconds; the own port is not tried before then.
    #[serde(default)]
    pub skip_until: i64,
    /// OWN_PORT or THROUGH_SAVED.
    #[serde(default)]
    pub last: String,
}

/// The last link went to the relay's own TLS port.
pub const OWN_PORT: &str = "own port";
/// The last link went to the saved address (443 through nginx for Jagnar's relay).
pub const THROUGH_SAVED: &str = "443";
/// How long the own port gets before the saved address is tried.
const DIRECT_TRY: Duration = Duration::from_secs(3);
/// How often the watchdog looks at the link thread, and how long it may stay quiet while nothing is connected.
#[cfg(not(phone_core))]
const WATCH_EVERY: Duration = Duration::from_secs(60);
#[cfg(not(phone_core))]
const STUCK_AFTER: Duration = Duration::from_secs(180);

#[cfg(not(phone_core))]
/// The link thread is stuck: a link is wanted (remote access on, or signed in), nothing is connected, and it has not
/// come round for a while.
fn link_stuck(enabled: bool, connected: bool, quiet_for: Option<Duration>) -> bool {
    enabled && !connected && quiet_for.is_none_or(|q| q > STUCK_AFTER)
}

/// A port that did not answer is left alone this long (a network that blocks it costs 3 s once, not every time).
const SKIP_BLOCKED: i64 = 6 * 3600;
/// The saved address gets this long to connect and shake hands (it had no limit: a dead network hung the link).
const CONNECT_LIMIT: Duration = Duration::from_secs(15);

#[derive(Default)]
struct RoadBook {
    file: Option<PathBuf>,
    roads: HashMap<String, Road>,
}

static ROADS: std::sync::LazyLock<Mutex<RoadBook>> =
    std::sync::LazyLock::new(|| Mutex::new(RoadBook::default()));

fn roads() -> std::sync::MutexGuard<'static, RoadBook> {
    ROADS.lock().unwrap_or_else(|e| e.into_inner())
}

impl RoadBook {
    fn save(&self) {
        if let Some(f) = &self.file {
            let _ = std::fs::write(
                f,
                serde_json::to_string_pretty(&self.roads).unwrap_or_default(),
            );
        }
    }
}

/// Keeps what is learned about relays in this data folder (relay-roads.json), so a restart remembers it. Without
/// it (tests) it is kept in memory only.
pub fn keep_roads_in(data: &Path) {
    let file = data.join("relay-roads.json");
    let mut book = roads();
    let saved: HashMap<String, Road> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for (relay, road) in saved {
        book.roads.entry(relay).or_insert(road);
    }
    book.file = Some(file);
}

/// What is known about the road to a relay (by its saved address).
pub fn road_of(relay: &str) -> Road {
    let key = check_relay_url(relay).unwrap_or_else(|_| relay.to_string());
    roads().roads.get(&key).cloned().unwrap_or_default()
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '#', '?']).next().unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority
            .rsplit_once(':')
            .map(|(h, _)| h)
            .unwrap_or(authority),
    };
    host.to_ascii_lowercase()
}

/// A relay told its own TLS address. Taken only as wss:// on the same host as the saved address (only the port may
/// differ), so a relay cannot send this computer somewhere else.
fn learn(relay: &str, direct: &str) {
    let Ok(direct) = check_relay_url(direct) else {
        return;
    };
    if !direct.to_ascii_lowercase().starts_with("wss://")
        || host_of(&direct) != host_of(relay)
        || split_pin(relay).1.is_some()
    {
        return;
    }
    let mut book = roads();
    let road = book.roads.entry(relay.to_string()).or_default();
    if road.direct != direct {
        road.direct = direct;
        road.skip_until = 0;
        book.save();
    }
}

fn took(relay: &str, last: &str, skip_until: Option<i64>) {
    let mut book = roads();
    let road = book.roads.entry(relay.to_string()).or_default();
    let changed = road.last != last || skip_until.is_some_and(|s| s != road.skip_until);
    road.last = last.to_string();
    if let Some(s) = skip_until {
        road.skip_until = s;
    }
    if changed {
        book.save();
    }
}

/// Tests: certificates the relay's TLS port may show (test relays make their own).
#[cfg(test)]
pub(crate) static TEST_ROOTS: Mutex<Vec<rustls::pki_types::CertificateDer<'static>>> =
    Mutex::new(Vec::new());

#[cfg(test)]
fn connector(url: &str) -> Option<tungstenite::Connector> {
    let roots = TEST_ROOTS.lock().unwrap_or_else(|e| e.into_inner());
    if roots.is_empty() || !url.starts_with("wss://") {
        return None;
    }
    let mut store = rustls::RootCertStore::empty();
    for c in roots.iter() {
        let _ = store.add(c.clone());
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .ok()?
    .with_root_certificates(store)
    .with_no_client_auth();
    Some(tungstenite::Connector::Rustls(Arc::new(config)))
}

#[cfg(not(test))]
fn connector(_url: &str) -> Option<tungstenite::Connector> {
    None
}

/// A WebSocket to `url`, connected and shaken hands with within `limit`.
pub(crate) fn open_ws(
    url: &str,
    limit: Duration,
) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, String> {
    use std::net::ToSocketAddrs;
    let (url, pin) = split_pin(url);
    let tls = url.to_ascii_lowercase().starts_with("wss://");
    let host = host_of(url);
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    let port = match authority.strip_prefix('[') {
        Some(v6) => v6.split_once("]:").map(|(_, p)| p),
        None => authority.rsplit_once(':').map(|(_, p)| p),
    }
    .and_then(|p| p.parse::<u16>().ok())
    .unwrap_or(if tls { 443 } else { 80 });
    let until = Instant::now() + limit;
    let addrs: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .collect();
    let mut last = "no address".to_string();
    let mut stream = None;
    for addr in addrs {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&addr, left) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = e.to_string(),
        }
    }
    let stream = stream.ok_or(last)?;
    let left = until
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(100));
    let _ = stream.set_read_timeout(Some(left));
    let _ = stream.set_write_timeout(Some(left));
    let (ws, _) = match pin {
        Some(pin) if tls => {
            tungstenite::client(url, pinned_tls(&host, pin, stream)?).map_err(|e| match e {
                tungstenite::HandshakeError::Failure(e) => e.to_string(),
                tungstenite::HandshakeError::Interrupted(_) => {
                    "the relay did not answer in time".to_string()
                }
            })?
        }
        _ => tungstenite::client_tls_with_config(url, stream, None, connector(url))
            .map_err(|e| e.to_string())?,
    };
    let Some(tcp) = tcp_of(&ws) else {
        return Ok(ws);
    };
    // sl1: small frames (a call, its answer) go out at once, not held for the next one.
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(READ_TICK))
        .map_err(|e| e.to_string())?;
    tcp.set_write_timeout(None).map_err(|e| e.to_string())?;
    Ok(ws)
}

/// How long the reader waits for bytes before it looks at pings and the caller's own checks again. Sends do not wait
/// for it (sl1).
const READ_TICK: Duration = Duration::from_millis(50);

pub(crate) fn tcp_of(ws: &Ws) -> Option<&TcpStream> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    }
}

/// Sends on a link from any thread, at once (sl1).
#[derive(Clone)]
pub struct LinkSender {
    ws: Arc<Mutex<Ws>>,
}

impl LinkSender {
    pub fn send(&self, m: &Msg) -> Result<(), String> {
        let text = serde_json::to_string(m).unwrap_or_default();
        self.ws
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Message::text(text))
            .map_err(|_| "The connection to the relay ended.".to_string())
    }
}

/// Hotspot drive (2026-11-23): an ended link closes its socket at once. Send handles still held by other threads
/// (a direct-road retry waits up to five minutes with one) kept a dead link's socket open for minutes after every
/// network change; now they only get "ended".
impl Drop for Link {
    fn drop(&mut self) {
        if let Some(s) = &self.sock {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Link {
    /// 24rl R3: the relay's own TLS port first when it told one before (3 s, then left alone for 6 hours if it did
    /// not answer), else and then the saved address.
    pub fn connect(url: &str) -> Result<Self, String> {
        let relay = check_relay_url(url)?;
        let road = road_of(&relay);
        let now = now_secs();
        let mut own_failed = false;
        if !road.direct.is_empty() && road.skip_until <= now {
            match open_ws(&road.direct, DIRECT_TRY) {
                Ok(ws) => {
                    took(&relay, OWN_PORT, None);
                    return Ok(Self::with(ws, relay));
                }
                Err(_) => own_failed = true,
            }
        }
        let ws = open_ws(&relay, CONNECT_LIMIT)
            .map_err(|e| format!("The relay could not be reached: {e}"))?;
        // ST1 flow 24 (2026-11-26): the own port counts as blocked only when the saved address then works. When both
        // fail the network itself is down (a Wi-Fi blip), and one blip had put the link on 443 for 6 hours.
        took(
            &relay,
            THROUGH_SAVED,
            own_failed.then_some(now + SKIP_BLOCKED),
        );
        Ok(Self::with(ws, relay))
    }

    fn with(ws: Ws, relay: String) -> Self {
        let sock = tcp_of(&ws).and_then(|t| t.try_clone().ok());
        let ends = tcp_of(&ws).and_then(|t| {
            let local = t.local_addr().ok()?.ip().to_canonical();
            Some((local, t.peer_addr().ok()?))
        });
        Self {
            ends,
            looked: Instant::now(),
            ws: Arc::new(Mutex::new(ws)),
            sock,
            relay,
            heard: Instant::now(),
            pinged: Instant::now(),
            ping_every: crate::relay_wire::PING_EVERY,
            silent: crate::relay_wire::SILENT,
            probing: None,
            answered: None,
        }
    }

    /// PLAN-MULTI-RELAY 4: pings the relay now with a mark of its own, to time the round trip (`probe_result`).
    pub fn probe(&mut self) -> Result<(), String> {
        let mark = crate::relay::random_bytes::<8>()?.to_vec();
        self.ws
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Message::Ping(mark.clone().into()))
            .map_err(|_| "The connection to the relay ended.".to_string())?;
        self.probing = Some((mark, Instant::now()));
        self.answered = None;
        Ok(())
    }

    /// What became of the last timed ping (an answer or a loss is told once). The pong is read by `poll`.
    pub fn probe_result(&mut self, limit: Duration) -> Probe {
        if let Some(rtt) = self.answered.take() {
            return Probe::Answered(rtt);
        }
        match &self.probing {
            None => Probe::Idle,
            Some((_, at)) if at.elapsed() > limit => {
                self.probing = None;
                Probe::Lost
            }
            Some(_) => Probe::Waiting,
        }
    }

    /// The relay this link goes to (its saved address).
    pub fn relay(&self) -> &str {
        &self.relay
    }

    /// Other ping and silence times (rl1 tests).
    #[cfg(all(test, not(phone_core)))]
    fn timed(mut self, ping_every: Duration, silent: Duration) -> Self {
        self.ping_every = ping_every;
        self.silent = silent;
        self
    }

    /// Ends the link the polite way (WebSocket close, answered by the relay), so a quick test leaves no "closed
    /// without close_notify" line in the relay's log.
    pub fn end(self) {
        let mut ws = self.ws.lock().unwrap_or_else(|e| e.into_inner());
        let _ = ws.close(None);
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until {
            match ws.read() {
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => break,
            }
        }
    }

    pub fn send(&mut self, m: &Msg) -> Result<(), String> {
        self.sender().send(m)
    }

    /// A handle that sends on this link from another thread, at once (sl1).
    pub fn sender(&self) -> LinkSender {
        LinkSender {
            ws: self.ws.clone(),
        }
    }

    /// One frame: what is already in hand first (no wait); else, with `wait`, bytes are waited for on the socket
    /// (up to READ_TICK) with the WebSocket left free for senders, then read without blocking.
    fn read_once(&self, wait: bool) -> Result<crate::relay_wire::Frame, crate::relay_wire::Gone> {
        use crate::relay_wire::read_frame;
        if wait && let Some(sock) = &self.sock {
            let _ = sock.peek(&mut [0u8; 1]);
        }
        let mut ws = self.ws.lock().unwrap_or_else(|e| e.into_inner());
        match &self.sock {
            Some(sock) => {
                let _ = sock.set_nonblocking(true);
                let f = read_frame(&mut ws);
                let _ = sock.set_nonblocking(false);
                f
            }
            None => read_frame(&mut ws),
        }
    }

    /// The next message, or None after a short wait. rl1: the relay is pinged now and then, and a relay that has said
    /// nothing at all (not even a pong) for too long counts as gone, so the caller connects again.
    pub fn poll(&mut self) -> Result<Option<Msg>, String> {
        self.poll_with(true)
    }

    /// The same; without `wait` only what is in hand already is read (PLAN-ACCOUNT-DEVICES 7: a home link's reader
    /// waits on that link instead).
    fn poll_with(&mut self, wait: bool) -> Result<Option<Msg>, String> {
        use crate::relay_wire::{Frame, Gone};
        const ENDED: &str = "The connection to the relay ended.";
        // d2: this computer moved to another network (Wi-Fi changed): the link is dead, so it ends now and the caller
        // connects again at once instead of waiting for the relay's silence.
        if let Some((local, peer)) = self.ends
            && self.looked.elapsed() >= NET_LOOK
        {
            self.looked = Instant::now();
            if moved(local, route_to(peer)) {
                return Err("This computer's network changed.".into());
            }
        }
        if self.pinged.elapsed() >= self.ping_every {
            self.pinged = Instant::now();
            self.ws
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(Message::Ping(Vec::new().into()))
                .map_err(|_| ENDED.to_string())?;
        }
        let frame = match self.read_once(false) {
            Ok(Frame::Nothing) if wait && self.sock.is_some() => self.read_once(true),
            other => other,
        };
        match frame {
            Ok(Frame::Text(t)) => {
                self.heard = Instant::now();
                let m: Option<Msg> = serde_json::from_str(&t).ok();
                if let Some(
                    Msg::Welcome {
                        direct: Some(d), ..
                    }
                    | Msg::Accept {
                        direct: Some(d), ..
                    },
                ) = &m
                {
                    learn(&self.relay, d);
                }
                Ok(m)
            }
            Ok(Frame::Pong(mark)) => {
                self.heard = Instant::now();
                if let Some((sent, at)) = &self.probing
                    && *sent == mark
                {
                    self.answered = Some(at.elapsed());
                    self.probing = None;
                }
                Ok(None)
            }
            Ok(Frame::Other) => {
                self.heard = Instant::now();
                Ok(None)
            }
            Ok(Frame::Nothing) if self.heard.elapsed() > self.silent => {
                Err("The relay stopped answering.".into())
            }
            Ok(Frame::Nothing) => Ok(None),
            Err(Gone(_)) => Err(ENDED.into()),
        }
    }

    /// Waits for a message the test picks (relay errors stop the wait).
    fn wait(&mut self, secs: u64, mut pick: impl FnMut(&Msg) -> bool) -> Result<Msg, String> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if let Some(m) = self.poll()? {
                if let Msg::Error { message } = &m {
                    return Err(message.clone());
                }
                if pick(&m) {
                    return Ok(m);
                }
            }
        }
        Err("The relay did not answer in time.".into())
    }
}

// The handler's side ---------------------------------------------------------------------------------------------------

/// A computer this device is paired with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Paired {
    pub relay: String,
    pub master_id: String,
    pub master_name: String,
    pub pairing: String,
    /// The pairing key (base64); kept in the credential store by the desktop app.
    pub key: String,
}

/// The longest name a computer or device gives itself, in characters (the window's rule too, machineNames.ts).
pub const NAME_MAX: usize = 40;

/// A name as it is kept and sent: characters that cannot be seen dropped (control, zero-width, direction marks),
/// trimmed, at most `NAME_MAX` characters. The window refuses such names; this keeps any other way in clean.
/// An account id as a pairing carries it: short plain text only (anything else is dropped).
fn account_machine(m: &str) -> String {
    let m = m.trim();
    if m.len() <= 64
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        m.to_string()
    } else {
        String::new()
    }
}

/// The name a phone or computer pairing with this one keeps: the name set for remote access, else this computer's own
/// name (a Mac whose remote access had no name was kept as "Unnamed computer").
pub fn card_name(set: &str) -> String {
    let name = clean_name(set);
    // Only a computer sends its card; the phone's core has no computer name to give.
    #[cfg(not(phone_core))]
    if name.is_empty() {
        return clean_name(&crate::master::hostname());
    }
    name
}

pub fn clean_name(name: &str) -> String {
    let invisible = |c: char| {
        c.is_control()
            || matches!(c, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
    };
    let kept: String = name.chars().filter(|c| !invisible(*c)).collect();
    kept.trim()
        .chars()
        .take(NAME_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The pairing link a master's screen shows as a QR code: `jagnar://pair?code=K7QF-29MX-T4HD`, with `&relay=<address>`
/// when the master uses a relay other than Jagnar's. A phone reads it with `read_pair_link`.
pub fn pair_link(relay: &str, code: &str) -> String {
    let mut link = format!("jagnar://pair?code={code}");
    let relay = relay.trim();
    if !relay.is_empty() && relay != DEFAULT_RELAY {
        link.push_str("&relay=");
        for b in relay.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    link.push(b as char)
                }
                _ => link.push_str(&format!("%{b:02X}")),
            }
        }
    }
    link
}

/// A scanned or typed pairing: a pairing link, or the code alone. Gives the relay address to use (Jagnar's when none
/// is given) and the code as the master shows it.
pub fn read_pair_link(text: &str) -> Result<(String, String), String> {
    let t = text.trim();
    // Any case: a scheme is case-blind, and a phone keyboard may capitalise a typed or pasted link.
    const START: &str = "jagnar://pair?";
    let query = t
        .get(..START.len())
        .filter(|s| s.eq_ignore_ascii_case(START))
        .map(|_| &t[START.len()..]);
    let Some(query) = query else {
        if t.contains("://") {
            return Err("This QR code is not a Jagnar pairing code.".into());
        }
        return Ok((DEFAULT_RELAY.to_string(), Code::parse(t)?.shown()));
    };
    let (mut code, mut relay) = (None, String::new());
    for part in query.split('&') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let mut bytes = Vec::with_capacity(v.len());
        let raw = v.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == b'%'
                && i + 2 < raw.len()
                && raw[i + 1].is_ascii_hexdigit()
                && raw[i + 2].is_ascii_hexdigit()
                && let Ok(b) = u8::from_str_radix(&v[i + 1..i + 3], 16)
            {
                bytes.push(b);
                i += 3;
                continue;
            }
            bytes.push(raw[i]);
            i += 1;
        }
        let v = String::from_utf8(bytes).map_err(|_| "The pairing link is garbled.".to_string())?;
        match k.to_ascii_lowercase().as_str() {
            "code" => code = Some(Code::parse(&v)?.shown()),
            "relay" => relay = v,
            _ => {}
        }
    }
    let code = code.ok_or("The pairing link has no code.")?;
    Ok((check_relay_url(&relay)?, code))
}

/// Pairs with the computer showing `code`. `my_machine`: this device's id on the Jagnar account ("" for none).
pub fn pair(relay: &str, code: &str, my_name: &str, my_machine: &str) -> Result<Paired, String> {
    let code = Code::parse(code)?;
    let mut link = Link::connect(relay)?;
    let start = pair_start(&code);
    link.send(&Msg::PairJoin {
        slot: code.slot.clone(),
        handler: 0,
        spake: b64(&start.message),
    })?;
    let Msg::PairReply { spake, body, .. } =
        link.wait(30, |m| matches!(m, Msg::PairReply { .. }))?
    else {
        unreachable!()
    };
    let key = pair_finish(start, &unb64(&spake)?)?;
    let card: MasterCard = open_once(&key, "master card", &unb64(&body)?)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or("The code was not right (or not this computer's).")?;
    let mine = HandlerCard {
        name: clean_name(my_name),
        pairing: card.pairing.clone(),
        machine: account_machine(my_machine),
    };
    link.send(&Msg::PairConfirm {
        slot: code.slot,
        handler: 0,
        body: b64(&seal_once(
            &key,
            "handler card",
            &serde_json::to_vec(&mine).unwrap_or_default(),
        )?),
    })?;
    let Msg::PairDone { ok, .. } = link.wait(30, |m| matches!(m, Msg::PairDone { .. }))? else {
        unreachable!()
    };
    if !ok {
        return Err("The other computer refused the pairing.".into());
    }
    Ok(Paired {
        relay: check_relay_url(relay)?,
        master_id: card.master_id,
        master_name: card.name,
        pairing: card.pairing,
        key: crate::relay::b64(&key),
    })
}

/// rl4: lines longer than this go in parts. A part, sealed and in base64, stays far under the relay's 4 MB message
/// limit; a longer message used to end the whole link (a long chat opened from the laptop did it every time).
const PART: usize = 1 << 20;
/// rl4: a line put back together from parts may be at most this long (the other side cannot fill memory).
const MAX_LINE: usize = 512 << 20;

/// sl1 S4: lines at least this long go packed (deflate) when the other side said it can unpack them.
const PACK_OVER: usize = 16 << 10;
/// The first byte of a packed line (a JSON line never starts with it).
const PACKED: u8 = 1;
/// Sent by an app once a session opens: "I can unpack lines". A master that knows it answers the same and from
/// then on both pack; an older master's core reads it as a line that is not JSON and leaves it.
const PACK_PROBE: &str = "\u{2}pack";
/// Mobile step 11: a phone gives its push token on a session with this line and the token after it (nothing after
/// it: no pushes for this phone). The master keeps it with the session's pairing; an older master leaves the line.
pub const PUSH_LINE: &str = "\u{2}push ";

/// A phone's push token as it is kept and handed on: plain token characters of a sane length (None: not a token).
pub fn push_token(t: &str) -> Option<String> {
    let t = t.trim();
    (t.len() <= 512
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')))
    .then(|| t.to_string())
}

/// The line packed, when packing makes it clearly smaller.
pub(crate) fn pack(line: &[u8]) -> Option<Vec<u8>> {
    use flate2::{Compression, write::DeflateEncoder};
    if line.len() < PACK_OVER {
        return None;
    }
    let mut out = vec![PACKED];
    let mut z = DeflateEncoder::new(&mut out, Compression::fast());
    z.write_all(line).ok()?;
    z.finish().ok()?;
    (out.len() < line.len() / 10 * 9).then_some(out)
}

/// A line as it was sent: unpacked when it came packed (never past MAX_LINE).
pub(crate) fn unpack(line: Vec<u8>) -> Result<Vec<u8>, String> {
    use flate2::read::DeflateDecoder;
    if line.first() != Some(&PACKED) {
        return Ok(line);
    }
    let mut out = Vec::new();
    DeflateDecoder::new(&line[1..])
        .take(MAX_LINE as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| "A packed line did not unpack.".to_string())?;
    if out.len() > MAX_LINE {
        return Err("A line was too long.".into());
    }
    Ok(out)
}

/// Seals one line for the relay: one Data message, or several (all but the last with `more`) for a long line. With
/// `packing`, a long line goes packed (S4).
fn seal_line(
    crypto: &mut Session,
    session: u64,
    line: &[u8],
    packing: bool,
) -> Result<Vec<Msg>, String> {
    let packed = if packing { pack(line) } else { None };
    let line = packed.as_deref().unwrap_or(line);
    let parts: Vec<&[u8]> = if line.is_empty() {
        vec![line]
    } else {
        line.chunks(PART).collect()
    };
    let last = parts.len() - 1;
    parts
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            Ok(Msg::Data {
                session,
                body: b64(&crypto.seal(p)?),
                more: i < last,
            })
        })
        .collect()
}

/// rl4: puts a line's parts back together; answers the whole line once its last part came.
#[derive(Default)]
struct Joiner {
    parts: Vec<u8>,
}

impl Joiner {
    fn add(&mut self, plain: Vec<u8>, more: bool) -> Result<Option<Vec<u8>>, String> {
        if self.parts.len() + plain.len() > MAX_LINE {
            self.parts = Vec::new();
            return Err("A message from the other computer was too long.".into());
        }
        if more {
            self.parts.extend_from_slice(&plain);
            return Ok(None);
        }
        if self.parts.is_empty() {
            return Ok(Some(plain));
        }
        let mut whole = std::mem::take(&mut self.parts);
        whole.extend_from_slice(&plain);
        Ok(Some(whole))
    }
}

/// An encrypted session with a paired master, carrying the same lines as over SSH.
pub struct Conversation {
    /// The relay session's link (None for a session on the home network alone, PLAN-ACCOUNT-DEVICES 7).
    link: Option<Link>,
    session: u64,
    crypto: Arc<Mutex<Session>>,
    joiner: Joiner,
    /// S4: the master said it unpacks long lines (it answered the probe).
    packing: Arc<AtomicBool>,
    /// PLAN-ACCOUNT-DEVICES 7: a direct link on the home network under this conversation (empty when none): lines go
    /// out on it while it is up, and its lines come in on `home`.
    direct: crate::direct::Slot,
    home: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    /// Lines that came while the conversation was being opened (read before anything else).
    early: std::collections::VecDeque<String>,
    /// PLAN-ACCOUNT-DEVICES 11: set when the other device (or this one) was signed out of the account: the session
    /// reads as ended from then on.
    cut: Arc<AtomicBool>,
    /// PLAN-MULTI-RELAY 6: the lines that came over the relay road since it opened (since the other device's PROVEN,
    /// or its RESUMED after a move); told on a move, so the other device sends again only what never came.
    got: u64,
    /// PLAN-MULTI-RELAY 4: how an account session this device opened moves to another relay (relay_links.rs).
    #[cfg(not(phone_core))]
    road: Option<Box<links::Road>>,
    /// PLAN-MULTI-RELAY 5: what the other device told about its relays, and the ask for it under way.
    #[cfg(not(phone_core))]
    ends: links::Ends,
}

/// PLAN-ACCOUNT-DEVICES 11: what a session cut off by a sign-out answers.
pub const CUT_OFF: &str = "The other device was signed out of your Jagnar account.";

/// Sends a conversation's lines from another thread, at once (sl1): the reader's wait never holds them.
#[derive(Clone)]
pub struct ConversationSender {
    link: Option<LinkSender>,
    session: u64,
    crypto: Arc<Mutex<Session>>,
    packing: Arc<AtomicBool>,
    direct: crate::direct::Slot,
}

impl ConversationSender {
    pub fn send_line(&self, line: &str) -> Result<(), String> {
        // PLAN-ACCOUNT-DEVICES 7: straight to the other device while a home link is up.
        if crate::direct::try_send(&self.direct, line.as_bytes()) {
            return Ok(());
        }
        let Some(link) = &self.link else {
            return Err("The link on the home network ended.".into());
        };
        // Held while the parts go out, so their order matches the order they were sealed in.
        let mut crypto = self.crypto.lock().unwrap_or_else(|e| e.into_inner());
        let packing = self.packing.load(Ordering::SeqCst);
        for m in seal_line(&mut crypto, self.session, line.as_bytes(), packing)? {
            link.send(&m)?;
        }
        Ok(())
    }

    pub fn close(&self) {
        crate::direct::close_slot(&self.direct);
        if let Some(link) = &self.link {
            // PLAN-MULTI-RELAY 4: said inside the session first, so the other side ends it at once instead of waiting
            // for it to come back on another relay (an older one leaves the line).
            if let Ok(sealed) = seal_line(
                &mut self.crypto.lock().unwrap_or_else(|e| e.into_inner()),
                self.session,
                BYE.as_bytes(),
                false,
            ) {
                for m in sealed {
                    let _ = link.send(&m);
                }
            }
            let _ = link.send(&Msg::Close {
                session: self.session,
            });
        }
    }
}

pub fn open_session(p: &Paired) -> Result<Conversation, String> {
    let key: [u8; 32] = unb64(&p.key)?
        .try_into()
        .map_err(|_| "The pairing key is damaged; pair again.".to_string())?;
    let mut link = Link::connect(&p.relay)?;
    let nonce = random_bytes::<16>()?;
    link.send(&Msg::Connect {
        master_id: p.master_id.clone(),
        pairing: p.pairing.clone(),
        nonce: b64(&nonce),
        session: 0,
        device: String::new(),
    })?;
    match link.wait(30, |m| matches!(m, Msg::Accept { .. } | Msg::Reject { .. }))? {
        Msg::Accept {
            session,
            nonce: theirs,
            ..
        } => {
            let crypto = Session::new(&key, &nonce, &unb64(&theirs)?, false)?;
            Ok(Conversation::over_relay(link, session, crypto)).and_then(|mut c| {
                // S4: asks whether the master unpacks long lines (an older one leaves the line).
                c.send_line(PACK_PROBE)?;
                Ok(c)
            })
        }
        Msg::Reject { reason, .. } => Err(reason),
        _ => unreachable!(),
    }
}

impl Conversation {
    fn over_relay(link: Link, session: u64, crypto: Session) -> Self {
        Self {
            link: Some(link),
            session,
            crypto: Arc::new(Mutex::new(crypto)),
            joiner: Joiner::default(),
            packing: Arc::default(),
            direct: crate::direct::Slot::default(),
            home: None,
            early: Default::default(),
            got: 0,
            cut: Arc::default(),
            #[cfg(not(phone_core))]
            road: None,
            #[cfg(not(phone_core))]
            ends: Default::default(),
        }
    }

    /// PLAN-ACCOUNT-DEVICES 7: a session on the home network alone (no relay under it): `direct` holds its link and
    /// its lines come in on `home`; `session` is the id the other device gave it.
    #[cfg(not(phone_core))]
    fn at_home(
        direct: crate::direct::Slot,
        home: std::sync::mpsc::Receiver<Vec<u8>>,
        session: u64,
    ) -> Result<Self, String> {
        // Never used to seal (there is no relay road), but the sender's type wants one.
        let unused = Session::new(&random_bytes::<32>()?, &[0; 16], &[0; 16], false)?;
        Ok(Self {
            link: None,
            session,
            crypto: Arc::new(Mutex::new(unused)),
            joiner: Joiner::default(),
            packing: Arc::default(),
            direct,
            home: Some(home),
            early: Default::default(),
            got: 0,
            cut: Arc::default(),
            road: None,
            ends: Default::default(),
        })
    }

    /// PLAN-ACCOUNT-DEVICES 7: whether the conversation's lines take a direct link on the home network now.
    pub fn is_home(&self) -> bool {
        crate::direct::is_up(&self.direct)
    }

    /// The conversation's home-network link (empty when none), for a connection that shows and closes it.
    pub fn direct_slot(&self) -> crate::direct::Slot {
        self.direct.clone()
    }

    /// Tests: the home link ends (as when the network between the two drops), the relay road stays.
    #[cfg(test)]
    pub fn end_home_link(&self) {
        crate::direct::close_slot(&self.direct);
    }

    pub fn send_line(&mut self, line: &str) -> Result<(), String> {
        if self.cut.load(Ordering::SeqCst) {
            return Err(CUT_OFF.into());
        }
        self.sender().send_line(line)
    }

    /// The relay session id (S3: a direct link names the session it joins).
    pub fn session(&self) -> u64 {
        self.session
    }

    pub fn sender(&self) -> ConversationSender {
        ConversationSender {
            link: self.link.as_ref().map(|l| l.sender()),
            session: self.session,
            crypto: self.crypto.clone(),
            packing: self.packing.clone(),
            direct: self.direct.clone(),
        }
    }

    /// The next line from the master, None after a short wait (or while a long line's parts still come); Err when
    /// the session ended. PLAN-ACCOUNT-DEVICES 7: lines from a home link come first; while it is up the wait is on it
    /// and the relay is only looked at, so its lines are not held up. A relay that ends under an up home link leaves
    /// the conversation on the home link alone; a home link that ends leaves it on the relay (none: it ended).
    pub fn poll_line(&mut self) -> Result<Option<String>, String> {
        if self.cut.load(Ordering::SeqCst) {
            return Err(CUT_OFF.into());
        }
        use std::sync::mpsc::RecvTimeoutError as Wait;
        if let Some(line) = self.early.pop_front() {
            return Ok(Some(line));
        }
        if let Some(home) = &self.home {
            let up = crate::direct::is_up(&self.direct);
            let wait = if self.link.is_none() || up {
                READ_TICK
            } else {
                Duration::ZERO
            };
            match home.recv_timeout(wait) {
                Ok(line) => {
                    let line = String::from_utf8_lossy(&line).to_string();
                    #[cfg(not(phone_core))]
                    if self.took_relays(&line) {
                        return Ok(None);
                    }
                    return Ok(Some(line));
                }
                Err(Wait::Disconnected) => {
                    self.home = None;
                    if self.link.is_none() {
                        return Err("The other device ended the connection.".into());
                    }
                }
                Err(Wait::Timeout) if self.link.is_none() => return Ok(None),
                Err(Wait::Timeout) => {}
            }
            if up {
                return match self.poll_relay(false) {
                    Err(_) if crate::direct::is_up(&self.direct) => {
                        self.link = None;
                        Ok(None)
                    }
                    other => other,
                };
            }
        }
        self.poll_relay(true)
    }

    /// The next line over the relay; `wait`: a short wait for one (else only what is in hand already).
    fn poll_relay(&mut self, wait: bool) -> Result<Option<String>, String> {
        let Some(link) = self.link.as_mut() else {
            return Err("The other device ended the connection.".into());
        };
        match link.poll_with(wait)? {
            Some(Msg::Data {
                session,
                body,
                more,
            }) if session == self.session => {
                let plain = self
                    .crypto
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .open(&unb64(&body)?)?;
                let Some(line) = self.joiner.add(plain, more)? else {
                    return Ok(None);
                };
                self.got += 1;
                // S4: the master's answer to the probe: it unpacks, so long lines go packed from now on.
                if line == PACK_PROBE.as_bytes() {
                    self.packing.store(true, Ordering::SeqCst);
                    return Ok(None);
                }
                let line = String::from_utf8_lossy(&unpack(line)?).to_string();
                // PLAN-MULTI-RELAY 5: the other device's relay table, asked for by this side, is kept here.
                #[cfg(not(phone_core))]
                if self.took_relays(&line) {
                    return Ok(None);
                }
                Ok(Some(line))
            }
            Some(Msg::Close { session }) if session == self.session => {
                Err("The other computer ended the connection.".into())
            }
            _ => Ok(None),
        }
    }

    pub fn close(&mut self) {
        self.sender().close();
    }
}

// Links between devices of one Jagnar account (PLAN-ACCOUNT-DEVICES 6) -------------------------------------------------
//
// Two devices of the same account need no pairing: each has its own device keys (device_keys.rs) and trusts the other's
// signing key through the approvals (device_trust.rs). The app asks the relay for the other device by its signing key
// (the relay knows which master proved that key, DeviceHello), with `pairing` set to ACCOUNT followed by its own
// signing key. Both sides seal the session with a key from their two sealing keys (link_key) and both random values,
// so the relay passes only sealed text. Before any line passes, each side's first line is its proof: its signature of
// both random values and both signing keys, checked against the key it trusts. A device that is not trusted, not on
// the account's list, or cannot sign as the key it names is refused. Paired machines keep the pairing key road as it
// was; an older relay or master answers an account device "not online" or "not paired" and nothing else changes.

/// The `pairing` of a Connect from a device of the same account: this, then its signing key.
pub const ACCOUNT: &str = "account:";
/// The first sealed line each way on an account link: the proof, then the signature (base64).
pub(crate) const PROOF: &str = "\u{2}proof ";
/// The master's line once the other device's proof checked out: the link is open from here on.
pub(crate) const PROVEN: &str = "\u{2}proven";
/// What the account link's key is made for (link_key's context).
pub(crate) const LINK_CONTEXT: &[u8] = b"jagnar account link v1";

/// What a side signs to prove it holds its signing key on this session: its role, both random values (as sent) and
/// both signing keys, so a proof is good for one session, one direction and one pair of devices only.
pub(crate) fn proof_message(
    role: &str,
    handler_nonce: &str,
    master_nonce: &str,
    signer: &str,
    peer: &str,
) -> String {
    format!("jagnar-account-link-v1\n{role}\n{handler_nonce}\n{master_nonce}\n{signer}\n{peer}")
}

/// Whether `line` is `signer`'s proof for this session.
pub(crate) fn proof_checks(
    line: &[u8],
    role: &str,
    hn: &str,
    mn: &str,
    signer: &str,
    peer: &str,
) -> bool {
    line.strip_prefix(PROOF.as_bytes())
        .and_then(|sig| std::str::from_utf8(sig).ok())
        .is_some_and(|sig| {
            crate::device_keys::verify(
                signer,
                proof_message(role, hn, mn, signer, peer).as_bytes(),
                sig.trim(),
            )
        })
}

/// Opens a sealed session with another device of this account through `relay`: `peer_sign` and `peer_seal` are its
/// public keys as this device trusts them (device_trust.rs `Trust::peer`). Answers once the other device proved its
/// signing key; the conversation then carries the same lines as a paired session. The phone's core opens its account
/// links with this too (PLAN-ACCOUNT-DEVICES 8).
pub fn open_account_session(
    relay: &str,
    keys: &crate::device_keys::DeviceKeys,
    peer_sign: &str,
    peer_seal: &str,
) -> Result<Conversation, String> {
    open_account_as(relay, keys, &keys.public().sign_key, peer_sign, peer_seal)
}

/// The same, naming itself as `me` (tests: a device that names a key it does not hold).
fn open_account_as(
    relay: &str,
    keys: &crate::device_keys::DeviceKeys,
    me: &str,
    peer_sign: &str,
    peer_seal: &str,
) -> Result<Conversation, String> {
    if peer_sign.is_empty() || peer_sign == me {
        return Err("That is not another device of this account.".into());
    }
    let key = keys.link_key(peer_seal, LINK_CONTEXT)?;
    let mut link = Link::connect(relay)?;
    let nonce = random_bytes::<16>()?;
    let hn = b64(&nonce);
    link.send(&Msg::Connect {
        master_id: String::new(),
        pairing: format!("{ACCOUNT}{me}"),
        nonce: hn.clone(),
        session: 0,
        device: peer_sign.to_string(),
    })?;
    let (session, mn) =
        match link.wait(30, |m| matches!(m, Msg::Accept { .. } | Msg::Reject { .. }))? {
            Msg::Accept { session, nonce, .. } => (session, nonce),
            Msg::Reject { reason, .. } => return Err(reason),
            _ => unreachable!(),
        };
    let crypto = Session::new(&key, &nonce, &unb64(&mn)?, false)?;
    let mut c = Conversation::over_relay(link, session, crypto);
    let sig = keys.sign(proof_message("handler", &hn, &mn, me, peer_sign).as_bytes());
    c.send_line(&format!("{PROOF}{sig}"))?;
    // The other device's proof comes first, then its word that this device's proof checked out; nothing else is
    // taken before them.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut proven = false;
    loop {
        if Instant::now() > deadline {
            c.close();
            return Err("The other device did not prove who it is in time.".into());
        }
        let line = c
            .poll_line()
            .map_err(|_| "The other device refused the link.".to_string())?;
        let Some(line) = line else { continue };
        if !proven {
            if !proof_checks(line.as_bytes(), "master", &hn, &mn, peer_sign, me) {
                c.close();
                return Err(
                    "The other device could not prove it is the device you approved.".into(),
                );
            }
            proven = true;
        } else if line == PROVEN {
            // PLAN-MULTI-RELAY 6: lines are counted from here on both sides.
            c.got = 0;
            break;
        } else {
            c.close();
            return Err("The other device did not open the link.".into());
        }
    }
    // S4: asks whether the other device unpacks long lines (as for a paired session).
    c.send_line(PACK_PROBE)?;
    Ok(c)
}

/// PLAN-ACCOUNT-DEVICES 6, for the window's list of account devices (step 5): opens a sealed session with the device
/// `device` of this account (its id on the account, `s-…`, or its signing key). Refused unless this device is signed
/// in to the account (its trust in `dir` is for `keys`) and `device` is trusted and on the account's list.
/// PLAN-ACCOUNT-DEVICES 7: the home network first: when the device answers on the local network (home.rs) the session
/// runs on a direct link there with no relay at all (so it works while the relay is down or blocked); only otherwise
/// does it go through `relay`, and a relay session then still takes a direct link when the device offers one.
#[cfg(not(phone_core))]
pub fn open_account_device(
    dir: &Path,
    relay: &str,
    keys: &crate::device_keys::DeviceKeys,
    device: &str,
) -> Result<Conversation, String> {
    open_account_device_on(dir, &[relay.to_string()], keys, device)
}

/// PLAN-MULTI-RELAY 3: the same through `relays` (best first). PLAN-MULTI-RELAY 5: it opens on the first two the
/// device answers on and keeps the one whose round trip through the other device is faster.
#[cfg(not(phone_core))]
pub fn open_account_device_on(
    dir: &Path,
    relays: &[String],
    keys: &crate::device_keys::DeviceKeys,
    device: &str,
) -> Result<Conversation, String> {
    let trust = crate::device_trust::Trust::read(dir);
    if trust.uid.is_empty() || trust.me != keys.public().sign_key {
        return Err("This device is not signed in to a Jagnar account yet.".into());
    }
    let (sign, known) = trust
        .peer_named(device)
        .ok_or("That device is not one of your approved devices on this account.")?;
    if let Some(addr) = crate::home::find(keys, &sign, crate::home::FIND_WAIT) {
        let slot = crate::direct::Slot::default();
        if let Ok((lines, session)) = crate::home::link(keys, &sign, &known.seal, addr, 0, &slot) {
            return Conversation::at_home(slot, lines, session);
        }
    }
    // PLAN-MULTI-RELAY 5: the best two relays the device is on, the faster round trip kept.
    let mut c = links::open_on_best(relays, keys, &sign, &known.seal)?;
    c.take_home_road(keys, &sign, &known.seal);
    Ok(c)
}

#[cfg(not(phone_core))]
impl Conversation {
    /// PLAN-ACCOUNT-DEVICES 7: an account session that opened on the relay asks the other device for a direct road
    /// (as a paired app does, sealed inside the session) and joins it, proven by both device keys again (home.rs);
    /// lines then go straight there while it is up and over the relay when it drops. The device answers at once
    /// (an empty offer when it has no road), so this waits OFFER_WAIT at most; nothing changes when no road works.
    fn take_home_road(&mut self, keys: &crate::device_keys::DeviceKeys, sign: &str, seal: &str) {
        const OFFER_WAIT: Duration = Duration::from_millis(1500);
        if self.send_line(crate::direct::ASK).is_err() {
            return;
        }
        let deadline = Instant::now() + OFFER_WAIT;
        let offer = loop {
            if Instant::now() > deadline {
                return;
            }
            match self.poll_relay(true) {
                Ok(Some(line)) => match line.strip_prefix(crate::direct::OFFER) {
                    Some(o) => break serde_json::from_str::<crate::direct::Offer>(o).ok(),
                    None => self.early.push_back(line),
                },
                Ok(None) => {}
                Err(_) => return,
            }
        };
        let Some(offer) = offer else { return };
        for a in &offer.addrs {
            let Ok(ip) = a.parse::<std::net::IpAddr>() else {
                continue;
            };
            if !crate::direct::private(ip) {
                continue;
            }
            let addr = std::net::SocketAddr::new(ip, offer.port);
            if let Ok((lines, _)) =
                crate::home::link(keys, sign, seal, addr, self.session, &self.direct)
            {
                self.home = Some(lines);
                return;
            }
        }
    }
}

/// The master's wait for an account device's proof: who it must be and the session's random values.
#[cfg(not(phone_core))]
struct Proof {
    peer: String,
    me: String,
    hn: String,
    mn: String,
}

#[cfg(not(phone_core))]
impl Proof {
    fn checks(&self, line: &[u8]) -> bool {
        proof_checks(line, "handler", &self.hn, &self.mn, &self.peer, &self.me)
    }
}

// The master's side ----------------------------------------------------------------------------------------------------

#[cfg(not(phone_core))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub pairing: String,
    pub name: String,
    pub added: i64,
    /// The pairing key (base64). The file is readable by this user only.
    pub key: String,
    /// The device's own id on the Jagnar account, when it told one (a phone does): removed there, it is removed here.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine: String,
    /// Mobile step 11: the phone's push token (Firebase), when it gave one; empty = no pushes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub push: String,
    /// PLAN-ACCOUNT-DEVICES 10: the projects this paired computer may reach (their ids, pair_limits.rs); none kept =
    /// every project, as for every pairing made before limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<String>>,
}

#[cfg(not(phone_core))]
/// What a master keeps about the relay (relay.json in its data folder).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub relay: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub master_id: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub devices: Vec<Device>,
    /// PLAN-ACCOUNT-DEVICES 8: push tokens of the account's phones that reach this computer over account links (no
    /// pairing), by the phone's signing key. A phone that is no longer one of this account's approved devices gets no
    /// push (checked at each push).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub account_push: std::collections::BTreeMap<String, String>,
}

#[cfg(not(phone_core))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Activity {
    pub at: i64,
    pub device: String,
    pub what: String,
}

#[cfg(not(phone_core))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Live {
    pub session: u64,
    pub device: String,
    pub since: i64,
    /// h4: its answers go over a direct link on the home network now (else through the relay).
    pub direct: bool,
}

#[cfg(not(phone_core))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub relay: String,
    pub enabled: bool,
    pub connected: bool,
    pub name: String,
    pub devices: Vec<(String, String, i64)>,
    pub sessions: Vec<Live>,
    /// A pairing code waiting, with seconds left.
    pub code: Option<(String, u64)>,
    /// The waiting code as a pairing link, for the QR code a phone scans (empty when no code waits).
    pub pair_link: String,
    pub error: String,
    /// 24rl R3: the road the link to the relay took (OWN_PORT or THROUGH_SAVED; empty before the first link).
    pub road: String,
    /// 24rl F3: today's use of the relay as it last told it (None before it said; older relays never do).
    pub usage: Option<Usage>,
    /// PLAN-ACCOUNT-DEVICES 10: the paired devices limited to chosen projects (pairing id to project ids); a device
    /// not named here reaches every project.
    pub limits: std::collections::BTreeMap<String, Vec<String>>,
}

#[cfg(not(phone_core))]
/// 24rl F3: relayed bytes today, the relay's daily cap (0 = none) and when slowing ends (unix seconds, 0 = not slowed).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub used: u64,
    pub cap: u64,
    pub slowed_until: i64,
}

#[cfg(not(phone_core))]
struct Pending {
    code: Code,
    until: Instant,
    /// After the handler joined: its connection, the key, and the pairing id.
    joined: Option<(u64, [u8; 32], String)>,
}

#[cfg(not(phone_core))]
struct LiveSession {
    device: String,
    since: i64,
    input: Sender<Vec<u8>>,
    /// The relay session under it (swapped when the app opens a new one under a direct link that outlived the old).
    route: Arc<Mutex<RelayRoute>>,
    joiner: Joiner,
    /// What the session's answers are written to (sealed in order); the probe's answer goes here too.
    out: Arc<Mutex<Box<dyn Write + Send>>>,
    /// S3: the pairing it was opened with, its key, and the direct link its answers take while one is up.
    pairing: String,
    key: [u8; 32],
    direct: crate::direct::Slot,
    /// PLAN-ACCOUNT-DEVICES 6: an account device's session waits for its proof; no line passes before it.
    proof: Option<Proof>,
    /// PLAN-MULTI-RELAY 4: since when an account session waits for the app to bring it onto another relay (its relay
    /// forgot it), and the calls it took (a call sent again after a move is not run twice).
    parked: Option<Instant>,
    calls: Option<Arc<Mutex<links::Calls>>>,
}

/// PLAN-ACCOUNT-DEVICES 1: the app's line in a new relay session that joins it to the session it had before (the
/// old session's id after it), when a direct link carried that session on after its relay session ended. The master
/// answers RESUMED over the new relay session once joined. Neither is JSON, so an older master's core leaves it.
pub const RESUME: &str = "\u{2}resume ";
/// PLAN-MULTI-RELAY 4: the app's last line in a session it closes on purpose (not JSON: an older core leaves it).
pub const BYE: &str = "\u{2}bye";
pub const RESUMED: &str = "\u{2}resumed";
/// PLAN-MULTI-RELAY 6: the master's line right after RESUMED when the app's RESUME said how many lines it got on the
/// old relay (a number after the relay's address): this, then how many of the lines after those follow again. Not
/// JSON: an older app leaves it.
pub const AGAIN: &str = "\u{2}again ";
/// PLAN-MULTI-RELAY 5: the app asks the other device for its measured relay table with this line alone; the answer is
/// this, a space and the table (JSON rows, relay_quality::Row). Not JSON either: an older core leaves the ask.
pub const RELAYS: &str = "\u{2}relays";
/// PLAN-MULTI-RELAY 5: the app's last line in a session it opened beside another and did not keep (the other relay
/// was faster): it ends at once and quietly.
pub const SPARE: &str = "\u{2}spare";

#[cfg(not(phone_core))]
/// The relay road under a live session: its relay session id, the key state it is sealed with, where its messages go
/// out, and whether the relay still has it.
#[derive(Clone)]
struct RelayRoute {
    session: u64,
    crypto: Arc<Mutex<Session>>,
    outbox: Sender<Msg>,
    /// S4: the app said it unpacks long lines; answers go packed.
    packing: Arc<AtomicBool>,
    /// False once the relay forgot the session (its link dropped or it closed the session) while a direct link
    /// carried it on.
    up: bool,
    /// PLAN-MULTI-RELAY 4: an account session's lines wait here while it has no relay road (up to links::HOLD_MAX),
    /// and go out on the next road it is brought onto.
    holds: bool,
    held: Vec<Vec<u8>>,
    held_bytes: usize,
    /// PLAN-MULTI-RELAY 6: an account session's lines sent on this road, for the ones a stalled relay swallowed.
    sent: links::Sent,
}

#[cfg(not(phone_core))]
impl RelayRoute {
    /// Seals a line and sends it over the relay (an error when the relay no longer has the session).
    fn send(&mut self, line: &[u8]) -> Result<(), String> {
        if !self.up {
            if self.holds && self.held_bytes + line.len() <= links::HOLD_MAX {
                self.held_bytes += line.len();
                self.held.push(line.to_vec());
                return Ok(());
            }
            return Err("The relay session has ended.".into());
        }
        let sealed = seal_line(
            &mut self.crypto.lock().unwrap_or_else(|e| e.into_inner()),
            self.session,
            line,
            self.packing.load(Ordering::SeqCst),
        )?;
        for m in sealed {
            self.outbox.send(m).map_err(|_| "link gone".to_string())?;
        }
        if self.holds {
            self.sent.note(line);
        }
        Ok(())
    }
}

#[cfg(not(phone_core))]
impl LiveSession {
    /// The session is over: its direct link ends too (its reader holds the session's input, so a link left up would
    /// still hand lines in). Gives the device's name for the log.
    fn end(self) -> String {
        crate::direct::close_slot(&self.direct);
        self.device
    }
}

#[cfg(not(phone_core))]
#[derive(Default)]
struct Inner {
    config: Config,
    connected: bool,
    error: String,
    pending: Option<Pending>,
    sessions: HashMap<u64, LiveSession>,
    activity: Vec<Activity>,
    /// Bumped to make the running link reconnect or stop (settings changed).
    generation: u64,
    /// 24rl F3: what the relay last said about today's use.
    usage: Option<Usage>,
    /// The link thread's last sign of life (owner 2026-12-03: Home PC's link dropped with the home internet and
    /// never came back, the laptop saw "not online" for hours).
    beat: Option<Instant>,
}

#[cfg(not(phone_core))]
/// The master's relay side, shared by its link thread, its sessions and the commands that manage it.
pub struct RelayMaster {
    inner: Mutex<Inner>,
    outbox: Mutex<Option<Sender<Msg>>>,
    file: PathBuf,
    /// S3: the port this master takes direct links on (once listening; None before, or when no port was free).
    direct_port: Mutex<Option<Option<u16>>>,
    /// The watchdog thread is running (one per master).
    watching: AtomicBool,
    /// PLAN-ACCOUNT-DEVICES 15: a link to the relay is kept (remote access on, or signed in to an account).
    linked: AtomicBool,
    /// Itself, for the sessions' readers (a phone's push token is kept by the link that carried it).
    me: std::sync::Weak<RelayMaster>,
    /// PLAN-ACCOUNT-DEVICES 6: this device's keys when not the process's own (tests run several devices at once).
    keys: Mutex<Option<Arc<crate::device_keys::DeviceKeys>>>,
    /// The device key the relay was told on the current link (DeviceHello), empty before.
    told_key: Mutex<String>,
    /// PLAN-ACCOUNT-DEVICES 7: the port this master answers the account's devices on the home network on (once
    /// listening; None before, or when the port was taken), and the master its home sessions are served by.
    home_port: Mutex<Option<Option<u16>>>,
    master: Mutex<std::sync::Weak<crate::master::Master>>,
    /// Tests: no answer on the home network, and no direct road for account sessions (the relay alone).
    #[cfg(test)]
    no_home: AtomicBool,
    #[cfg(test)]
    no_account_direct: AtomicBool,
    /// PLAN-ACCOUNT-DEVICES 11: the sessions this device opened with its account's other devices (so a sign-out can
    /// cut them).
    opened: Mutex<Vec<Opened>>,
    /// PLAN-ACCOUNT-DEVICES 13: asked before a device of the account that proved its key gets its link: a fresh look
    /// at the account's list when the last one is older than the quick check (master.rs), so a device signed out
    /// while no link was open is refused at once, not served until the next five-minute look.
    freshen: Mutex<Option<Freshen>>,
    /// PLAN-MULTI-RELAY 3: the relays this device keeps its account side open on, nearest first (relay.json's among
    /// them, tag 0), the generation their links run for, and the list and time zone a test gave instead of the kept
    /// knowledge's and this computer's (relay_links.rs).
    links: Mutex<Vec<links::RelayLink>>,
    links_for: Mutex<Option<u64>>,
    pick: Mutex<Option<(Vec<crate::relay_list::RelayEntry>, Option<String>)>>,
    /// PLAN-MULTI-RELAY 4: what is measured about the linked relays, and whether the thread that ends account sessions
    /// left waiting too long for a move is running (relay_links.rs).
    quality: Mutex<crate::relay_quality::Table>,
    sweeping: AtomicBool,
}

/// PLAN-ACCOUNT-DEVICES 13: a fresh look at the account (see `RelayMaster::freshen`).
#[cfg(not(phone_core))]
pub type Freshen = Arc<dyn Fn() + Send + Sync>;

/// PLAN-ACCOUNT-DEVICES 11: a session this device opened with another device of its account: the other device's
/// signing key, the session's cut flag and a way to tell the relay it ended.
#[cfg(not(phone_core))]
struct Opened {
    peer: String,
    cut: Arc<AtomicBool>,
    sender: ConversationSender,
}

#[cfg(not(phone_core))]
impl crate::direct::Sessions for RelayMaster {
    fn attach(&self, session: u64, pairing: &str) -> Option<crate::direct::Attach> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // PLAN-ACCOUNT-DEVICES 7: an account session's direct link is proven by both device keys (`account`), never
        // by its sealing key alone.
        if pairing.starts_with(ACCOUNT) {
            return None;
        }
        let live = i
            .sessions
            .get(&session)
            .filter(|s| s.pairing == pairing && s.proof.is_none())?;
        Some(self.attach_live(live))
    }

    fn account(&self, stream: TcpStream, hello: crate::direct::Hello) -> Result<(), String> {
        let keys = self
            .device_keys()
            .ok_or("this computer is not signed in to a Jagnar account")?;
        let trust = crate::device_trust::Trust::read(self.dir());
        let me = self.me.clone();
        let log = move |device: &str, line: &[u8]| {
            if let Some(r) = me.upgrade() {
                r.log_command(device, line);
            }
        };
        crate::home::accept(
            stream,
            &hello,
            &keys,
            &trust,
            // PLAN-ACCOUNT-DEVICES 13: a device signed out a moment ago is refused before its link opens.
            |peer, name, session| {
                if !self.still_ours(peer) {
                    self.note(&format!(
                        "{name}: refused, it is no longer a device of this account"
                    ));
                    return None;
                }
                self.home_attach(peer, name, session)
            },
            log,
        )
    }
}

#[cfg(not(phone_core))]
impl crate::home::Home for RelayMaster {
    fn home_keys(&self) -> Option<Arc<crate::device_keys::DeviceKeys>> {
        self.device_keys()
    }

    fn home_trust(&self) -> crate::device_trust::Trust {
        crate::device_trust::Trust::read(self.dir())
    }

    fn link_port(&self) -> Option<u16> {
        (*self.direct_port.lock().unwrap_or_else(|e| e.into_inner())).flatten()
    }
}

#[cfg(not(phone_core))]
/// Reads lines from a channel (a session's decrypted input) as a stream. Both roads (relay and direct link) hand
/// their lines in here, so a phone's push token line (PUSH_LINE) is taken out here and given to `on_push`.
struct ChannelReader {
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
    on_push: Box<dyn Fn(&str) + Send>,
}

#[cfg(not(phone_core))]
impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(b) => {
                    if let Some(rest) = b.strip_prefix(PUSH_LINE.as_bytes()) {
                        (self.on_push)(String::from_utf8_lossy(rest).trim());
                        continue;
                    }
                    self.buf = b;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(not(phone_core))]
/// Seals each line a session writes and sends it through the link.
struct SealingWriter {
    route: Arc<Mutex<RelayRoute>>,
    pending: Vec<u8>,
    /// S3: while a direct link is up, lines go there instead of the relay.
    direct: crate::direct::Slot,
    /// PLAN-MULTI-RELAY 4: an account session's calls; their answers are kept for a while.
    calls: Option<Arc<Mutex<links::Calls>>>,
}

#[cfg(not(phone_core))]
impl Write for SealingWriter {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        // rl4: only the new bytes are looked through. An answer arrives in many small writes (JSON is printed piece
        // by piece), and looking through all of it on every write took minutes for a chat of a few MB.
        let mut from = self.pending.len();
        self.pending.extend_from_slice(b);
        while let Some(at) = self.pending[from..].iter().position(|c| *c == b'\n') {
            let i = from + at;
            from = 0;
            let line: Vec<u8> = self.pending.drain(..=i).collect();
            if let Some(calls) = &self.calls {
                links::Calls::note_answer(calls, &line[..line.len() - 1]);
            }
            if crate::direct::try_send(&self.direct, &line[..line.len() - 1]) {
                continue;
            }
            self.route
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(&line[..line.len() - 1])
                .map_err(std::io::Error::other)?;
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(not(phone_core))]
/// rl1 + PLAN-ACCOUNT-DEVICES 1: the relay forgot these sessions (its link dropped, or it closed one). A session whose
/// direct link is up lives on over it, its relay road marked gone, until the app joins a new relay session to it
/// (RESUME) or the direct link ends too; the others end. Answers the devices whose session ended.
fn relay_forgot(i: &mut Inner, which: impl Fn(u64) -> bool) -> Vec<String> {
    let ids: Vec<u64> = i.sessions.keys().copied().filter(|id| which(*id)).collect();
    let mut ended = Vec::new();
    for id in ids {
        let carried = i
            .sessions
            .get(&id)
            .filter(|s| crate::direct::is_up(&s.direct));
        match carried {
            Some(s) => s.route.lock().unwrap_or_else(|e| e.into_inner()).up = false,
            // PLAN-MULTI-RELAY 4: a proven account session waits a while for the app to bring it onto another relay.
            None if i.sessions.get(&id).is_some_and(links::parks) => {
                let Some(s) = i.sessions.get_mut(&id) else {
                    continue;
                };
                s.route.lock().unwrap_or_else(|e| e.into_inner()).up = false;
                s.parked.get_or_insert_with(Instant::now);
            }
            None => {
                if let Some(s) = i.sessions.remove(&id) {
                    ended.push(s.end());
                }
            }
        }
    }
    ended
}

#[cfg(not(phone_core))]
/// Joins the new relay session `new` to the session `old` of the same pairing: the old one (its command handler, its
/// streams and its direct link) takes the new relay road and id, and the new one's handler ends. Answers the device
/// and the old relay session id when the relay still had it (to be closed there), None when there is nothing to join.
/// PLAN-MULTI-RELAY 6: `got`, the lines the app said it got on the old road: the ones after those are sent again.
fn resume(i: &mut Inner, new: u64, old: u64, got: Option<u64>) -> Option<(String, Option<u64>)> {
    let pairing = i.sessions.get(&new)?.pairing.clone();
    let proven = |s: &LiveSession| s.pairing == pairing && s.proof.is_none();
    if old == new
        || !i.sessions.get(&new).is_some_and(proven)
        || !i.sessions.get(&old).is_some_and(proven)
    {
        return None;
    }
    let fresh = i.sessions.remove(&new)?;
    let mut kept = i.sessions.remove(&old)?;
    let road = fresh
        .route
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let gone = {
        let mut r = kept.route.lock().unwrap_or_else(|e| e.into_inner());
        let gone = r.up.then_some(r.session);
        // PLAN-MULTI-RELAY 4: the old relay session is closed on its own relay's link (it may be another relay's).
        if let Some(gone) = gone {
            let _ = r.outbox.send(Msg::Close { session: gone });
        }
        let held = std::mem::take(&mut r.held);
        let sent = std::mem::take(&mut r.sent);
        *r = road;
        // Told over the relay, not the direct link: the app waits for it in the new relay session.
        let _ = r.send(RESUMED.as_bytes());
        r.sent = links::Sent::default();
        // PLAN-MULTI-RELAY 6: what the stalled relay swallowed comes first, in order.
        if let Some(got) = got {
            let again = sent.after(got);
            let _ = r.send(format!("{AGAIN}{}", again.len()).as_bytes());
            for line in again {
                let _ = r.send(&line);
            }
        }
        // PLAN-MULTI-RELAY 4: what the session said while it had no relay road follows, in order.
        for line in held {
            let _ = r.send(&line);
        }
        gone
    };
    // The fresh session's handler ends with its input (dropped here); its direct slot was never used.
    kept.joiner = fresh.joiner;
    kept.parked = None;
    let device = kept.device.clone();
    i.sessions.insert(new, kept);
    Some((device, gone))
}

#[cfg(not(phone_core))]
impl RelayMaster {
    /// What a direct link joining the live session `live` is handed.
    fn attach_live(&self, live: &LiveSession) -> crate::direct::Attach {
        let (me, slot) = (self.me.clone(), live.direct.clone());
        crate::direct::Attach {
            key: live.key,
            input: live.input.clone(),
            slot: live.direct.clone(),
            ended: Box::new(move || {
                if let Some(r) = me.upgrade() {
                    r.direct_ended(&slot);
                }
            }),
        }
    }

    /// PLAN-ACCOUNT-DEVICES 7: the account device `peer` (named `name` here) proved its key on a direct link. It joins
    /// its relay session `session` (only a proven one of the same device), or, for 0, gets a session of its own on
    /// the home network with no relay road under it (it ends with its direct link). Answers the session's id.
    fn home_attach(
        &self,
        peer: &str,
        name: &str,
        session: u64,
    ) -> Option<(u64, crate::direct::Attach)> {
        let pairing = format!("{ACCOUNT}{peer}");
        if session != 0 {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let fits = |s: &&LiveSession| s.pairing == pairing && s.proof.is_none();
            // PLAN-MULTI-RELAY 3: a session on another relay's link is kept under its relay id with that link's tag.
            let live = i.sessions.get(&session).filter(fits).or_else(|| {
                i.sessions
                    .iter()
                    .find(|(id, s)| links::relay_id(**id) == Some(session) && fits(s))
                    .map(|(_, s)| s)
            })?;
            return Some((session, self.attach_live(live)));
        }
        let master = self
            .master
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade()?;
        // Relay sessions are numbered from 1 up; a home session's id has the top bit set, so the two never meet.
        let id = random_bytes::<8>().ok().map(u64::from_le_bytes)? | (1 << 63);
        let (outbox, _) = channel::<Msg>();
        let route = RelayRoute {
            session: id,
            crypto: Arc::new(Mutex::new(
                Session::new(&random_bytes::<32>().ok()?, &[0; 16], &[0; 16], true).ok()?,
            )),
            outbox,
            packing: Arc::default(),
            up: false,
            holds: false,
            held: Vec::new(),
            held_bytes: 0,
            sent: Default::default(),
        };
        self.add_session(id, (name, &pairing), [0; 32], route, None, &master);
        self.note(&format!("{name}: linked on the home network"));
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Some((id, self.attach_live(i.sessions.get(&id)?)))
    }

    /// A line that came in from `device`: the activity log keeps which command it was, not its contents.
    fn log_command(&self, device: &str, line: &[u8]) {
        let cmd = serde_json::from_slice::<serde_json::Value>(line)
            .ok()
            .and_then(|v| v["cmd"].as_str().map(String::from))
            .unwrap_or_default();
        if !cmd.is_empty() && !QUIET.contains(&cmd.as_str()) {
            self.log(device, &cmd);
        }
    }

    /// PLAN-ACCOUNT-DEVICES 1: a session's direct link ended. When the relay had already forgotten that session, it
    /// ends now (nothing carries it any more).
    fn direct_ended(&self, slot: &crate::direct::Slot) {
        let ended = {
            let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let id = i.sessions.iter().find_map(|(id, s)| {
                (Arc::ptr_eq(&s.direct, slot)
                    && !crate::direct::is_up(&s.direct)
                    && !s.route.lock().unwrap_or_else(|e| e.into_inner()).up)
                    .then_some(*id)
            });
            id.and_then(|id| i.sessions.remove(&id)).map(|s| s.end())
        };
        if let Some(device) = ended {
            self.note(&format!(
                "{device}: its direct link ended after the relay session"
            ));
            self.log(&device, "disconnected");
        }
    }

    /// The open sessions' relay ids (tests see a session take a new relay road).
    #[cfg(test)]
    pub fn session_ids(&self) -> Vec<u64> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.sessions.keys().copied().collect()
    }

    pub fn open(data: &Path) -> Arc<Self> {
        let file = data.join("relay.json");
        let config: Config = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Arc::new_cyclic(|me| Self {
            inner: Mutex::new(Inner {
                config,
                ..Inner::default()
            }),
            outbox: Mutex::new(None),
            file,
            direct_port: Mutex::new(None),
            watching: AtomicBool::new(false),
            linked: AtomicBool::new(false),
            me: me.clone(),
            keys: Mutex::default(),
            told_key: Mutex::default(),
            home_port: Mutex::new(None),
            master: Mutex::default(),
            #[cfg(test)]
            no_home: AtomicBool::new(false),
            #[cfg(test)]
            no_account_direct: AtomicBool::new(false),
            opened: Mutex::default(),
            freshen: Mutex::default(),
            links: Mutex::default(),
            links_for: Mutex::default(),
            pick: Mutex::default(),
            quality: Mutex::default(),
            sweeping: AtomicBool::new(false),
        })
    }

    /// PLAN-ACCOUNT-DEVICES 13: what to run for a fresh look at the account before a device's link opens.
    pub fn on_account_link(&self, f: Freshen) {
        *self.freshen.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// PLAN-ACCOUNT-DEVICES 13: whether `peer` (a signing key that just proved itself) is still another device of this
    /// account, after a fresh look at the account when one is due: a device signed out on the website a minute ago
    /// is refused here, before any line of its passes.
    fn still_ours(&self, peer: &str) -> bool {
        let f = self
            .freshen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(f) = f {
            f();
        }
        crate::device_trust::Trust::read(self.dir())
            .peer(peer)
            .is_some()
    }

    /// Tests: this master does not answer on the home network, and gives account sessions no direct road, so they
    /// stay on the relay.
    #[cfg(test)]
    pub fn relay_only(&self) {
        self.no_home.store(true, Ordering::SeqCst);
        self.no_account_direct.store(true, Ordering::SeqCst);
    }

    /// Tests: this master does not answer on the home network (a direct road inside a relay session still works).
    #[cfg(test)]
    pub fn not_on_home_network(&self) {
        self.no_home.store(true, Ordering::SeqCst);
    }

    /// Tests: a link to the relay is kept (PLAN-ACCOUNT-DEVICES 15).
    #[cfg(test)]
    pub fn is_linked(&self) -> bool {
        self.linked.load(Ordering::SeqCst)
    }

    /// Tests (here and the phone core's, which run a real master): this master is the device with `keys`.
    pub fn use_device_keys(&self, keys: Arc<crate::device_keys::DeviceKeys>) {
        *self.keys.lock().unwrap_or_else(|e| e.into_inner()) = Some(keys);
    }

    /// The data folder (relay.json's, where device-trust.json is too).
    fn dir(&self) -> &Path {
        self.file.parent().unwrap_or(Path::new("."))
    }

    /// PLAN-ACCOUNT-DEVICES 6: this device's keys, only once it signed in to an account (its trust names its key), so
    /// a master that never signed in makes no key for this.
    fn device_keys(&self) -> Option<Arc<crate::device_keys::DeviceKeys>> {
        let keys = match self.keys.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(k) => k,
            None => {
                if crate::device_trust::Trust::read(self.dir()).me.is_empty() {
                    return None;
                }
                crate::device_keys::this_device().ok()?
            }
        };
        let trust = crate::device_trust::Trust::read(self.dir());
        (trust.me == keys.public().sign_key).then_some(keys)
    }

    /// PLAN-ACCOUNT-DEVICES 6: tells the relay this device's signing key (signed for this master's relay id), so the
    /// account's other devices can ask for it by that key. Once per link and key; called after each look at the
    /// account's devices too (a device that signed in while connected).
    pub fn announce_device(&self) {
        let Some(keys) = self.device_keys() else {
            return;
        };
        let (id, connected) = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (i.config.master_id.clone(), i.connected)
        };
        let key = keys.public().sign_key;
        let mut told = self.told_key.lock().unwrap_or_else(|e| e.into_inner());
        if !connected || id.is_empty() || *told == key {
            return;
        }
        let proof = keys.sign(crate::relay::device_hello_message(&id).as_bytes());
        if self
            .send(Msg::DeviceHello {
                key: key.clone(),
                proof,
            })
            .is_ok()
        {
            *told = key;
        }
    }

    /// PLAN-ACCOUNT-DEVICES 6, for the window's list (step 5): opens a sealed session with the account device `device`
    /// (its id on the account or its signing key) through this computer's relay. See `open_account_device`.
    /// PLAN-ACCOUNT-DEVICES 7: the home network is tried first, so a relay address that does not work holds nothing up.
    pub fn open_account_device(&self, device: &str) -> Result<Conversation, String> {
        let keys = self
            .device_keys()
            .ok_or("This device is not signed in to a Jagnar account yet.")?;
        // PLAN-MULTI-RELAY 3: the first relay (nearest first) whose link is up, then the others.
        let mut c = open_account_device_on(self.dir(), &self.open_order(), &keys, device)?;
        // PLAN-ACCOUNT-DEVICES 11: kept, so the other device signing out cuts it.
        if let Some((peer, known)) = crate::device_trust::Trust::read(self.dir()).peer_named(device)
        {
            // PLAN-MULTI-RELAY 4: a session on a relay moves to another when its relay gets bad.
            self.give_road(&mut c, &peer, &known.seal);
            let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
            opened.retain(|o| Arc::strong_count(&o.cut) > 1);
            opened.push(Opened {
                peer,
                cut: c.cut.clone(),
                sender: c.sender(),
            });
        }
        Ok(c)
    }

    /// PLAN-ACCOUNT-DEVICES 11: ends every link with a device of this account whose signing key `keep` refuses (it
    /// was signed out of the account, or this device was): the sessions it opened here end at once (over the relay
    /// and a direct link alike), and the sessions this device opened with it read as ended. Gives the names (or
    /// keys) of the devices cut off.
    pub fn cut_account_links(&self, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let open: Vec<u64> = i
            .sessions
            .iter()
            .filter(|(_, l)| {
                l.pairing
                    .strip_prefix(ACCOUNT)
                    .is_some_and(|peer| !keep(peer))
            })
            .map(|(s, _)| *s)
            .collect();
        let ended: Vec<(u64, String)> = open
            .into_iter()
            .filter_map(|s| i.sessions.remove(&s).map(|l| (s, l.end())))
            .collect();
        drop(i);
        let mut names = Vec::new();
        for (s, device) in ended {
            let _ = self.send(Msg::Close { session: s });
            self.log(&device, "signed out of the account, link closed");
            names.push(device);
        }
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        opened.retain(|o| {
            if Arc::strong_count(&o.cut) <= 1 {
                return false;
            }
            if keep(&o.peer) {
                return true;
            }
            o.cut.store(true, Ordering::SeqCst);
            o.sender.close();
            names.push(o.peer.clone());
            false
        });
        names
    }

    /// PLAN-ACCOUNT-DEVICES 11: whether a link with another device of this account is open (either way), so the
    /// quick sign-out check is worth a call to the site.
    pub fn has_account_links(&self) -> bool {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if i.sessions.values().any(|l| l.pairing.starts_with(ACCOUNT)) {
            return true;
        }
        drop(i);
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        opened.retain(|o| Arc::strong_count(&o.cut) > 1);
        !opened.is_empty()
    }

    /// S3: listens for direct links the first time remote access is on (tests take any free port).
    fn listen_direct(self: &Arc<Self>) {
        let mut port = self.direct_port.lock().unwrap_or_else(|e| e.into_inner());
        if port.is_none() {
            let from = if cfg!(test) { 0 } else { crate::direct::PORT };
            *port = Some(crate::direct::serve(self.clone(), from));
        }
    }

    /// PLAN-ACCOUNT-DEVICES 7: answers the account's devices that look for this one on the home network (tests take
    /// any free port on this computer).
    fn listen_home(self: &Arc<Self>) {
        #[cfg(test)]
        if self.no_home.load(Ordering::SeqCst) {
            return;
        }
        let mut port = self.home_port.lock().unwrap_or_else(|e| e.into_inner());
        if port.is_none() {
            let from = if cfg!(test) { 0 } else { crate::home::PORT };
            let me: Arc<dyn crate::home::Home> = self.clone();
            *port = Some(crate::home::serve(Arc::downgrade(&me), from));
        }
    }

    /// The direct road offered to a paired app (None: no port, or no private-network address).
    fn direct_offer(&self) -> Option<crate::direct::Offer> {
        let port = (*self.direct_port.lock().unwrap_or_else(|e| e.into_inner()))??;
        let addrs: Vec<String> = crate::direct::local_addresses()
            .iter()
            .map(|a| a.to_string())
            .collect();
        (!addrs.is_empty()).then_some(crate::direct::Offer { port, addrs })
    }

    fn save(&self, c: &Config) {
        let tmp = self.file.with_extension("tmp");
        if std::fs::write(&tmp, "").is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            if std::fs::write(&tmp, serde_json::to_string_pretty(c).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&tmp, &self.file);
            }
        }
    }

    fn log(&self, device: &str, what: &str) {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.activity.push(Activity {
            at: now_secs(),
            device: device.into(),
            what: what.into(),
        });
        let n = i.activity.len();
        if n > 300 {
            i.activity.drain(..n - 300);
        }
    }

    pub fn status(&self) -> Status {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        Status {
            relay: i.config.relay.clone(),
            enabled: i.config.enabled,
            connected: i.connected,
            name: i.config.name.clone(),
            devices: i
                .config
                .devices
                .iter()
                .map(|d| (d.pairing.clone(), d.name.clone(), d.added))
                .collect(),
            sessions: i
                .sessions
                .iter()
                .map(|(s, l)| Live {
                    session: *s,
                    device: l.device.clone(),
                    since: l.since,
                    direct: crate::direct::is_up(&l.direct),
                })
                .collect(),
            code: i
                .pending
                .as_ref()
                .filter(|p| p.until > now)
                .map(|p| (p.code.shown(), (p.until - now).as_secs())),
            pair_link: i
                .pending
                .as_ref()
                .filter(|p| p.until > now)
                .map(|p| pair_link(&i.config.relay, &p.code.shown()))
                .unwrap_or_default(),
            error: i.error.clone(),
            road: road_of(&i.config.relay).last,
            // A count from another UTC day is gone (the relay starts each day at nothing).
            usage: i
                .usage
                .filter(|u| u.slowed_until == 0 || u.slowed_until > now_secs()),
            limits: i
                .config
                .devices
                .iter()
                .filter_map(|d| Some((d.pairing.clone(), d.projects.clone()?)))
                .collect(),
        }
    }

    pub fn activity(&self) -> Vec<Activity> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.activity.iter().rev().take(100).cloned().collect()
    }

    /// Turns remote access on (with a relay address and this computer's name) or off.
    pub fn configure(
        self: &Arc<Self>,
        relay: &str,
        name: &str,
        enabled: bool,
        master: Arc<crate::master::Master>,
    ) -> Result<(), String> {
        let relay = if enabled {
            check_relay_url(relay)?
        } else {
            // Turned off: an empty box is still Jagnar's relay, so turning on again keeps this computer's id.
            check_relay_url(relay).unwrap_or_else(|_| relay.trim().to_string())
        };
        {
            let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            // An empty saved relay is Jagnar's too (24rl A1): the same relay keeps this computer's id.
            let was = check_relay_url(&i.config.relay).unwrap_or_else(|_| i.config.relay.clone());
            if was != relay {
                // Another relay: it gives this computer a new id.
                i.config.master_id.clear();
                i.config.secret.clear();
            }
            i.config.relay = relay;
            i.config.name = clean_name(name);
            i.config.enabled = enabled;
            // PLAN-ACCOUNT-DEVICES 15: turned off, a waiting pairing code is gone too.
            if !enabled {
                i.pending = None;
            }
            i.generation += 1;
            // ra1: the old link gives way now; "connected" waits for the new one's welcome (turned off: never).
            i.connected = false;
            i.error.clear();
            i.usage = None;
            let c = i.config.clone();
            drop(i);
            self.save(&c);
        }
        if !enabled {
            // PLAN-ACCOUNT-DEVICES 15: only other people's computers lose their sessions; your own devices stay.
            self.stop_paired_sessions();
        }
        self.start(master);
        Ok(())
    }

    /// PLAN-ACCOUNT-DEVICES 15: whether this computer keeps a link to the relay and its home and direct listeners:
    /// with remote access on (pairings), or while it is signed in to an account (its own devices always reach each
    /// other; the Remote access switch is only for other people's computers).
    fn wants_link(&self) -> bool {
        let enabled = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config
            .enabled;
        enabled
            || (self.device_keys().is_some()
                && !crate::device_trust::Trust::read(self.dir()).uid.is_empty())
    }

    /// Starts the link (remote access on, or signed in to an account); a running one notices a newer generation and
    /// gives way.
    pub fn start(self: &Arc<Self>, master: Arc<crate::master::Master>) {
        if !self.wants_link() {
            self.linked.store(false, Ordering::SeqCst);
            return;
        }
        let generation = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation;
        self.linked.store(true, Ordering::SeqCst);
        *self.master.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&master);
        self.listen_direct();
        self.listen_home();
        self.beat();
        self.watch(&master);
        // PLAN-MULTI-RELAY 4: account sessions left waiting for a move too long end.
        self.keep_sweeping();
        let me = self.clone();
        let links_master = master.clone();
        std::thread::spawn(move || me.run(generation, master));
        // PLAN-MULTI-RELAY 3: a signed-in device keeps its account side open on its nearest relays too.
        self.start_links(generation, &links_master);
    }

    /// PLAN-ACCOUNT-DEVICES 15: after each look at the account: signed in just now (remote access off), the link
    /// starts, so the account's devices find this one; signed out with remote access off, the link ends (every
    /// account link was cut already, and the home and direct listeners answer no device: the trust is gone).
    pub fn follow_account(self: &Arc<Self>, master: Arc<crate::master::Master>) {
        let want = self.wants_link();
        let had = self.linked.load(Ordering::SeqCst);
        if want && !had {
            self.note("signed in to the account: linked for its devices");
            self.start(master);
        } else if want {
            // PLAN-MULTI-RELAY 3: signed in while remote access kept the link: the other relays join now.
            let generation = self
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .generation;
            self.start_links(generation, &master);
        } else if !want && had {
            self.linked.store(false, Ordering::SeqCst);
            {
                let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                i.generation += 1;
                i.connected = false;
            }
            self.stop_sessions();
            self.note("signed out with remote access off: link ended");
        }
    }

    /// The link thread is alive (its loop came round).
    fn beat(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).beat = Some(Instant::now());
    }

    /// Owner 2026-12-03: after a home internet blip the link never came back and nothing said why. A line per change
    /// goes to relay.log beside relay.json (kept small), so the next time shows what happened.
    fn note(&self, what: &str) {
        use std::io::Write;
        let path = self.file.with_file_name("relay.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
            let _ = std::fs::rename(&path, path.with_extension("log.old"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(f, "{at} {what}");
        }
    }

    /// A link thread that stopped coming round (stuck in a lookup or a connect after the network went away) while
    /// remote access is on and nothing is connected: a new link is started in its place (the old one gives way).
    fn watch(self: &Arc<Self>, master: &Arc<crate::master::Master>) {
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let (me, master) = (Arc::downgrade(self), Arc::downgrade(master));
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(WATCH_EVERY);
                let (Some(me), Some(master)) = (me.upgrade(), master.upgrade()) else {
                    return;
                };
                let stuck = {
                    let mut i = me.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let stuck = link_stuck(
                        me.linked.load(Ordering::SeqCst),
                        i.connected,
                        i.beat.map(|b| b.elapsed()),
                    );
                    if stuck {
                        i.generation += 1;
                    }
                    stuck
                };
                if stuck {
                    me.note("the link stopped coming round: started a new one");
                    me.start(master);
                }
            }
        });
    }

    /// Tests: account sessions get no direct road (relay_only).
    fn account_direct_off(&self, account: bool) -> bool {
        #[cfg(test)]
        return account && self.no_account_direct.load(Ordering::SeqCst);
        #[cfg(not(test))]
        {
            let _ = account;
            false
        }
    }

    fn current(&self, generation: u64) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
            == generation
    }

    /// Keeps a link to the relay while remote access is on, reconnecting after a drop.
    fn run(self: Arc<Self>, generation: u64, master: Arc<crate::master::Master>) {
        let mut wait = Duration::from_secs(1);
        while self.current(generation) {
            self.beat();
            match self.connected_loop(generation, &master) {
                Ok(()) => return,
                Err(e) => {
                    self.note(&format!("link ended: {e}"));
                    // rl1: the sessions went with the link (the relay forgets them too), so they end here as
                    // well; the devices connect again on their own.
                    let ended: Vec<String> = {
                        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        // rl2: a link the relay had welcomed was working, so the next try comes soon again. The wait
                        // never went back down before: after a few drops each one cost a whole minute offline.
                        if i.connected {
                            wait = Duration::from_secs(1);
                        }
                        i.connected = false;
                        i.error = e;
                        // PLAN-MULTI-RELAY 3: the sessions of the other relays' links stay.
                        relay_forgot(&mut i, |id| links::tag_of(id) == 0)
                    };
                    for device in ended {
                        self.log(&device, "disconnected");
                    }
                }
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }

    fn connected_loop(
        &self,
        generation: u64,
        master: &Arc<crate::master::Master>,
    ) -> Result<(), String> {
        let (relay, id, secret) = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (
                // PLAN-ACCOUNT-DEVICES 15: remote access off keeps the box as typed (an empty one is Jagnar's relay).
                check_relay_url(&i.config.relay).unwrap_or_else(|_| i.config.relay.clone()),
                i.config.master_id.clone(),
                i.config.secret.clone(),
            )
        };
        let mut link = Link::connect(&relay)?;
        link.send(&Msg::HelloMaster {
            master_id: id,
            secret,
        })?;
        let (tx, rx) = channel::<Msg>();
        *self.outbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
        // sl1: what the sessions answer goes out at once on its own thread, not after the reader's next wait.
        let ended = Arc::new(AtomicBool::new(false));
        let writer = {
            let (out, ended) = (link.sender(), ended.clone());
            std::thread::spawn(move || {
                while !ended.load(Ordering::SeqCst) {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(m) => {
                            if out.send(&m).is_err() {
                                ended.store(true, Ordering::SeqCst);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
        };
        let mut measured = Instant::now();
        let result = loop {
            if !self.current(generation) {
                break Ok(());
            }
            if ended.load(Ordering::SeqCst) {
                break Err("The connection to the relay ended.".to_string());
            }
            self.beat();
            // PLAN-MULTI-RELAY 4: this relay's round trip is timed like the other linked relays'.
            if measured.elapsed() >= links::MEASURE_TICK {
                measured = Instant::now();
                let up = self
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .connected;
                if let Err(e) = self.measure(&mut link, &relay, up) {
                    break Err(e);
                }
            }
            match link.poll() {
                Ok(Some(m)) => {
                    if let Err(e) = self.on_message(m, &tx, master) {
                        break Err(e);
                    }
                }
                Ok(None) => {}
                Err(e) => break Err(e),
            }
        };
        ended.store(true, Ordering::SeqCst);
        let _ = writer.join();
        self.link_down(&relay);
        result
    }

    fn on_message(
        &self,
        m: Msg,
        tx: &Sender<Msg>,
        master: &Arc<crate::master::Master>,
    ) -> Result<(), String> {
        match m {
            Msg::Welcome {
                master_id, secret, ..
            } => {
                self.note("connected");
                let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                i.connected = true;
                i.error.clear();
                if i.config.master_id != master_id || i.config.secret != secret {
                    i.config.master_id = master_id;
                    i.config.secret = secret;
                    let c = i.config.clone();
                    drop(i);
                    self.save(&c);
                } else {
                    drop(i);
                }
                // A new link: the relay knows no device key for it yet.
                self.told_key
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                self.announce_device();
            }
            Msg::Error { message } => {
                self.inner.lock().unwrap_or_else(|e| e.into_inner()).error = message;
            }
            Msg::Usage {
                used,
                cap,
                slowed_until,
            } => {
                self.inner.lock().unwrap_or_else(|e| e.into_inner()).usage = Some(Usage {
                    used,
                    cap,
                    slowed_until,
                });
            }
            Msg::PairJoin {
                slot,
                handler,
                spake,
            } => {
                let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let (id, name) = (i.config.master_id.clone(), i.config.name.clone());
                let Some(p) = i.pending.as_mut().filter(|p| {
                    p.code.slot == slot && p.until > Instant::now() && p.joined.is_none()
                }) else {
                    return Ok(());
                };
                let start = pair_start(&p.code);
                let message = start.message.clone();
                let key = pair_finish(start, &unb64(&spake)?)?;
                let pairing = new_id()?;
                let card = MasterCard {
                    master_id: id,
                    name: card_name(&name),
                    pairing: pairing.clone(),
                };
                p.joined = Some((handler, key, pairing));
                let body = b64(&seal_once(
                    &key,
                    "master card",
                    &serde_json::to_vec(&card).unwrap_or_default(),
                )?);
                let _ = tx.send(Msg::PairReply {
                    handler,
                    spake: b64(&message),
                    body,
                });
            }
            Msg::PairConfirm { handler, body, .. } => {
                let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let Some((h, key, pairing)) = i.pending.as_ref().and_then(|p| p.joined.clone())
                else {
                    return Ok(());
                };
                if h != handler {
                    return Ok(());
                }
                let card: Option<HandlerCard> = open_once(&key, "handler card", &unb64(&body)?)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .filter(|c: &HandlerCard| c.pairing == pairing);
                let ok = card.is_some();
                if let Some(c) = card {
                    i.config.devices.push(Device {
                        pairing,
                        name: match clean_name(&c.name) {
                            n if n.is_empty() => "A device".into(),
                            n => n,
                        },
                        added: now_secs(),
                        key: b64(&key),
                        machine: account_machine(&c.machine),
                        push: String::new(),
                        projects: None,
                    });
                    let cfg = i.config.clone();
                    i.pending = None;
                    drop(i);
                    self.save(&cfg);
                }
                let _ = tx.send(Msg::PairDone { handler, ok });
            }
            Msg::Connect {
                pairing,
                nonce,
                session,
                device,
                ..
            } => {
                if let Some(peer) = pairing.strip_prefix(ACCOUNT) {
                    return self.account_connect(peer, &device, &nonce, session, tx, master);
                }
                let device = {
                    let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    // PLAN-ACCOUNT-DEVICES 15: with remote access off, paired computers and phones are refused (the
                    // link is up only for the account's own devices).
                    if !i.config.enabled {
                        drop(i);
                        let _ = tx.send(Msg::Reject {
                            session,
                            reason: "Remote access is turned off on that computer.".into(),
                        });
                        return Ok(());
                    }
                    i.config
                        .devices
                        .iter()
                        .find(|d| d.pairing == pairing)
                        .cloned()
                };
                let Some(device) = device else {
                    let _ = tx.send(Msg::Reject {
                        session,
                        reason: "This device is no longer paired with that computer.".into(),
                    });
                    return Ok(());
                };
                let key: [u8; 32] = match unb64(&device.key).ok().and_then(|k| k.try_into().ok()) {
                    Some(k) => k,
                    None => return Ok(()),
                };
                let mine = random_bytes::<16>()?;
                let crypto = Session::new(&key, &unb64(&nonce)?, &mine, true)?;
                self.start_session(
                    session,
                    (&device.name, &device.pairing),
                    key,
                    crypto,
                    (&mine, None),
                    tx,
                    master,
                );
            }
            Msg::Data {
                session,
                body,
                more,
            } => {
                let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let Some(live) = i.sessions.get_mut(&session) else {
                    return Ok(());
                };
                let crypto = live
                    .route
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .crypto
                    .clone();
                let plain = crypto
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .open(&unb64(&body)?)
                    .and_then(|p| live.joiner.add(p, more))
                    .and_then(|line| match line {
                        Some(l) if l != PACK_PROBE.as_bytes() => unpack(l).map(Some),
                        other => Ok(other),
                    });
                // PLAN-ACCOUNT-DEVICES 6: an account device's first line is its proof; anything else ends the session.
                if let Some(p) = live.proof.as_ref() {
                    match &plain {
                        Ok(None) => return Ok(()),
                        Ok(Some(line)) if p.checks(line) => {
                            let peer = p.peer.clone();
                            drop(i);
                            // PLAN-ACCOUNT-DEVICES 13: still a device of this account after a fresh look (it may
                            // have been signed out since the last one).
                            let ours = self.still_ours(&peer);
                            let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                            let Some(live) = i.sessions.get_mut(&session) else {
                                return Ok(());
                            };
                            let device = live.device.clone();
                            if !ours {
                                if let Some(l) = i.sessions.remove(&session) {
                                    l.end();
                                }
                                drop(i);
                                let _ = tx.send(Msg::Close { session });
                                self.note(&format!(
                                    "{device}: refused, it is no longer a device of this account"
                                ));
                                self.log(&device, "refused: signed out of the account");
                                return Ok(());
                            }
                            live.proof = None;
                            let out = live.out.clone();
                            let route = live.route.clone();
                            drop(i);
                            let _ = out
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .write_all(format!("{PROVEN}\n").as_bytes());
                            // PLAN-MULTI-RELAY 6: lines are counted from here on both sides.
                            route.lock().unwrap_or_else(|e| e.into_inner()).sent =
                                links::Sent::default();
                            self.note(&format!("{device}: an account device proved its key"));
                            return Ok(());
                        }
                        _ => {
                            let device = live.device.clone();
                            if let Some(l) = i.sessions.remove(&session) {
                                l.end();
                            }
                            drop(i);
                            let _ = tx.send(Msg::Close { session });
                            self.note(&format!("{device}: refused, its proof did not check out"));
                            self.log(&device, "refused: not proven");
                            return Ok(());
                        }
                    }
                }
                match plain {
                    // S3: the app asks for a direct road; answered (sealed, over the relay) when this master has one.
                    Ok(Some(line)) if line == crate::direct::ASK.as_bytes() => {
                        let out = live.out.clone();
                        let account = live.pairing.starts_with(ACCOUNT);
                        drop(i);
                        // PLAN-ACCOUNT-DEVICES 7: an account device opening a session waits for this answer, so it
                        // is told at once when there is no road (an empty offer); a paired app is answered as before.
                        let offer = self
                            .direct_offer()
                            .filter(|_| !self.account_direct_off(account));
                        let offer = offer.or_else(|| {
                            account.then(|| crate::direct::Offer {
                                port: 0,
                                addrs: Vec::new(),
                            })
                        });
                        if let Some(offer) = offer {
                            let text = serde_json::to_string(&offer).unwrap_or_default();
                            let _ = out.lock().unwrap_or_else(|e| e.into_inner()).write_all(
                                format!(
                                    "{}{text}
",
                                    crate::direct::OFFER
                                )
                                .as_bytes(),
                            );
                        }
                    }
                    // S4: the app unpacks long lines; it is told this master does too, and answers go packed.
                    Ok(Some(line)) if line == PACK_PROBE.as_bytes() => {
                        live.route
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .packing
                            .store(true, Ordering::SeqCst);
                        let out = live.out.clone();
                        drop(i);
                        let _ = out.lock().unwrap_or_else(|e| e.into_inner()).write_all(
                            format!(
                                "{PACK_PROBE}
"
                            )
                            .as_bytes(),
                        );
                    }
                    // PLAN-ACCOUNT-DEVICES 1: the app joins this new relay session to the one its direct link carried on.
                    Ok(Some(line)) if line.starts_with(RESUME.as_bytes()) => {
                        let said = std::str::from_utf8(&line[RESUME.len()..]).unwrap_or("");
                        let mut said = said.split_whitespace();
                        let old = said.next().and_then(|t| t.parse::<u64>().ok());
                        // PLAN-MULTI-RELAY 4: the relay the old session was on, when it moves from another relay;
                        // PLAN-MULTI-RELAY 3: else the old id as the app knows it, on the same relay's link.
                        let from = said.next().map(String::from);
                        // PLAN-MULTI-RELAY 6: how many lines the app got on the old relay (older apps: none said).
                        let got = said.next().and_then(|t| t.parse::<u64>().ok());
                        let old = match (old, &from) {
                            (Some(old), Some(from)) => self.on_relay(&i, from, old),
                            (Some(old), None) => Some(links::on_link_of(session, old)),
                            _ => None,
                        };
                        let joined = old.and_then(|old| resume(&mut i, session, old, got));
                        drop(i);
                        if let Some((device, _)) = joined {
                            self.note(&match from {
                                Some(_) => format!("{device}: the session moved to another relay"),
                                None => format!(
                                    "{device}: a new relay session joined the session its direct link carried on"
                                ),
                            });
                        }
                    }
                    // PLAN-MULTI-RELAY 5: the app asks what this device measured about its relays (both sides count).
                    Ok(Some(line)) if line == RELAYS.as_bytes() => {
                        let out = live.out.clone();
                        drop(i);
                        let _ = out
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .write_all(format!("{}\n", self.relays_line()).as_bytes());
                    }
                    // PLAN-MULTI-RELAY 5: a session opened beside another and not kept: it ends quietly.
                    Ok(Some(line)) if line == SPARE.as_bytes() => {
                        if let Some(l) = i.sessions.remove(&session) {
                            let device = l.end();
                            links::unlog_connected(&mut i, &device);
                        }
                    }
                    // PLAN-MULTI-RELAY 4: the app closed the session on purpose: it ends now (no waiting for a move).
                    Ok(Some(line)) if line == BYE.as_bytes() => {
                        if let Some(l) = i.sessions.remove(&session) {
                            let device = l.end();
                            drop(i);
                            self.log(&device, "disconnected");
                        }
                    }
                    // A part of a long line: the rest is still coming.
                    Ok(None) => {}
                    Ok(Some(mut line)) => {
                        // PLAN-MULTI-RELAY 4: a call sent again after the session moved runs once; its answer, when
                        // it came already, is sent again instead.
                        if let Some(again) = live
                            .calls
                            .as_ref()
                            .and_then(|c| links::Calls::came(c, &line))
                        {
                            let out = live.out.clone();
                            drop(i);
                            if let Some(mut answer) = again {
                                answer.push(b'\n');
                                let _ = out
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .write_all(&answer);
                            }
                            return Ok(());
                        }
                        let device = live.device.clone();
                        let input = live.input.clone();
                        drop(i);
                        self.log_command(&device, &line);
                        line.push(b'\n');
                        let _ = input.send(line);
                    }
                    Err(_) => {
                        // A message that does not open: end the session.
                        if let Some(l) = i.sessions.remove(&session) {
                            l.end();
                        }
                        let _ = tx.send(Msg::Close { session });
                    }
                }
            }
            Msg::PushGone { tokens } => {
                let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let mut changed = false;
                for d in i.config.devices.iter_mut() {
                    if !d.push.is_empty() && tokens.contains(&d.push) {
                        d.push.clear();
                        changed = true;
                    }
                }
                let before = i.config.account_push.len();
                i.config.account_push.retain(|_, t| !tokens.contains(t));
                changed |= i.config.account_push.len() != before;
                if changed {
                    let c = i.config.clone();
                    drop(i);
                    self.save(&c);
                }
            }
            Msg::Close { session } => {
                let ended = relay_forgot(
                    &mut self.inner.lock().unwrap_or_else(|e| e.into_inner()),
                    |id| id == session,
                );
                for device in ended {
                    self.log(&device, "disconnected");
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Opens a session the relay asked for: `who` is the device's name and pairing, `key` the key its direct link
    /// uses, `crypto` its sealing; `mine` is this side's random value (sent in the Accept) and `proof` what an account
    /// device must prove first (this side's own proof line, sent right after the Accept, and the wait for the other's).
    #[allow(clippy::too_many_arguments)]
    fn start_session(
        &self,
        session: u64,
        who: (&str, &str),
        key: [u8; 32],
        crypto: Session,
        (mine, proof): (&[u8], Option<(Proof, String)>),
        tx: &Sender<Msg>,
        master: &Arc<crate::master::Master>,
    ) {
        let route = RelayRoute {
            session,
            crypto: Arc::new(Mutex::new(crypto)),
            outbox: tx.clone(),
            packing: Arc::new(AtomicBool::new(false)),
            up: true,
            // PLAN-MULTI-RELAY 4: an account session's lines wait while it moves to another relay.
            holds: who.1.starts_with(ACCOUNT),
            held: Vec::new(),
            held_bytes: 0,
            sent: Default::default(),
        };
        let (proof, first) = match proof {
            Some((p, line)) => (Some(p), Some(line)),
            None => (None, None),
        };
        let out = self.add_session(session, who, key, route, proof, master);
        let _ = tx.send(Msg::Accept {
            session,
            nonce: b64(mine),
            direct: None,
        });
        if let Some(line) = first {
            let _ = out
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .write_all(format!("{line}\n").as_bytes());
        }
    }

    /// Keeps a new live session (over `route`, and over its direct link once one is up) and serves its commands on a
    /// thread of its own. Answers where its answers are written.
    fn add_session(
        &self,
        session: u64,
        (name, pairing): (&str, &str),
        key: [u8; 32],
        route: RelayRoute,
        proof: Option<Proof>,
        master: &Arc<crate::master::Master>,
    ) -> Arc<Mutex<Box<dyn Write + Send>>> {
        let (input, rx) = channel::<Vec<u8>>();
        let route = Arc::new(Mutex::new(route));
        let direct = crate::direct::Slot::default();
        let calls = pairing
            .starts_with(ACCOUNT)
            .then(|| Arc::new(Mutex::new(links::Calls::default())));
        let out: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(Box::new(SealingWriter {
                route: route.clone(),
                pending: Vec::new(),
                direct: direct.clone(),
                calls: calls.clone(),
            })));
        let before = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .insert(
                session,
                LiveSession {
                    device: name.to_string(),
                    since: now_secs(),
                    input,
                    route,
                    joiner: Joiner::default(),
                    out: out.clone(),
                    pairing: pairing.to_string(),
                    key,
                    direct,
                    proof,
                    parked: None,
                    calls,
                },
            );
        // A session the relay forgot, carried on by its direct link, under an id the relay now gives again.
        if let Some(old) = before {
            old.end();
        }
        self.log(name, "connected");
        let master = master.clone();
        let pairing = pairing.to_string();
        let peer = match pairing.strip_prefix(ACCOUNT) {
            Some(key) => crate::master::Peer::Account(key.to_string()),
            None => crate::master::Peer::Paired(pairing.clone(), self.me.clone()),
        };
        let relay = self.me.clone();
        let answers = out.clone();
        std::thread::spawn(move || {
            let reader = std::io::BufReader::new(ChannelReader {
                rx,
                buf: Vec::new(),
                pos: 0,
                on_push: Box::new(move |token| {
                    if let Some(r) = relay.upgrade() {
                        r.set_push(&pairing, token);
                    }
                }),
            });
            crate::master::handle_connection_as(master, reader, answers, false, peer);
        });
        out
    }

    /// PLAN-ACCOUNT-DEVICES 6: a device of this account asks for a session (`peer` its signing key, `asked` the key it
    /// asked the relay for). Refused unless this device is signed in, was the one asked for, and trusts `peer` as a
    /// device on the account's list; the session is sealed with the two devices' sealing keys, and nothing passes
    /// until `peer` proved its signing key.
    fn account_connect(
        &self,
        peer: &str,
        asked: &str,
        nonce: &str,
        session: u64,
        tx: &Sender<Msg>,
        master: &Arc<crate::master::Master>,
    ) -> Result<(), String> {
        let reject = |reason: &str| {
            let _ = tx.send(Msg::Reject {
                session,
                reason: reason.into(),
            });
            Ok(())
        };
        let Some(keys) = self.device_keys() else {
            return reject("That computer is not signed in to a Jagnar account.");
        };
        let me = keys.public().sign_key;
        if !asked.is_empty() && asked != me {
            return reject("That computer is another device now.");
        }
        let trust = crate::device_trust::Trust::read(self.dir());
        let Some(known) = trust.peer(peer).cloned() else {
            self.note("refused a device that is not an approved device of this account");
            return reject("This device is not an approved device of that computer's account.");
        };
        let Ok(key) = keys.link_key(&known.seal, LINK_CONTEXT) else {
            return reject("This device's sealing key cannot be used.");
        };
        let Ok(theirs) = unb64(nonce) else {
            return reject("Bad message.");
        };
        let mine = random_bytes::<16>()?;
        let mn = b64(&mine);
        let crypto = Session::new(&key, &theirs, &mine, true)?;
        let sig = keys.sign(proof_message("master", nonce, &mn, &me, peer).as_bytes());
        let name = if known.name.is_empty() {
            "A device of this account".to_string()
        } else {
            known.name.clone()
        };
        let wait = Proof {
            peer: peer.to_string(),
            me,
            hn: nonce.to_string(),
            mn,
        };
        self.start_session(
            session,
            (&name, &format!("{ACCOUNT}{peer}")),
            key,
            crypto,
            (&mine, Some((wait, format!("{PROOF}{sig}")))),
            tx,
            master,
        );
        Ok(())
    }

    /// Makes a pairing code (good for 10 minutes, one try).
    pub fn pair_start(&self) -> Result<String, String> {
        let code = Code::new()?;
        let shown = code.shown();
        let slot = code.slot.clone();
        {
            let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !i.config.enabled || !i.connected {
                return Err(
                    "Turn on remote access and wait until this computer is connected to the relay."
                        .into(),
                );
            }
            i.pending = Some(Pending {
                code,
                until: Instant::now() + Duration::from_secs(600),
                joined: None,
            });
        }
        self.send(Msg::PairOpen { slot })?;
        Ok(shown)
    }

    fn send(&self, m: Msg) -> Result<(), String> {
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .ok_or("Not connected to the relay.")?
            .send(m)
            .map_err(|_| "Not connected to the relay.".into())
    }

    /// Mobile step 11: the paired phone `pairing` gave its push token (empty: no more pushes). A token moves: no
    /// other pairing keeps the same one (the phone paired anew).
    pub fn set_push(&self, pairing: &str, token: &str) {
        let Some(token) = push_token(token) else {
            return;
        };
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        // PLAN-ACCOUNT-DEVICES 8: a phone on an account link (it proved its key before any line passed) is kept by
        // its signing key.
        let account = pairing.strip_prefix(ACCOUNT).filter(|k| !k.is_empty());
        if !token.is_empty() {
            let before = i.config.account_push.len();
            i.config
                .account_push
                .retain(|k, t| *t != token || Some(k.as_str()) == account);
            changed |= i.config.account_push.len() != before;
        }
        if let Some(key) = account {
            let had = i.config.account_push.get(key).cloned().unwrap_or_default();
            if had != token {
                if token.is_empty() {
                    i.config.account_push.remove(key);
                } else {
                    i.config.account_push.insert(key.to_string(), token.clone());
                }
                changed = true;
            }
        }
        for d in i.config.devices.iter_mut() {
            let want = if d.pairing == pairing {
                token.clone()
            } else if !token.is_empty() && d.push == token {
                String::new()
            } else {
                continue;
            };
            if d.push != want {
                d.push = want;
                changed = true;
            }
        }
        if changed {
            let c = i.config.clone();
            drop(i);
            self.save(&c);
            self.note("a paired phone's push setting changed");
        }
    }

    /// Mobile step 11: wakes the paired phones that gave a push token about Inbox item `item` (through the relay,
    /// which sends a push with no text). Answers how many phones were asked for; 0 when none gave a token or this
    /// computer is not connected to the relay.
    pub fn push(&self, item: &str) -> usize {
        let trust = crate::device_trust::Trust::read(self.dir());
        let tokens: Vec<String> = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !i.connected {
                return 0;
            }
            // PLAN-ACCOUNT-DEVICES 15: paired phones only while remote access is on.
            let mut t: Vec<String> = i
                .config
                .devices
                .iter()
                .filter(|d| i.config.enabled && !d.push.is_empty())
                .map(|d| d.push.clone())
                .collect();
            // Account phones only while they are approved devices on the account's list.
            for (key, token) in &i.config.account_push {
                if trust.peer(key).is_some() && !t.contains(token) {
                    t.push(token.clone());
                }
            }
            t
        };
        let n = tokens.len();
        if n == 0
            || self
                .send(Msg::Push {
                    tokens,
                    item: item.to_string(),
                })
                .is_err()
        {
            return 0;
        }
        n
    }

    /// The push tokens kept (tests).
    #[cfg(test)]
    fn push_tokens(&self) -> Vec<(String, String)> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.config
            .devices
            .iter()
            .map(|d| (d.pairing.clone(), d.push.clone()))
            .collect()
    }

    /// The account phones' push tokens kept (tests).
    #[cfg(test)]
    fn account_push_tokens(&self) -> Vec<(String, String)> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.config
            .account_push
            .iter()
            .map(|(k, t)| (k.clone(), t.clone()))
            .collect()
    }

    /// Removes a paired device (a lost phone): it can never open a session again, and the sessions it has open now
    /// end at once, over the relay and on a direct link alike.
    pub fn remove_device(&self, pairing: &str) {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.config.devices.retain(|d| d.pairing != pairing);
        let c = i.config.clone();
        let open: Vec<u64> = i
            .sessions
            .iter()
            .filter(|(_, l)| l.pairing == pairing)
            .map(|(s, _)| *s)
            .collect();
        let ended: Vec<(u64, String)> = open
            .into_iter()
            .filter_map(|s| i.sessions.remove(&s).map(|l| (s, l.end())))
            .collect();
        drop(i);
        self.save(&c);
        for (s, device) in ended {
            let _ = self.send(Msg::Close { session: s });
            self.log(&device, "removed from this computer");
        }
    }

    /// PLAN-ACCOUNT-DEVICES 9: one of your devices linked with this computer by the account's device keys and asked
    /// it to forget the pairing it had: removed like `remove_device` (its open sessions end). Answers whether it was
    /// still paired.
    pub fn forget_pairing(&self, pairing: &str) -> bool {
        let name = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            i.config
                .devices
                .iter()
                .find(|d| d.pairing == pairing)
                .map(|d| d.name.clone())
        };
        let Some(name) = name else { return false };
        self.remove_device(pairing);
        self.log(
            &name,
            "is one of your devices on the Jagnar account now, so its pairing was removed",
        );
        true
    }

    /// PLAN-ACCOUNT-DEVICES 10: the projects a paired computer may reach: None for every project, else their ids (none
    /// at all once it is no longer paired).
    pub fn device_projects(&self, pairing: &str) -> Option<Vec<String>> {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match i.config.devices.iter().find(|d| d.pairing == pairing) {
            Some(d) => d.projects.clone(),
            None => Some(Vec::new()),
        }
    }

    /// PLAN-ACCOUNT-DEVICES 10: limits a paired computer to the projects `projects` (None: every project again). It
    /// holds at once: a new limit ends its open sessions, with the terminals and streams opened before it (they would
    /// go on past the limit); the computer connects again by itself, limited.
    pub fn limit_device(&self, pairing: &str, projects: Option<Vec<String>>) -> Result<(), String> {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let d = i
            .config
            .devices
            .iter_mut()
            .find(|d| d.pairing == pairing)
            .ok_or("That device is not paired any more.")?;
        let limited = projects.is_some() && d.projects != projects;
        d.projects = projects;
        let (name, c) = (d.name.clone(), i.config.clone());
        drop(i);
        self.save(&c);
        self.log(&name, "its projects were changed");
        if limited {
            self.stop_where(|l| l.pairing == pairing, "disconnected for its new limit");
        }
        Ok(())
    }

    /// Whether a paired device carries an account id (only then is the account's removed list worth asking for).
    pub fn has_account_devices(&self) -> bool {
        let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        i.config.devices.iter().any(|d| !d.machine.is_empty())
    }

    /// Removes the devices the Jagnar account marked lost: `removed` holds (account id, when it was removed there) as
    /// the site lists them. Only a pairing made before that time goes (one made after is the owner pairing anew), and
    /// its open sessions end at once like `remove_device`. Gives the names of the devices removed.
    pub fn remove_lost(&self, removed: &[(String, i64)]) -> Vec<String> {
        let gone: Vec<(String, String)> = {
            let i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            i.config
                .devices
                .iter()
                .filter(|d| {
                    !d.machine.is_empty()
                        && removed
                            .iter()
                            .any(|(m, at)| *m == d.machine && d.added <= *at)
                })
                .map(|d| (d.pairing.clone(), d.name.clone()))
                .collect()
        };
        for (pairing, name) in &gone {
            self.remove_device(pairing);
            self.log(name, "removed from the Jagnar account, so removed here too");
        }
        gone.into_iter().map(|(_, n)| n).collect()
    }

    /// Gives a paired device the name the owner picked (a phone pairs as its model; "Kitchen phone" may read better).
    /// Sessions open from now on show the new name.
    pub fn rename_device(&self, pairing: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A device needs a name.".into());
        }
        if name.chars().count() > 60 {
            return Err("That name is too long (60 letters at most).".into());
        }
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let d = i
            .config
            .devices
            .iter_mut()
            .find(|d| d.pairing == pairing)
            .ok_or("That device is not paired any more.")?;
        d.name = name.to_string();
        let c = i.config.clone();
        drop(i);
        self.save(&c);
        Ok(())
    }

    /// Ends every remote session now (the "Stop" button).
    pub fn stop_sessions(&self) {
        self.stop_where(|_| true, "stopped from this computer");
    }

    /// PLAN-ACCOUNT-DEVICES 15: remote access turned off: the sessions of paired computers and phones end; your own
    /// devices' (account links) stay.
    fn stop_paired_sessions(&self) {
        self.stop_where(
            |l| !l.pairing.starts_with(ACCOUNT),
            "remote access turned off",
        );
    }

    fn stop_where(&self, which: impl Fn(&LiveSession) -> bool, why: &str) {
        let ended: Vec<(u64, String)> = {
            let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let ids: Vec<u64> = i
                .sessions
                .iter()
                .filter(|(_, l)| which(l))
                .map(|(s, _)| *s)
                .collect();
            ids.into_iter()
                .filter_map(|s| i.sessions.remove(&s).map(|l| (s, l.end())))
                .collect()
        };
        for (s, device) in ended {
            let _ = self.send(Msg::Close { session: s });
            self.log(&device, why);
        }
    }
}

#[cfg(not(phone_core))]
/// Commands that come in all the time and are not worth a line in the activity log.
const QUIET: [&str; 6] = [
    "hello",
    "git_status",
    "files_list_dir",
    "agent_sessions",
    "term_resize",
    "browser_agent_view",
];

/// PLAN-MULTI-RELAY 3: the account side on several relays at once.
#[cfg(not(phone_core))]
#[path = "relay_links.rs"]
mod links;
#[cfg(not(phone_core))]
pub use links::CALL_LATE;

/// The tests run the master end too (phone_core: the phone's core compiles this file without the master).
#[cfg(all(test, not(phone_core)))]
mod tests {
    use super::*;

    /// The QR code's pairing link: the code alone on Jagnar's relay, the relay written in otherwise; a phone reads
    /// back the same relay and code, and also takes the code typed alone.
    #[test]
    fn a_pairing_link_reads_back_as_the_relay_and_code() {
        let code = Code::new().unwrap().shown();
        let plain = pair_link(DEFAULT_RELAY, &code);
        assert_eq!(plain, format!("jagnar://pair?code={code}"));
        assert_eq!(pair_link("", &code), plain);
        assert_eq!(
            read_pair_link(&plain).unwrap(),
            (DEFAULT_RELAY.to_string(), code.clone())
        );

        let own = format!("wss://relay.example.org:8443/x#pin={}", "a".repeat(43));
        let own = own.as_str();
        let link = pair_link(own, &code);
        let query = link.split_once('?').unwrap().1;
        assert!(!query.contains(':') && !query.contains('#'), "{link}");
        let (relay, back) = read_pair_link(&link).unwrap();
        assert_eq!(
            (relay.as_str(), back.as_str()),
            (check_relay_url(own).unwrap().as_str(), code.as_str())
        );

        let typed = code.to_lowercase().replace('-', " ");
        assert_eq!(
            read_pair_link(&format!("  {typed} ")).unwrap(),
            (DEFAULT_RELAY.to_string(), code.clone())
        );
        // A keyboard that capitalises what is typed or pasted (as a phone's code field may) still gives the link.
        let shouted = link
            .replacen("jagnar://pair", "Jagnar://PAIR", 1)
            .replacen("code=", "CODE=", 1);
        assert_eq!(
            read_pair_link(&shouted).unwrap(),
            (relay.clone(), code.clone())
        );
        assert!(read_pair_link("https://example.com/?code=x").is_err());
        assert!(read_pair_link("jagnar://pair?relay=wss%3A%2F%2Fa.b").is_err());
        assert!(read_pair_link("jagnar://pair?code=K7QF").is_err());
        assert!(read_pair_link(&format!("jagnar://pair?code={code}&relay=%E2%82")).is_err());
        assert!(read_pair_link(&format!("jagnar://pair?code={code}&relay=%zz%")).is_err());
    }

    #[test]
    fn a_link_notices_that_this_computer_changed_network() {
        use std::net::IpAddr;
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        // The way to a relay on this computer is this computer.
        assert_eq!(
            route_to("127.0.0.1:9".parse().unwrap()),
            Some(ip("127.0.0.1"))
        );
        assert!(!moved(ip("192.168.0.230"), Some(ip("192.168.0.230"))));
        // Home Wi-Fi to a phone's hotspot, and no network at all.
        assert!(moved(ip("192.168.0.230"), Some(ip("10.12.4.7"))));
        assert!(moved(ip("192.168.0.230"), None));
        // A new temporary IPv6 address on the same network is not a move; another network is.
        assert!(!moved(ip("2001:db8:1:2::a"), Some(ip("2001:db8:1:2::b"))));
        assert!(moved(ip("2001:db8:1:2::a"), Some(ip("2001:db8:9:9::a"))));
    }

    #[test]
    fn names_are_kept_clean_and_short() {
        assert_eq!(clean_name("  Home PC  "), "Home PC");
        assert_eq!(clean_name("Ho\u{200B}me\u{0007} PC"), "Home PC");
        assert_eq!(clean_name("\u{202E}"), "");
        // A computer whose remote access has no name is paired under its own name.
        assert_eq!(card_name(" Home PC "), "Home PC");
        #[cfg(not(phone_core))]
        {
            assert!(!card_name("").is_empty());
            assert_eq!(card_name(""), clean_name(&crate::master::hostname()));
        }
        assert_eq!(clean_name(&"x".repeat(60)).chars().count(), NAME_MAX);
        assert_eq!(clean_name("Büro-Rechner"), "Büro-Rechner");
    }

    #[test]
    fn relay_addresses_must_be_wss_or_this_computer() {
        assert!(check_relay_url("wss://relay.jagnar.com").is_ok());
        // 24rl A1: nothing typed is Jagnar's relay.
        assert_eq!(check_relay_url("").as_deref(), Ok(DEFAULT_RELAY));
        assert_eq!(check_relay_url("  ").as_deref(), Ok(DEFAULT_RELAY));
        assert!(check_relay_url("ws://127.0.0.1:47300").is_ok());
        assert!(check_relay_url("ws://relay.example.com").is_err());
        // Relay kit K2: a pinned address (IP, no domain); a broken pin or a pin on ws:// is refused.
        let pin = "x".repeat(43);
        assert!(check_relay_url(&format!("wss://203.0.113.5:47443#pin={pin}")).is_ok());
        assert!(check_relay_url(&format!("wss://[2001:db8::5]:47443#pin={pin}")).is_ok());
        assert!(check_relay_url("wss://203.0.113.5:47443#pin=short").is_err());
        assert!(check_relay_url("wss://203.0.113.5:47443#other").is_err());
        assert!(check_relay_url(&format!("ws://127.0.0.1:47443#pin={pin}")).is_err());
        assert_eq!(
            host_of(&format!("wss://203.0.113.5:47443#pin={pin}")),
            "203.0.113.5"
        );
        assert!(check_relay_url("https://relay.example.com").is_err());
    }

    /// A relay, a master and a handler on this computer: pairing, a session with real commands, the activity log,
    /// a wrong code, an unknown pairing, and stopping.
    #[test]
    fn pairs_and_works_end_to_end_through_a_relay() {
        let relay = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("cart.js"), "export const total = 1;\n").unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay: {:?}",
                rm.status()
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        // A wrong code does not pair (and uses up the slot).
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let wrong = format!(
            "{}{}",
            &code[..code.len() - 1],
            if code.ends_with('2') { "3" } else { "2" }
        );
        assert!(pair(&relay, &wrong, "Laptop", "").is_err());
        assert!(rm.status().devices.is_empty());

        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        assert_eq!(paired.master_name, "Home PC");
        assert_eq!(rm.status().devices.len(), 1);

        // A session: the same commands as over SSH, sealed end to end.
        let mut c = open_session(&paired).unwrap();
        c.send_line(&serde_json::json!({"id": 1, "cmd": "projects_add", "args": {"path": project.path().to_string_lossy()}}).to_string())
            .unwrap();
        let mut answer = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while answer.is_none() && Instant::now() < deadline {
            answer = c.poll_line().unwrap();
        }
        let v: serde_json::Value = serde_json::from_str(&answer.unwrap()).unwrap();
        assert_eq!(v["id"], 1);
        assert!(v["ok"]["id"].is_string(), "{v}");
        assert_eq!(rm.status().sessions.len(), 1);
        assert!(
            rm.activity()
                .iter()
                .any(|a| a.device == "Laptop" && a.what == "projects_add")
        );

        // A pairing the master does not know is refused.
        let mut stranger = paired.clone();
        stranger.pairing = "unknown".into();
        assert!(open_session(&stranger).is_err());

        // Stop ends the session for the handler.
        rm.stop_sessions();
        let deadline = Instant::now() + Duration::from_secs(10);
        let ended = loop {
            match c.poll_line() {
                Err(_) => break true,
                Ok(_) if Instant::now() > deadline => break false,
                Ok(_) => {}
            }
        };
        assert!(ended);
        assert!(rm.status().sessions.is_empty());

        // Renaming the device: the list shows the new name; an empty name or a removed device is refused.
        rm.rename_device(&paired.pairing, "  Owner's phone ")
            .unwrap();
        assert!(
            rm.status()
                .devices
                .iter()
                .any(|d| d.0 == paired.pairing && d.1 == "Owner's phone")
        );
        assert!(rm.rename_device(&paired.pairing, " ").is_err());
        assert!(rm.rename_device(&paired.pairing, &"x".repeat(61)).is_err());

        // A new limit ends the open session (what it opened before must not go on past the limit); the device connects
        // again, limited. Every project again ends nothing.
        let connected = |want: usize| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while rm.status().sessions.len() != want && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(rm.status().sessions.len(), want);
        };
        let mut before = open_session(&paired).unwrap();
        connected(1);
        rm.limit_device(&paired.pairing, Some(vec!["p-shared".into()]))
            .unwrap();
        connected(0);
        let deadline = Instant::now() + Duration::from_secs(10);
        while before.poll_line().is_ok() {
            assert!(
                Instant::now() < deadline,
                "the session outlived its new limit"
            );
        }
        let _limited = open_session(&paired).unwrap();
        connected(1);
        assert_eq!(
            rm.device_projects(&paired.pairing),
            Some(vec!["p-shared".to_string()])
        );
        rm.limit_device(&paired.pairing, None).unwrap();
        assert_eq!(rm.status().sessions.len(), 1);

        // Removing the device: it can no longer connect.
        rm.remove_device(&paired.pairing);
        assert!(open_session(&paired).is_err());
        assert!(rm.rename_device(&paired.pairing, "Gone").is_err());
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// Mobile step 11: a phone gives its push token on its session; the master keeps it with that pairing (in
    /// relay.json), a push asks the relay to wake it, the relay's sender gets only the token, the master's id and the
    /// item, and a token Firebase calls gone is forgotten. The token line never reaches the master's commands, a token
    /// that is not one is ignored, and an empty one turns the phone's pushes off.
    #[test]
    fn a_phones_push_token_is_kept_with_its_pairing_and_a_push_wakes_it_through_the_relay() {
        type Sent = Arc<Mutex<Vec<(String, String, String)>>>;
        struct Fake(Sent);
        impl crate::fcm::Pusher for Fake {
            fn send(&mut self, token: &str, master: &str, item: &str) -> crate::fcm::Sent {
                self.0
                    .lock()
                    .unwrap()
                    .push((token.into(), master.into(), item.into()));
                if token == "gone-token" {
                    crate::fcm::Sent::Gone
                } else {
                    crate::fcm::Sent::Ok
                }
            }
        }
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_server::PING_EVERY,
            crate::relay_server::SILENT,
        )
        .unwrap();
        let sent: Sent = Arc::default();
        server.set_pusher(Box::new(Fake(sent.clone())));
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let until = |what: &str, mut ok: Box<dyn FnMut() -> bool + '_>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ok() {
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(30));
            }
        };
        until("connected", Box::new(|| rm.status().connected));
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Phone", "").unwrap();
        assert_eq!(rm.push("item-0"), 0, "no token yet: nobody to wake");

        let mut c = open_session(&paired).unwrap();
        c.send_line(&format!("{PUSH_LINE}tok-1:AbC_d.e")).unwrap();
        c.send_line(r#"{"id":1,"cmd":"projects_list","args":{}}"#)
            .unwrap();
        let mut answer = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while answer.is_none() && Instant::now() < deadline {
            answer = c.poll_line().unwrap();
        }
        // The first answer is the command's: the token line was taken out before the master's commands.
        let v: serde_json::Value = serde_json::from_str(&answer.unwrap()).unwrap();
        assert_eq!(v["id"], 1, "{v}");
        let mine = |t: &str| vec![(paired.pairing.clone(), t.to_string())];
        assert_eq!(rm.push_tokens(), mine("tok-1:AbC_d.e"));
        let kept = std::fs::read_to_string(data.path().join("relay.json")).unwrap();
        assert!(kept.contains("tok-1:AbC_d.e"));

        assert_eq!(rm.push("item-7"), 1);
        until(
            "the relay sent the push",
            Box::new(|| !sent.lock().unwrap().is_empty()),
        );
        assert_eq!(
            sent.lock().unwrap()[0],
            (
                "tok-1:AbC_d.e".to_string(),
                paired.master_id.clone(),
                "item-7".to_string()
            )
        );

        // Not a token: ignored, the kept one stays.
        c.send_line(&format!("{PUSH_LINE}bad token<script>"))
            .unwrap();
        // A token Firebase no longer knows is forgotten after the push.
        c.send_line(&format!("{PUSH_LINE}gone-token")).unwrap();
        until(
            "the new token kept",
            Box::new(|| rm.push_tokens() == mine("gone-token")),
        );
        assert_eq!(rm.push("item-8"), 1);
        until(
            "the gone token forgotten",
            Box::new(|| rm.push_tokens() == mine("")),
        );
        assert_eq!(rm.push("item-9"), 0);

        // An empty token line turns pushes off.
        c.send_line(&format!("{PUSH_LINE}tok-2")).unwrap();
        until("tok-2 kept", Box::new(|| rm.push_tokens() == mine("tok-2")));
        c.send_line(&format!("{PUSH_LINE} ")).unwrap();
        until("pushes off", Box::new(|| rm.push_tokens() == mine("")));
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// ra1: turning off or changing the relay is not "connected" until a new link is welcomed (before, the old
    /// link's flag stayed, so Pair was offered on a link that was gone, and a turned-off computer read connected).
    #[test]
    fn connected_waits_for_the_new_link_after_a_change() {
        let relay = crate::relay_server::start_local().unwrap();
        let relay2 = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        let wait_connected = |rm: &Arc<RelayMaster>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !rm.status().connected {
                assert!(
                    Instant::now() < deadline,
                    "not connected: {:?}",
                    rm.status()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        wait_connected(&rm);
        rm.configure(&relay, "Home PC", false, master.clone())
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!rm.status().connected, "turned off reads connected");
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        wait_connected(&rm);
        rm.configure(&relay2, "Home PC", true, master.clone())
            .unwrap();
        assert!(
            !rm.status().connected,
            "a changed relay read connected before its welcome"
        );
        wait_connected(&rm);
        rm.configure(&relay2, "Home PC", false, master).unwrap();
    }

    /// 24rl F3: what a capped relay says about today's use shows in the master's status; a change of relay forgets it.
    #[test]
    fn the_relays_daily_use_shows_in_the_status() {
        let (relay, _) = crate::relay_server::start_local_capped(1 << 20, 256 << 10).unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "not connected: {:?}",
                rm.status()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(rm.status().usage, None);
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        let mut c = open_session(&paired).unwrap();
        c.send_line(&serde_json::json!({"id": 1, "cmd": "projects_list", "args": {}}).to_string())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let usage = loop {
            let _ = c.poll_line();
            if let Some(u) = rm.status().usage {
                break u;
            }
            assert!(Instant::now() < deadline, "no use told");
        };
        assert_eq!(usage.cap, 1 << 20);
        assert!(usage.used > 0);
        assert_eq!(usage.slowed_until, 0);
        rm.configure(&relay, "Home PC", false, master).unwrap();
        assert_eq!(rm.status().usage, None);
    }

    /// rl1: a handler whose link died quietly (it reads nothing, so it answers no ping) is dropped by the relay, and
    /// the master forgets its session (the "Used from" ribbon goes); a link that keeps reading stays.
    #[test]
    fn a_handler_that_went_quiet_is_forgotten_and_a_live_one_stays() {
        let relay = crate::relay_server::start_local_timed(
            Duration::from_millis(100),
            Duration::from_millis(800),
        )
        .unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();

        let mut live = open_session(&paired).unwrap();
        let quiet = open_session(&paired).unwrap();
        assert_eq!(rm.status().sessions.len(), 2);
        // The live one keeps reading (and so answers pings) for well past the silence limit.
        let until = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < until {
            assert!(live.poll_line().is_ok(), "the live session was dropped");
        }
        let sessions = rm.status().sessions;
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        drop(quiet);
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// rl1: the master's own link to the relay dropped (the relay restarted, its network went): the sessions went
    /// with it, so the master ends them too instead of listing them for ever; it connects again afterwards.
    #[test]
    fn a_master_that_lost_the_relay_forgets_its_sessions() {
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_server::PING_EVERY,
            crate::relay_server::SILENT,
        )
        .unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let wait_for = |what: &str, ok: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ok() {
                assert!(Instant::now() < deadline, "{what}: {:?}", rm.status());
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait_for("connected", &|| rm.status().connected);
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        let _session = open_session(&paired).unwrap();
        assert_eq!(rm.status().sessions.len(), 1);

        server.cut_masters(true);
        wait_for("sessions forgotten", &|| rm.status().sessions.is_empty());
        server.cut_masters(false);
        wait_for("connected again", &|| rm.status().connected);
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// rl2: each drop of a working link is followed by a quick try again; before, the waits of earlier drops added up
    /// (1, 2, 4, 8 ... 60 s) and never went back down, so after a few drops every one cost a minute offline.
    #[test]
    fn a_working_link_that_drops_is_tried_again_soon_every_time() {
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_server::PING_EVERY,
            crate::relay_server::SILENT,
        )
        .unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let wait_for = |what: &str, ok: &dyn Fn() -> bool, limit: Duration| {
            let deadline = Instant::now() + limit;
            while !ok() {
                assert!(Instant::now() < deadline, "{what}: {:?}", rm.status());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for(
            "connected",
            &|| rm.status().connected,
            Duration::from_secs(10),
        );
        for drop_no in 1..=4 {
            server.cut_masters(true);
            wait_for(
                "dropped",
                &|| !rm.status().connected,
                Duration::from_secs(10),
            );
            server.cut_masters(false);
            let back = Instant::now();
            wait_for(
                "connected again",
                &|| rm.status().connected,
                Duration::from_secs(20),
            );
            assert!(
                back.elapsed() < Duration::from_secs(3),
                "drop {drop_no}: back only after {:?}",
                back.elapsed()
            );
        }
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// rl1: an older Jagnar (0.1.32 and before) never pings, it only keeps reading; the relay's pings are answered by
    /// its WebSocket on reading, so the new relay keeps it connected.
    #[test]
    fn an_older_client_that_only_reads_stays_connected() {
        let relay = crate::relay_server::start_local_timed(
            Duration::from_millis(100),
            Duration::from_millis(600),
        )
        .unwrap();
        let (mut ws, _) = tungstenite::connect(relay.as_str()).unwrap();
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        }
        let until = Instant::now() + Duration::from_millis(2000);
        while Instant::now() < until {
            // The read loop of the older Link: text or nothing, never a ping of its own.
            assert!(
                crate::relay_server::read(&mut ws).is_ok(),
                "the relay dropped a client that only reads"
            );
        }
    }

    /// Hotspot drive: a link that ended closes its connection even while a send handle to it is still held.
    #[test]
    fn an_ended_link_closes_its_connection_while_a_sender_is_held() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let other = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let start = Instant::now();
            loop {
                match ws.read() {
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        return None;
                    }
                    Err(_) => return Some(start.elapsed()),
                }
            }
        });
        let link = Link::connect(&format!("ws://127.0.0.1:{port}")).unwrap();
        let held = link.sender();
        std::thread::sleep(Duration::from_millis(200));
        drop(link);
        let ended = other.join().unwrap();
        assert!(
            ended.is_some_and(|t| t < Duration::from_secs(2)),
            "the connection stayed open with a sender held"
        );
        assert!(held.send(&Msg::Close { session: 1 }).is_err());
    }

    /// rl1: a relay that says nothing at all (not even a pong) counts as gone on the client's side too.
    /// Owner 2026-12-03: Home PC's link dropped with the home internet and never came back. The watchdog starts a new
    /// one when the link thread is quiet while remote access is on and nothing is connected; never while connected,
    /// never when remote access is off, never while it is still coming round.
    #[test]
    fn a_quiet_link_thread_with_nothing_connected_is_started_again() {
        let long = Some(STUCK_AFTER + Duration::from_secs(1));
        assert!(link_stuck(true, false, long));
        assert!(link_stuck(true, false, None));
        assert!(!link_stuck(true, true, long));
        assert!(!link_stuck(false, false, long));
        assert!(!link_stuck(true, false, Some(Duration::from_secs(30))));
    }

    #[test]
    fn link_changes_go_to_a_small_log_beside_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let rm = RelayMaster::open(dir.path());
        rm.note("connected");
        rm.note("link ended: read failed");
        let log = std::fs::read_to_string(dir.path().join("relay.log")).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with(" connected") && lines[1].ends_with(" link ended: read failed"));
    }

    #[test]
    fn a_relay_that_stopped_answering_ends_the_link() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let held = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let ws = tungstenite::accept(stream).unwrap();
            // Holds the connection open and never reads or writes again.
            std::thread::sleep(Duration::from_secs(3));
            drop(ws);
        });
        let mut link = Link::connect(&format!("ws://127.0.0.1:{port}"))
            .unwrap()
            .timed(Duration::from_millis(100), Duration::from_millis(500));
        let start = Instant::now();
        let e = loop {
            match link.poll() {
                Err(e) => break e,
                Ok(_) => assert!(start.elapsed() < Duration::from_secs(2), "no end noticed"),
            }
        };
        assert_eq!(e, "The relay stopped answering.");
        held.join().unwrap();
    }

    /// rl4: a line far over the relay's 4 MB message limit (a long chat's history) goes both ways in parts, and the
    /// link stays up. Before, the relay ended the master's whole link and every session with it.
    #[test]
    fn lines_over_the_relays_message_limit_go_in_parts_and_the_link_stays() {
        let relay = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        let mut c = open_session(&paired).unwrap();
        let ask = |c: &mut Conversation, id: u64, cmd: &str, args: serde_json::Value| {
            c.send_line(&serde_json::json!({"id": id, "cmd": cmd, "args": args}).to_string())
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                assert!(Instant::now() < deadline, "no answer to {cmd}");
                if let Some(line) = c.poll_line().unwrap() {
                    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
                    if v["id"] == id {
                        return v;
                    }
                }
            }
        };
        let added = ask(
            &mut c,
            1,
            "projects_add",
            serde_json::json!({"path": project.path().to_string_lossy()}),
        );
        let pid = added["ok"]["id"].as_str().unwrap().to_string();
        // 6 MB of text, a little different on every line (as a real chat is).
        let big: String = (0..120_000)
            .map(|i| format!("line {i:06} of a long chat history, kept whole\n"))
            .collect();
        assert!(big.len() > 5 << 20);
        let wrote = ask(
            &mut c,
            2,
            "files_write",
            serde_json::json!({"projectId": pid, "path": "big.txt", "text": big}),
        );
        assert!(
            wrote.get("ok").is_some(),
            "{}",
            &wrote.to_string()[..200.min(wrote.to_string().len())]
        );
        let read = ask(
            &mut c,
            3,
            "files_read",
            serde_json::json!({"projectId": pid, "path": "big.txt"}),
        );
        assert_eq!(read["ok"]["text"].as_str().unwrap(), big);
        // S4: the master answered the probe, so both sides packed this long text.
        assert!(c.packing.load(Ordering::SeqCst));
        // The same session still answers: nothing was cut.
        let again = ask(&mut c, 4, "projects_list", serde_json::json!({}));
        assert!(again.get("ok").is_some());
        assert!(rm.status().connected);
        assert_eq!(rm.status().sessions.len(), 1);
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// sl1: a call sent from another thread while the reader waits, and the master's answer, both go out at once.
    /// Before, each side held what it had to send until its 50 ms read wait ended (~50 ms a call on a local relay).
    #[test]
    fn calls_and_answers_go_out_at_once_while_the_reader_waits() {
        let relay = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        let mut c = open_session(&paired).unwrap();
        let (tx, rx) = channel::<u64>();
        let out = c.sender();
        let writer = std::thread::spawn(move || {
            for id in rx {
                out.send_line(
                    &serde_json::json!({"id": id, "cmd": "hello", "args": {}}).to_string(),
                )
                .unwrap();
            }
        });
        let mut times = Vec::new();
        for id in 1..=25u64 {
            let start = Instant::now();
            tx.send(id).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                assert!(Instant::now() < deadline, "no answer to call {id}");
                if let Some(line) = c.poll_line().unwrap() {
                    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
                    if v["id"] == id {
                        break;
                    }
                }
            }
            times.push(start.elapsed());
            // Lets the reader settle into its wait, as between a window's calls.
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(tx);
        writer.join().unwrap();
        times.sort();
        // The old wait held each call until the reader's 50 ms read ended: with the 20 ms pause above, never under
        // ~30 ms a call. A shared CI Mac is noisy (median 23 ms one run, 39 ms the next, 2026-12-10), but its fastest
        // quarter stays near 20 ms, so the check is on that quarter, not the median.
        let quick = times[times.len() / 4];
        assert!(
            quick < Duration::from_millis(30),
            "calls still wait: fastest quarter {quick:?}, all {times:?}"
        );
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// S4: long lines go packed and come back as they were; short ones, and ones packing would not shrink, go as
    /// they are; a broken packed line is refused, never read as text.
    #[test]
    fn long_lines_go_packed_and_come_back_whole() {
        let text: Vec<u8> = (0..4000)
            .flat_map(|i| {
                format!(
                    "{{\"line\":{i},\"text\":\"some chat text\"}}
"
                )
                .into_bytes()
            })
            .collect();
        let packed = pack(&text).expect("long text packs");
        assert_eq!(packed[0], PACKED);
        assert!(
            packed.len() * 3 < text.len(),
            "{} of {}",
            packed.len(),
            text.len()
        );
        assert_eq!(unpack(packed).unwrap(), text);
        assert!(pack(br#"{"id":1,"ok":true}"#).is_none());
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let noise: Vec<u8> = (0..40_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        assert!(pack(&noise).is_none(), "random bytes do not shrink");
        assert_eq!(unpack(b"{}".to_vec()).unwrap(), b"{}");
        assert!(unpack(vec![PACKED, 0xff, 0x00, 0x13]).is_err());
        // Sealed packed in parts, opened and put back together, then unpacked.
        let key = [7u8; 32];
        let (a, b) = ([1u8; 16], [2u8; 16]);
        let mut send = Session::new(&key, &a, &b, false).unwrap();
        let mut recv = Session::new(&key, &a, &b, true).unwrap();
        let mut j = Joiner::default();
        let mut whole = None;
        for m in seal_line(&mut send, 9, &text, true).unwrap() {
            let Msg::Data { body, more, .. } = m else {
                panic!("not data")
            };
            whole = j
                .add(recv.open(&unb64(&body).unwrap()).unwrap(), more)
                .unwrap();
        }
        assert_eq!(unpack(whole.unwrap()).unwrap(), text);
    }

    /// S3: inside a relay session the app asks for a direct road, the master offers its private address, the app
    /// links directly and calls go that way; when the direct link is cut, the same session answers over the relay.
    #[test]
    fn a_session_moves_to_a_direct_link_and_back_to_the_relay_when_it_drops() {
        let relay = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        let mut c = open_session(&paired).unwrap();
        c.send_line(crate::direct::ASK).unwrap();
        let offer = loop {
            assert!(
                Instant::now() < deadline + Duration::from_secs(10),
                "no offer"
            );
            if let Some(line) = c.poll_line().unwrap()
                && let Some(o) = line.strip_prefix(crate::direct::OFFER)
            {
                break serde_json::from_str::<crate::direct::Offer>(o).unwrap();
            }
        };
        assert!(offer.addrs.contains(&"127.0.0.1".to_string()));
        let key: [u8; 32] = unb64(&paired.key).unwrap().try_into().unwrap();
        let slot = crate::direct::Slot::default();
        let (heard_tx, heard) = channel::<Vec<u8>>();
        crate::direct::connect(
            &offer,
            &key,
            &paired.pairing,
            c.session(),
            &slot,
            move |l| {
                let _ = heard_tx.send(l);
            },
            || {},
        )
        .unwrap();
        // A call over the direct link is answered over it.
        assert!(crate::direct::try_send(
            &slot,
            br#"{"id":1,"cmd":"projects_list","args":{}}"#
        ));
        let answer: serde_json::Value =
            serde_json::from_slice(&heard.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
        assert_eq!(answer["id"], 1);
        assert!(answer.get("ok").is_some());
        // Cut: the master's side notices, and the next call goes and comes back over the relay.
        slot.lock().unwrap().take().unwrap().close();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let live = rm
                .inner
                .lock()
                .unwrap()
                .sessions
                .values()
                .any(|s| crate::direct::is_up(&s.direct));
            if !live {
                break;
            }
            assert!(Instant::now() < until, "the master kept the cut link");
            std::thread::sleep(Duration::from_millis(20));
        }
        c.send_line(r#"{"id":2,"cmd":"projects_list","args":{}}"#)
            .unwrap();
        loop {
            assert!(
                Instant::now() < until + Duration::from_secs(5),
                "no answer over the relay"
            );
            if let Some(line) = c.poll_line().unwrap() {
                let v: serde_json::Value = serde_json::from_str(&line).unwrap();
                if v["id"] == 2 {
                    break;
                }
            }
        }
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// PLAN-ACCOUNT-DEVICES 1: a session the relay forgot lives on while its direct link is up, and ends as soon as
    /// that link ends too (nothing carries it any more); a session without a direct link ends with the relay as before.
    #[test]
    fn a_session_the_relay_forgot_ends_with_its_direct_link() {
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_server::PING_EVERY,
            crate::relay_server::SILENT,
        )
        .unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let wait_for = |what: &str, ok: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ok() {
                assert!(Instant::now() < deadline, "{what}: {:?}", rm.status());
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait_for("connected", &|| rm.status().connected);
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Laptop", "").unwrap();
        // Two sessions: one with a direct link, one without.
        let mut c = open_session(&paired).unwrap();
        let _plain = open_session(&paired).unwrap();
        c.send_line(crate::direct::ASK).unwrap();
        let offer = loop {
            if let Some(line) = c.poll_line().unwrap()
                && let Some(o) = line.strip_prefix(crate::direct::OFFER)
            {
                break serde_json::from_str::<crate::direct::Offer>(o).unwrap();
            }
        };
        let key: [u8; 32] = unb64(&paired.key).unwrap().try_into().unwrap();
        let slot = crate::direct::Slot::default();
        crate::direct::connect(
            &offer,
            &key,
            &paired.pairing,
            c.session(),
            &slot,
            |_| {},
            || {},
        )
        .unwrap();
        wait_for("the master took the direct link", &|| {
            rm.inner
                .lock()
                .unwrap()
                .sessions
                .values()
                .any(|s| crate::direct::is_up(&s.direct))
        });
        server.cut_masters(true);
        wait_for("only the carried session left", &|| {
            rm.session_ids() == vec![c.session()]
        });
        crate::direct::close_slot(&slot);
        wait_for("the carried session ended with its direct link", &|| {
            rm.session_ids().is_empty()
        });
        server.cut_masters(false);
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    /// A lost phone: removing it from the paired devices ends its open session at once, over the relay and on its
    /// direct link (whose reader held the session's input, so before this it could still send calls), and it can
    /// never open one again; another paired device keeps working.
    #[test]
    fn a_removed_device_is_cut_off_at_once_on_both_roads() {
        let relay = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let pair_one = |name: &str| {
            let code = rm.pair_start().unwrap();
            std::thread::sleep(Duration::from_millis(200));
            pair(&relay, &code, name, "").unwrap()
        };
        let phone = pair_one("Lost phone");
        let laptop = pair_one("Laptop");
        let answered = |c: &mut Conversation, id: u64| {
            c.send_line(&format!(
                r#"{{"id":{id},"cmd":"projects_list","args":{{}}}}"#
            ))
            .unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if let Some(line) = c.poll_line().unwrap() {
                    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
                    if v["id"] == id {
                        return;
                    }
                }
            }
            panic!("no answer to {id}");
        };

        // The phone's session, moved onto a direct link.
        let mut c = open_session(&phone).unwrap();
        c.send_line(crate::direct::ASK).unwrap();
        let offer = loop {
            assert!(
                Instant::now() < deadline + Duration::from_secs(10),
                "no offer"
            );
            if let Some(line) = c.poll_line().unwrap()
                && let Some(o) = line.strip_prefix(crate::direct::OFFER)
            {
                break serde_json::from_str::<crate::direct::Offer>(o).unwrap();
            }
        };
        let key: [u8; 32] = unb64(&phone.key).unwrap().try_into().unwrap();
        let slot = crate::direct::Slot::default();
        let (heard_tx, heard) = channel::<Vec<u8>>();
        let (end_tx, ended) = channel::<()>();
        crate::direct::connect(
            &offer,
            &key,
            &phone.pairing,
            c.session(),
            &slot,
            move |l| {
                let _ = heard_tx.send(l);
            },
            move || {
                let _ = end_tx.send(());
            },
        )
        .unwrap();
        assert!(crate::direct::try_send(
            &slot,
            br#"{"id":1,"cmd":"projects_list","args":{}}"#
        ));
        heard.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut other = open_session(&laptop).unwrap();
        answered(&mut other, 1);
        assert_eq!(rm.status().sessions.len(), 2);

        rm.remove_device(&phone.pairing);

        // Both roads end for the phone, at once.
        ended
            .recv_timeout(Duration::from_secs(10))
            .expect("the direct link stayed up");
        let until = Instant::now() + Duration::from_secs(10);
        let relay_ended = loop {
            match c.poll_line() {
                Err(_) => break true,
                Ok(_) if Instant::now() > until => break false,
                Ok(_) => {}
            }
        };
        assert!(relay_ended, "the relay session stayed open");
        // A call on the old direct link gets nowhere (the link is gone from the slot or the send fails).
        let _ = crate::direct::try_send(&slot, br#"{"id":2,"cmd":"projects_list","args":{}}"#);
        assert!(heard.recv_timeout(Duration::from_millis(500)).is_err());
        // It cannot come back with its old pairing.
        assert!(open_session(&phone).is_err());
        assert!(rm.status().devices.iter().all(|d| d.0 != phone.pairing));
        assert!(
            rm.activity()
                .iter()
                .any(|a| a.device == "Lost phone" && a.what == "removed from this computer")
        );
        // The laptop goes on.
        assert_eq!(rm.status().sessions.len(), 1);
        answered(&mut other, 2);
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    #[test]
    fn a_phone_removed_on_the_account_loses_only_its_older_pairings() {
        let relay = crate::relay_server::start_local().unwrap();
        let data = tempfile::tempdir().unwrap();
        let master = crate::master::Master::open(data.path()).unwrap().shared();
        let rm = RelayMaster::open(data.path());
        rm.configure(&relay, "Home PC", true, master.clone())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rm.status().connected {
            assert!(
                Instant::now() < deadline,
                "the master did not reach the relay"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let pair_one = |name: &str, machine: &str| {
            let code = rm.pair_start().unwrap();
            std::thread::sleep(Duration::from_millis(200));
            pair(&relay, &code, name, machine).unwrap()
        };
        let laptop = pair_one("Laptop", "");
        assert!(
            !rm.has_account_devices(),
            "a pairing without an id asks the site for nothing"
        );
        let lost = pair_one("Lost phone", "ph-lost");
        let found = pair_one("Found phone", "ph-found");
        // Text that is not an id is dropped, not kept.
        let odd = pair_one("Odd phone", "not an id!");
        assert!(rm.has_account_devices());
        let kept = |p: &Paired| {
            let i = rm.inner.lock().unwrap();
            i.config
                .devices
                .iter()
                .find(|d| d.pairing == p.pairing)
                .map(|d| d.machine.clone())
        };
        assert_eq!(kept(&lost).as_deref(), Some("ph-lost"));
        assert_eq!(kept(&odd).as_deref(), Some(""));
        let mut c = open_session(&lost).unwrap();

        // "ph-lost" was removed now; "ph-found" was removed before this pairing (the owner paired it anew since).
        let now = now_secs();
        let gone = rm.remove_lost(&[
            ("ph-lost".into(), now + 5),
            ("ph-found".into(), now - 3600),
            ("ph-elsewhere".into(), now),
        ]);
        assert_eq!(gone, vec!["Lost phone".to_string()]);
        let until = Instant::now() + Duration::from_secs(10);
        let ended = loop {
            match c.poll_line() {
                Err(_) => break true,
                Ok(_) if Instant::now() > until => break false,
                Ok(_) => {}
            }
        };
        assert!(ended, "the lost phone's session stayed open");
        assert!(open_session(&lost).is_err());
        assert!(kept(&lost).is_none());
        for p in [&found, &odd, &laptop] {
            assert!(kept(p).is_some());
        }
        assert!(rm.activity().iter().any(|a| a.device == "Lost phone"
            && a.what == "removed from the Jagnar account, so removed here too"));
        // Asked again with the same list: nothing more goes.
        assert!(rm.remove_lost(&[("ph-lost".into(), now + 5)]).is_empty());
        rm.configure(&relay, "Home PC", false, master).unwrap();
    }

    #[test]
    fn a_network_that_is_down_does_not_mark_the_relays_own_port_blocked() {
        // ST1 flow 24: a reconnect during a Wi-Fi blip fails on both roads; the own port stays in use afterwards.
        let free = |_| {
            std::net::TcpListener::bind(("127.0.0.1", 0))
                .unwrap()
                .local_addr()
                .unwrap()
                .port()
        };
        let (saved, own) = (free(0), free(1));
        let relay = check_relay_url(&format!("ws://127.0.0.1:{saved}")).unwrap();
        learn(&relay, &format!("wss://127.0.0.1:{own}"));
        assert!(Link::connect(&relay).is_err());
        assert_eq!(road_of(&relay).skip_until, 0);
    }

    #[test]
    fn a_long_line_is_sealed_in_parts_and_put_back_together() {
        let key = [7u8; 32];
        let (a, b) = ([1u8; 16], [2u8; 16]);
        let mut send = Session::new(&key, &a, &b, false).unwrap();
        let mut recv = Session::new(&key, &a, &b, true).unwrap();
        let line = vec![b'x'; PART * 2 + 10];
        let msgs = seal_line(&mut send, 9, &line, false).unwrap();
        assert_eq!(msgs.len(), 3);
        let mut j = Joiner::default();
        let mut out = None;
        for (i, m) in msgs.into_iter().enumerate() {
            let Msg::Data { body, more, .. } = m else {
                panic!("not data")
            };
            assert_eq!(more, i < 2);
            out = j
                .add(recv.open(&unb64(&body).unwrap()).unwrap(), more)
                .unwrap();
            assert_eq!(out.is_some(), i == 2);
        }
        assert_eq!(out.unwrap(), line);
        // A short line stays one message, as before.
        assert_eq!(seal_line(&mut send, 9, b"{}", true).unwrap().len(), 1);
        assert_eq!(seal_line(&mut send, 9, b"", true).unwrap().len(), 1);
    }

    /// PLAN-ACCOUNT-DEVICES 6: two devices of one account (Zorin approved itself, Zorin approved the Mac) link through a
    /// relay with no pairing, by their device keys, and real commands pass sealed; the relay is handed nothing
    /// readable. A device of another account, a signed-in device nobody approved, a device that holds the Mac's
    /// sealing key but not its signing key, and a first line that is not a proof are all refused; a paired device
    /// still works beside them.
    #[test]
    fn account_devices_link_by_their_keys_and_strangers_are_refused() {
        use crate::device_keys::DeviceKeys;
        use crate::device_trust::{By, Row, Trust, look, sign_approval};
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_wire::PING_EVERY,
            crate::relay_wire::SILENT,
        )
        .unwrap();
        let uid = "7";
        let zorin = Arc::new(DeviceKeys::for_test());
        let mac = Arc::new(DeviceKeys::for_test());
        let fresh = DeviceKeys::for_test();
        let other = DeviceKeys::for_test();
        let row = |id: &str, name: &str, k: &DeviceKeys, by: Option<&DeviceKeys>| {
            let p = k.public();
            let mut r = Row {
                id: id.into(),
                name: name.into(),
                sign_key: p.sign_key,
                seal_key: p.seal_key,
                approved_by: None,
                approved_at: 0,
                this: false,
                two_step: false,
            };
            if let Some(by) = by {
                r.approved_at = 100;
                r.approved_by = Some(By {
                    device: String::new(),
                    key: by.public().sign_key,
                    signature: sign_approval(by, uid, &r, 100),
                });
            }
            r
        };
        let list = vec![
            row("s-1", "Zorin", &zorin, Some(&zorin)),
            row("s-2", "Mac", &mac, Some(&zorin)),
            row("s-3", "Fresh", &fresh, None),
        ];
        let trust_of = |dir: &Path, k: &DeviceKeys, uid: &str, rows: &[Row]| {
            let me = k.public().sign_key;
            let rows: Vec<Row> = rows
                .iter()
                .cloned()
                .map(|mut r| {
                    r.this = r.sign_key == me;
                    r
                })
                .collect();
            let mut t = Trust {
                me,
                uid: uid.into(),
                // PLAN-ACCOUNT-DEVICES 13: the owner said on this device that its approver was them.
                confirmed: rows
                    .iter()
                    .find(|r| r.this)
                    .and_then(|r| r.approved_by.as_ref())
                    .map(|b| b.key.clone())
                    .unwrap_or_default(),
                ..Default::default()
            };
            look(&mut t, &rows);
            t.write(dir).unwrap();
            t
        };
        let zorin_dir = tempfile::tempdir().unwrap();
        let mac_dir = tempfile::tempdir().unwrap();
        let other_dir = tempfile::tempdir().unwrap();
        let zt = trust_of(zorin_dir.path(), &zorin, uid, &list);
        assert!(zt.peer(&mac.public().sign_key).is_some());
        assert!(zt.peer(&fresh.public().sign_key).is_none());
        trust_of(mac_dir.path(), &mac, uid, &list);
        trust_of(
            other_dir.path(),
            &other,
            "99",
            &[row("s-9", "Other", &other, Some(&other))],
        );

        let project = tempfile::Builder::new()
            .prefix("plainmarker")
            .tempdir()
            .unwrap();
        let master = crate::master::Master::open(zorin_dir.path())
            .unwrap()
            .shared();
        let rm = RelayMaster::open(zorin_dir.path());
        rm.use_device_keys(zorin.clone());
        // PLAN-ACCOUNT-DEVICES 7: no home network answer and no direct road here, so this is the relay's road alone
        // (and opening falls back to it when nothing answers at home).
        rm.relay_only();
        rm.configure(&relay, "Zorin", true, master.clone()).unwrap();
        let (zsign, zseal) = (zorin.public().sign_key, zorin.public().seal_key);

        // The Mac opens Zorin by its id on the account (Zorin's key reaches the relay just after its welcome).
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut c = loop {
            match open_account_device(mac_dir.path(), &relay, &mac, "s-1") {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no account link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        assert!(!c.is_home());
        c.send_line(&serde_json::json!({"id": 1, "cmd": "projects_add", "args": {"path": project.path().to_string_lossy()}}).to_string())
            .unwrap();
        let mut answer = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while answer.is_none() && Instant::now() < deadline {
            answer = c.poll_line().unwrap();
        }
        let v: serde_json::Value = serde_json::from_str(&answer.unwrap()).unwrap();
        assert_eq!(v["id"], 1);
        assert!(v["ok"]["id"].is_string(), "{v}");
        assert!(v.to_string().contains("plainmarker"), "{v}");
        assert!(
            rm.activity()
                .iter()
                .any(|a| a.device == "Mac" && a.what == "projects_add")
        );
        assert_eq!(rm.status().sessions.len(), 1);
        // By its signing key works the same.
        let mut by_key = open_account_device(mac_dir.path(), &relay, &mac, &zsign).unwrap();
        by_key.close();

        // A device of another account: its own trust knows no Zorin, and Zorin refuses it when it asks anyway.
        assert!(open_account_device(other_dir.path(), &relay, &other, "s-1").is_err());
        assert!(open_account_session(&relay, &other, &zsign, &zseal).is_err());
        // Signed in but not approved: the Mac will not open it, and Zorin refuses it.
        assert!(open_account_device(mac_dir.path(), &relay, &mac, "s-3").is_err());
        assert!(open_account_session(&relay, &fresh, &zsign, &zseal).is_err());
        // Holds the Mac's sealing key but signs with its own key: the session opens at the relay, the proof fails, and
        // Zorin ends it before any line passes.
        let forger = DeviceKeys::for_test().with_seal_of(&mac);
        let forged = open_account_as(&relay, &forger, &mac.public().sign_key, &zsign, &zseal);
        assert!(forged.is_err());
        // A first line that is not a proof: ended too, and the command never reaches the master.
        {
            let key = mac.link_key(&zseal, LINK_CONTEXT).unwrap();
            let mut link = Link::connect(&relay).unwrap();
            let nonce = random_bytes::<16>().unwrap();
            link.send(&Msg::Connect {
                master_id: String::new(),
                pairing: format!("{ACCOUNT}{}", mac.public().sign_key),
                nonce: b64(&nonce),
                session: 0,
                device: zsign.clone(),
            })
            .unwrap();
            let Msg::Accept {
                session, nonce: mn, ..
            } = link.wait(10, |m| matches!(m, Msg::Accept { .. })).unwrap()
            else {
                unreachable!()
            };
            let crypto = Session::new(&key, &nonce, &unb64(&mn).unwrap(), false).unwrap();
            let mut bare = Conversation::over_relay(link, session, crypto);
            bare.send_line(r#"{"id":2,"cmd":"projects_list"}"#).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let ended = loop {
                match bare.poll_line() {
                    Err(_) => break true,
                    Ok(_) if Instant::now() > deadline => break false,
                    Ok(_) => {}
                }
            };
            assert!(ended, "a session with no proof stayed open");
        }
        assert!(
            !rm.activity().iter().any(|a| a.what == "projects_list"),
            "a line passed before the proof"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while rm.status().sessions.len() != 1 {
            assert!(Instant::now() < deadline, "{:?}", rm.status().sessions);
            std::thread::sleep(Duration::from_millis(50));
        }

        // A paired device works beside the account devices, as before.
        let code = rm.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = pair(&relay, &code, "Client PC", "").unwrap();
        let mut p = open_session(&paired).unwrap();
        p.send_line(r#"{"id":3,"cmd":"projects_list"}"#).unwrap();
        let mut answer = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while answer.is_none() && Instant::now() < deadline {
            answer = p.poll_line().unwrap();
        }
        assert!(answer.unwrap().contains("plainmarker"));

        // The relay was handed sealed text only: no command, no path, no answer.
        let seen = server.tap.lock().unwrap().clone();
        assert!(seen.iter().any(|t| t.contains(r#""t":"data""#)));
        for t in &seen {
            assert!(
                !t.contains("plainmarker") && !t.contains("projects_") && !t.contains("\"cmd\""),
                "the relay saw: {t}"
            );
        }
        rm.configure(&relay, "Zorin", false, master).unwrap();
    }

    /// PLAN-ACCOUNT-DEVICES 11: the Mac is signed out of the account: at Zorin's next look both the session the Mac
    /// opened and the one Zorin opened with the Mac end, while the laptop (still on the list) keeps its link; Zorin
    /// signed out itself drops every account link.
    #[test]
    fn a_signed_out_device_is_cut_off_both_ways_and_the_others_stay() {
        use crate::device_keys::DeviceKeys;
        use crate::device_trust::{By, Row, Trust, look, sign_approval};
        let (relay, _server) = crate::relay_server::start_local_relay(
            crate::relay_wire::PING_EVERY,
            crate::relay_wire::SILENT,
        )
        .unwrap();
        let uid = "7";
        let zorin = Arc::new(DeviceKeys::for_test());
        let mac = Arc::new(DeviceKeys::for_test());
        let laptop = Arc::new(DeviceKeys::for_test());
        let row = |id: &str, name: &str, k: &DeviceKeys| {
            let p = k.public();
            let mut r = Row {
                id: id.into(),
                name: name.into(),
                sign_key: p.sign_key,
                seal_key: p.seal_key,
                approved_by: None,
                approved_at: 100,
                this: false,
                two_step: false,
            };
            r.approved_by = Some(By {
                device: "s-1".into(),
                key: zorin.public().sign_key,
                signature: sign_approval(&zorin, uid, &r, 100),
            });
            r
        };
        let all = vec![
            row("s-1", "Zorin", &zorin),
            row("s-2", "Mac", &mac),
            row("s-3", "Laptop", &laptop),
        ];
        let set_trust = |dir: &Path, k: &DeviceKeys, rows: &[Row]| {
            let me = k.public().sign_key;
            let rows: Vec<Row> = rows
                .iter()
                .cloned()
                .map(|mut r| {
                    r.this = r.sign_key == me;
                    r
                })
                .collect();
            let mut t = Trust::read(dir);
            if t.me.is_empty() {
                t.me = me;
                t.uid = uid.into();
                // PLAN-ACCOUNT-DEVICES 13: the owner said on this device that its approver was them.
                t.confirmed = rows
                    .iter()
                    .find(|r| r.this)
                    .and_then(|r| r.approved_by.as_ref())
                    .map(|b| b.key.clone())
                    .unwrap_or_default();
            }
            look(&mut t, &rows);
            t.write(dir).unwrap();
        };
        let zorin_dir = tempfile::tempdir().unwrap();
        let mac_dir = tempfile::tempdir().unwrap();
        let laptop_dir = tempfile::tempdir().unwrap();
        set_trust(zorin_dir.path(), &zorin, &all);
        set_trust(mac_dir.path(), &mac, &all);
        set_trust(laptop_dir.path(), &laptop, &all);
        let zm = crate::master::Master::open(zorin_dir.path())
            .unwrap()
            .shared();
        zm.relay.use_device_keys(zorin.clone());
        // The relay's road here; home_tests.rs cuts a link on the home network.
        zm.relay.relay_only();
        zm.relay
            .configure(&relay, "Zorin", true, zm.clone())
            .unwrap();
        let mm = crate::master::Master::open(mac_dir.path())
            .unwrap()
            .shared();
        mm.relay.use_device_keys(mac.clone());
        mm.relay.relay_only();
        mm.relay.configure(&relay, "Mac", true, mm.clone()).unwrap();
        let open = |dir: &Path, k: &DeviceKeys, device: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match open_account_device(dir, &relay, k, device) {
                    Ok(c) => break c,
                    Err(e) => {
                        assert!(Instant::now() < deadline, "no account link: {e}");
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        };
        let ask = |c: &mut Conversation, id: u64| -> Result<String, String> {
            c.send_line(&format!(r#"{{"id":{id},"cmd":"projects_list"}}"#))?;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(l) = c.poll_line()? {
                    return Ok(l);
                }
                if Instant::now() > deadline {
                    return Err("no answer".into());
                }
            }
        };
        // The Mac and the laptop open Zorin; Zorin opens the Mac.
        let mut from_mac = open(mac_dir.path(), &mac, "s-1");
        let mut from_laptop = open(laptop_dir.path(), &laptop, "s-1");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut to_mac = loop {
            match zm.relay.open_account_device("s-2") {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no account link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        assert!(ask(&mut from_mac, 1).is_ok());
        assert!(ask(&mut from_laptop, 2).is_ok());
        assert!(ask(&mut to_mac, 3).is_ok());
        assert_eq!(zm.relay.status().sessions.len(), 2);
        assert!(zm.relay.has_account_links());

        // An unchanged look cuts nothing.
        zm.cut_account_links(true);
        assert_eq!(zm.relay.status().sessions.len(), 2);
        assert!(ask(&mut to_mac, 4).is_ok());

        // The Mac is signed out on the website: Zorin's next look no longer lists it.
        set_trust(zorin_dir.path(), &zorin, &[all[0].clone(), all[2].clone()]);
        zm.cut_account_links(true);
        assert_eq!(
            zm.relay.status().sessions.len(),
            1,
            "the Mac's session ended"
        );
        assert_eq!(ask(&mut to_mac, 5).unwrap_err(), CUT_OFF);
        let deadline = Instant::now() + Duration::from_secs(10);
        let ended = loop {
            match from_mac.poll_line() {
                Err(_) => break true,
                Ok(_) if Instant::now() > deadline => break false,
                Ok(_) => {}
            }
        };
        assert!(ended, "the Mac's own session stayed open");
        assert!(
            zm.relay
                .activity()
                .iter()
                .any(|a| a.device == "Mac" && a.what == "signed out of the account, link closed")
        );
        // The Mac cannot come back, and the laptop keeps working.
        assert!(
            open_account_session(
                &relay,
                &mac,
                &zorin.public().sign_key,
                &zorin.public().seal_key
            )
            .is_err()
        );
        assert!(zm.relay.open_account_device("s-2").is_err());
        assert!(ask(&mut from_laptop, 6).is_ok());

        // Zorin itself is signed out: every account link goes.
        let mut to_laptop_side = open(laptop_dir.path(), &laptop, "s-1");
        assert!(ask(&mut to_laptop_side, 7).is_ok());
        zm.cut_account_links(false);
        assert!(zm.relay.status().sessions.is_empty());
        assert!(!zm.relay.has_account_links());
        zm.relay
            .configure(&relay, "Zorin", false, zm.clone())
            .unwrap();
        mm.relay
            .configure(&relay, "Mac", false, mm.clone())
            .unwrap();
    }

    /// PLAN-ACCOUNT-DEVICES 8: a phone of the account that reaches this computer over an account link (no pairing)
    /// gives its push token there; the computer keeps it by the phone's signing key, wakes it like a paired phone, and
    /// stops the moment the phone is no longer on the account's list. A token Firebase calls gone is forgotten.
    #[test]
    fn an_account_phone_gets_pushes_while_it_is_one_of_the_accounts_devices() {
        use crate::device_keys::DeviceKeys;
        use crate::device_trust::{By, Row, Trust, look, sign_approval};
        type Sent = Arc<Mutex<Vec<String>>>;
        struct Fake(Sent);
        impl crate::fcm::Pusher for Fake {
            fn send(&mut self, token: &str, _master: &str, _item: &str) -> crate::fcm::Sent {
                self.0.lock().unwrap().push(token.into());
                if token == "gone-token" {
                    crate::fcm::Sent::Gone
                } else {
                    crate::fcm::Sent::Ok
                }
            }
        }
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_wire::PING_EVERY,
            crate::relay_wire::SILENT,
        )
        .unwrap();
        let sent: Sent = Arc::default();
        server.set_pusher(Box::new(Fake(sent.clone())));
        let uid = "7";
        let (mac, phone) = (Arc::new(DeviceKeys::for_test()), DeviceKeys::for_test());
        let row = |id: &str, k: &DeviceKeys, by: &DeviceKeys, this: bool| {
            let p = k.public();
            let mut r = Row {
                id: id.into(),
                name: id.into(),
                sign_key: p.sign_key,
                seal_key: p.seal_key,
                approved_by: None,
                approved_at: 100,
                this,
                two_step: false,
            };
            r.approved_by = Some(By {
                device: String::new(),
                key: by.public().sign_key,
                signature: sign_approval(by, uid, &r, 100),
            });
            r
        };
        let dir = tempfile::tempdir().unwrap();
        let mut trust = Trust {
            me: mac.public().sign_key,
            uid: uid.into(),
            ..Default::default()
        };
        look(
            &mut trust,
            &[
                row("s-1", &mac, &mac, true),
                row("p-2", &phone, &mac, false),
            ],
        );
        trust.write(dir.path()).unwrap();
        let master = crate::master::Master::open(dir.path()).unwrap().shared();
        let rm = RelayMaster::open(dir.path());
        rm.use_device_keys(mac.clone());
        rm.configure(&relay, "Mac", true, master.clone()).unwrap();
        let (msign, mseal) = (mac.public().sign_key, mac.public().seal_key);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut c = loop {
            match open_account_session(&relay, &phone, &msign, &mseal) {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no account link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        let until = |what: &str, mut ok: Box<dyn FnMut() -> bool + '_>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ok() {
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(30));
            }
        };
        let psign = phone.public().sign_key;
        c.send_line(&format!("{PUSH_LINE}tok-a")).unwrap();
        until(
            "the phone's token kept by its key",
            Box::new(|| rm.account_push_tokens() == vec![(psign.clone(), "tok-a".to_string())]),
        );
        assert_eq!(rm.push("item-1"), 1);
        until(
            "the push sent",
            Box::new(|| sent.lock().unwrap().as_slice() == ["tok-a"]),
        );
        // Gone at Firebase: forgotten.
        c.send_line(&format!("{PUSH_LINE}gone-token")).unwrap();
        until(
            "the new token kept",
            Box::new(|| rm.account_push_tokens() == vec![(psign.clone(), "gone-token".into())]),
        );
        assert_eq!(rm.push("item-2"), 1);
        until(
            "the gone token forgotten",
            Box::new(|| rm.account_push_tokens().is_empty()),
        );
        // The phone left the account's list (signed out): no more pushes, though its token is still kept.
        c.send_line(&format!("{PUSH_LINE}tok-b")).unwrap();
        until(
            "tok-b kept",
            Box::new(|| !rm.account_push_tokens().is_empty()),
        );
        assert_eq!(rm.push("item-3"), 1);
        let mut t = Trust::read(dir.path());
        look(&mut t, &[row("s-1", &mac, &mac, true)]);
        t.write(dir.path()).unwrap();
        assert_eq!(rm.push("item-4"), 0, "a signed-out phone is not woken");
        c.close();
        rm.configure(&relay, "Mac", false, master).unwrap();
    }
}
