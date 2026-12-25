//! PLAN-ACCOUNT-DEVICES 7: home network first. Two devices of one Jagnar account on the same network find each other
//! without the relay and link directly, so opening one of your devices works while the relay is down or blocked, and
//! the relay is used only when no home road works.
//!
//! Finding: the opening device sends a small ask on the local network (UDP, broadcast and to each of its networks):
//! its signing key, the key it looks for, a random value and the time, signed with its device key. A device answers
//! only an ask that names it, comes from a private-network address, is fresh, is signed, and comes from a key it
//! trusts as another device of its account (device_trust.rs `Trust::peer`); the answer (its key, the asker's key, the
//! random value back, its direct-link port and the time) is signed too, and the asker takes it only from the key it
//! looks for. Nothing else is told to anybody on the network.
//!
//! Linking: a TCP link to that port (direct.rs's listener) sealed with the key from both devices' sealing keys and
//! both random values, and proven by both signing keys before a line passes, exactly like the relay's account
//! sessions (relay_client.rs, PLAN-ACCOUNT-DEVICES 6): a device on the network that cannot sign as an approved device
//! of the account is refused, whatever it holds. The same handshake joins an account session that started on the
//! relay to a direct link (`session` names it).
//!
//! The phone's core compiles this file too (phone_core): the opening device's side only.

use crate::device_keys::{DeviceKeys, verify};
#[cfg(not(phone_core))]
use crate::device_trust::Trust;
#[cfg(not(phone_core))]
use crate::direct::Attach;
use crate::direct::{HANDSHAKE_LIMIT, HELLO_MAX, Hello, HelloBack, Slot};
use crate::relay::{Session, b64, random_bytes, unb64};
use crate::relay_client::{ACCOUNT, LINK_CONTEXT, PROOF, PROVEN, proof_checks, proof_message};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc::{Receiver, channel};
#[cfg(not(phone_core))]
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// The UDP port devices answer asks on (the direct links' first TCP port, as UDP).
pub const PORT: u16 = crate::direct::PORT;
/// How long the opening device waits for an answer before it goes to the relay (answers on a home network come in a
/// few ms), and how often the ask is sent again meanwhile (a lost packet).
pub const FIND_WAIT: Duration = Duration::from_millis(400);
const ASK_AGAIN: Duration = Duration::from_millis(120);
/// An ask or answer older or newer than this (seconds) is left: a copy sent again later counts for nothing.
const FRESH: i64 = 120;
const PACKET_MAX: usize = 2048;
const ASK: &str = "jagnar-home-ask";
const HERE: &str = "jagnar-home-here";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ask {
    t: String,
    from: String,
    to: String,
    nonce: String,
    at: i64,
    sig: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Here {
    t: String,
    from: String,
    to: String,
    nonce: String,
    port: u16,
    at: i64,
    sig: String,
}

fn ask_message(from: &str, to: &str, nonce: &str, at: i64) -> String {
    format!("jagnar-home-ask-v1\n{from}\n{to}\n{nonce}\n{at}")
}

fn here_message(from: &str, to: &str, nonce: &str, port: u16, at: i64) -> String {
    format!("jagnar-home-here-v1\n{from}\n{to}\n{nonce}\n{port}\n{at}")
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(not(phone_core))]
/// What the answering side needs: its keys (None while not signed in), its trust, and its direct-link port.
pub trait Home: Send + Sync {
    fn home_keys(&self) -> Option<Arc<DeviceKeys>>;
    fn home_trust(&self) -> Trust;
    fn link_port(&self) -> Option<u16>;
}

#[cfg(not(phone_core))]
/// The signed answer to `packet`, or None when it is not an ask for this device from a trusted device of its account
/// made just now.
fn answer(packet: &[u8], keys: &DeviceKeys, trust: &Trust, port: u16, at: i64) -> Option<Vec<u8>> {
    let ask: Ask = serde_json::from_slice(packet).ok()?;
    let me = keys.public().sign_key;
    if ask.t != ASK || ask.to != me || (ask.at - at).abs() > FRESH || ask.nonce.len() > 64 {
        return None;
    }
    trust.peer(&ask.from)?;
    if !verify(
        &ask.from,
        ask_message(&ask.from, &ask.to, &ask.nonce, ask.at).as_bytes(),
        &ask.sig,
    ) {
        return None;
    }
    let sig = keys.sign(here_message(&me, &ask.from, &ask.nonce, port, at).as_bytes());
    serde_json::to_vec(&Here {
        t: HERE.into(),
        from: me,
        to: ask.from,
        nonce: ask.nonce,
        port,
        at,
        sig,
    })
    .ok()
}

/// The direct-link port in `packet` when it is `peer`'s signed answer to this device's ask `nonce`, made just now.
fn heard(packet: &[u8], me: &str, peer: &str, nonce: &str, at: i64) -> Option<u16> {
    let here: Here = serde_json::from_slice(packet).ok()?;
    let ok = here.t == HERE
        && here.from == peer
        && here.to == me
        && here.nonce == nonce
        && here.port != 0
        && (here.at - at).abs() <= FRESH
        && verify(
            peer,
            here_message(peer, me, nonce, here.port, here.at).as_bytes(),
            &here.sig,
        );
    ok.then_some(here.port)
}

/// Tests: the home ports of the masters running in this test process (they all listen on this computer only).
#[cfg(test)]
static TEST_PORTS: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());

#[cfg(not(phone_core))]
/// Answers asks from `from` on (0 = any free port on this computer, for tests). Answers the port, None when it could
/// not be had (then this device is found through the relay only). The answering stops when `home` is gone.
pub fn serve(home: Weak<dyn Home>, from: u16) -> Option<u16> {
    let sock = if from == 0 {
        UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).ok()?
    } else {
        bind_shared(from)?
    };
    let port = sock.local_addr().ok()?.port();
    #[cfg(test)]
    TEST_PORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(port);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
    std::thread::spawn(move || {
        let mut buf = [0u8; PACKET_MAX];
        loop {
            let got = sock.recv_from(&mut buf);
            let Some(home) = home.upgrade() else { return };
            let Ok((n, src)) = got else { continue };
            if !crate::direct::private(src.ip()) {
                continue;
            }
            let (Some(keys), Some(direct)) = (home.home_keys(), home.link_port()) else {
                continue;
            };
            if let Some(reply) = answer(&buf[..n], &keys, &home.home_trust(), direct, now()) {
                let _ = sock.send_to(&reply, src);
            }
        }
    });
    Some(port)
}

#[cfg(not(phone_core))]
/// The home port on every address, shared with another master on this computer where the system allows it (a test
/// copy beside the installed one): broadcasts reach both.
fn bind_shared(port: u16) -> Option<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    #[cfg(unix)]
    {
        let _ = s.set_reuse_address(true);
        let _ = s.set_reuse_port(true);
    }
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())
        .ok()?;
    Some(s.into())
}

/// Where an ask goes: the whole local network, each of this computer's networks (as a /24, the usual home size), and
/// this computer itself.
fn targets() -> Vec<SocketAddr> {
    #[cfg(test)]
    return TEST_PORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|p| SocketAddr::from((Ipv4Addr::LOCALHOST, *p)))
        .collect();
    #[cfg(not(test))]
    {
        let mut out = vec![
            SocketAddr::from((Ipv4Addr::BROADCAST, PORT)),
            SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)),
        ];
        for a in crate::direct::local_addresses() {
            if let std::net::IpAddr::V4(v4) = a
                && !v4.is_loopback()
            {
                let [a, b, c, _] = v4.octets();
                out.push(SocketAddr::from((Ipv4Addr::new(a, b, c, 255), PORT)));
            }
        }
        out
    }
}

/// Looks for the account device `peer` (its signing key) on the home network for up to `wait`: its address and
/// direct-link port when it answered, None when nothing did (then the relay is used).
pub fn find(keys: &DeviceKeys, peer: &str, wait: Duration) -> Option<SocketAddr> {
    let me = keys.public().sign_key;
    if peer.is_empty() || peer == me {
        return None;
    }
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    let _ = sock.set_broadcast(true);
    let nonce = b64(&random_bytes::<16>().ok()?);
    let at = now();
    let ask = serde_json::to_vec(&Ask {
        t: ASK.into(),
        from: me.clone(),
        to: peer.to_string(),
        nonce: nonce.clone(),
        at,
        sig: keys.sign(ask_message(&me, peer, &nonce, at).as_bytes()),
    })
    .ok()?;
    let to = targets();
    let start = Instant::now();
    let mut sent = None::<Instant>;
    let mut buf = [0u8; PACKET_MAX];
    while start.elapsed() < wait {
        if sent.is_none_or(|s| s.elapsed() >= ASK_AGAIN) {
            for t in &to {
                let _ = sock.send_to(&ask, t);
            }
            sent = Some(Instant::now());
        }
        let left = wait
            .saturating_sub(start.elapsed())
            .min(ASK_AGAIN)
            .max(Duration::from_millis(1));
        let _ = sock.set_read_timeout(Some(left));
        let Ok((n, src)) = sock.recv_from(&mut buf) else {
            continue;
        };
        if !crate::direct::private(src.ip()) {
            continue;
        }
        if let Some(port) = heard(&buf[..n], &me, peer, &nonce, now()) {
            return Some(SocketAddr::new(src.ip(), port));
        }
    }
    None
}

// The opening device's side ---------------------------------------------------------------------------------------------

/// Links to the account device `peer_sign` (sealing key `peer_seal`) at `addr`: a new session on the home network
/// (`session` 0) or a join to the relay session `session`. Both sides prove their signing keys first. On success the
/// link is in `slot` and its lines come in on the answered receiver (it hangs up when the link ends), with the
/// session's id.
pub fn link(
    keys: &DeviceKeys,
    peer_sign: &str,
    peer_seal: &str,
    addr: SocketAddr,
    session: u64,
    slot: &Slot,
) -> Result<(Receiver<Vec<u8>>, u64), String> {
    let me = keys.public().sign_key;
    if peer_sign.is_empty() || peer_sign == me || !crate::direct::private(addr.ip()) {
        return Err("That is not another device of this account at home.".into());
    }
    let key = keys.link_key(peer_seal, LINK_CONTEXT)?;
    let stream = TcpStream::connect_timeout(&addr, crate::direct::TRY_LIMIT * 2)
        .map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HANDSHAKE_LIMIT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_LIMIT));
    let io = |e: std::io::Error| e.to_string();
    let mut s = &stream;
    let mine = random_bytes::<16>()?;
    let hn = b64(&mine);
    let hello = Hello {
        pairing: format!("{ACCOUNT}{me}"),
        session,
        nonce: hn.clone(),
        device: peer_sign.to_string(),
    };
    crate::direct::write_frame(
        &mut s,
        serde_json::to_string(&hello).unwrap_or_default().as_bytes(),
    )
    .map_err(io)?;
    let back: HelloBack =
        serde_json::from_slice(&crate::direct::read_frame(&mut s, HELLO_MAX).map_err(io)?)
            .map_err(|_| "The other device did not take the link.".to_string())?;
    let mn = back.nonce;
    let theirs = unb64(&mn)?;
    let mut out = Session::new(&key, &mine, &theirs, false)?;
    let mut inn = Session::new(&key, &mine, &theirs, false)?;
    let sig = keys.sign(proof_message("handler", &hn, &mn, &me, peer_sign).as_bytes());
    crate::direct::write_frame(&mut s, &out.seal(format!("{PROOF}{sig}").as_bytes())?)
        .map_err(io)?;
    let refused = |_| "The other device refused the link.".to_string();
    let proof = inn.open(&crate::direct::read_frame(&mut s, HELLO_MAX).map_err(refused)?)?;
    if !proof_checks(&proof, "master", &hn, &mn, peer_sign, &me) {
        return Err("The other device could not prove it is the device you approved.".into());
    }
    let opened = inn.open(&crate::direct::read_frame(&mut s, HELLO_MAX).map_err(refused)?)?;
    let id = std::str::from_utf8(&opened)
        .ok()
        .and_then(|t| t.strip_prefix(PROVEN))
        .and_then(|t| t.trim().parse::<u64>().ok())
        .ok_or("The other device did not open the link.")?;
    let _ = stream.set_write_timeout(None);
    let (tx, rx) = channel();
    crate::direct::start_link(
        stream,
        out,
        inn,
        slot,
        move |line| {
            let _ = tx.send(line);
        },
        || {},
    )?;
    Ok((rx, id))
}

// The answering device's side -------------------------------------------------------------------------------------------

#[cfg(not(phone_core))]
/// A direct link whose hello names an account device: refused unless this device (`keys`, signed in) is the one asked
/// for and trusts the device as another of its account, and the device proves its signing key on this link; this side
/// then proves its own. `take` gives the session the link carries (peer key, its name here, the session asked for);
/// `log` is told each line that comes in (the activity log).
pub fn accept(
    stream: TcpStream,
    hello: &Hello,
    keys: &DeviceKeys,
    trust: &Trust,
    take: impl FnOnce(&str, &str, u64) -> Option<(u64, Attach)>,
    log: impl Fn(&str, &[u8]) + Send + 'static,
) -> Result<(), String> {
    let peer = hello
        .pairing
        .strip_prefix(ACCOUNT)
        .ok_or("not an account device")?;
    let me = keys.public().sign_key;
    if hello.device != me {
        return Err("asked for another device".into());
    }
    let known = trust
        .peer(peer)
        .ok_or("not an approved device of this account")?;
    let key = keys.link_key(&known.seal, LINK_CONTEXT)?;
    let theirs = unb64(&hello.nonce)?;
    let io = |e: std::io::Error| e.to_string();
    let mut s = &stream;
    let mine = random_bytes::<16>()?;
    let mn = b64(&mine);
    crate::direct::write_frame(
        &mut s,
        serde_json::to_string(&HelloBack { nonce: mn.clone() })
            .unwrap_or_default()
            .as_bytes(),
    )
    .map_err(io)?;
    let mut inn = Session::new(&key, &theirs, &mine, true)?;
    let mut out = Session::new(&key, &theirs, &mine, true)?;
    let proof = inn.open(&crate::direct::read_frame(&mut s, HELLO_MAX).map_err(io)?)?;
    if !proof_checks(&proof, "handler", &hello.nonce, &mn, peer, &me) {
        return Err("the device could not prove its key".into());
    }
    let sig = keys.sign(proof_message("master", &hello.nonce, &mn, &me, peer).as_bytes());
    crate::direct::write_frame(&mut s, &out.seal(format!("{PROOF}{sig}").as_bytes())?)
        .map_err(io)?;
    let name = if known.name.is_empty() {
        "A device of this account".to_string()
    } else {
        known.name.clone()
    };
    let (id, attach) = take(peer, &name, hello.session).ok_or("no such session")?;
    let opened = out
        .seal(format!("{PROVEN} {id}").as_bytes())
        .and_then(|f| crate::direct::write_frame(&mut s, &f).map_err(io));
    if let Err(e) = opened {
        (attach.ended)();
        return Err(e);
    }
    let _ = stream.set_write_timeout(None);
    let input = attach.input;
    crate::direct::start_link(
        stream,
        out,
        inn,
        &attach.slot,
        move |mut line| {
            log(&name, &line);
            line.push(b'\n');
            let _ = input.send(line);
        },
        attach.ended,
    )
}

#[cfg(all(test, not(phone_core)))]
#[path = "home_tests.rs"]
mod tests;
