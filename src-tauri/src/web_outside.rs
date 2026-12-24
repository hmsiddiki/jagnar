//! PLAN-SEARCH 3: only the outside web. A page read for an agent or the voice may name any address, also through a
//! redirect or a name that points into the home network: the check is therefore made on the address the connection
//! really goes to, never on the text of the link. Two users: `Outside`, the resolver for plain reads, and `Door`, a
//! small proxy the headless browser has to go through.

use std::fmt;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::net::{ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

/// Whether a connection may go to an address.
pub type Allow = Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>;

/// Everything but this computer and its networks.
pub fn outside() -> Allow {
    Arc::new(|a| public(a.ip()) && !near(a))
}

/// An address of the public internet: not this computer, a home or office network, a VPN, a cloud's own service
/// address, or a range kept for special use.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => public_v4(a),
        IpAddr::V6(a) => public_v6(a),
    }
}

fn public_v4(a: Ipv4Addr) -> bool {
    let [x, y, z, _] = a.octets();
    !(a.is_private()
        || a.is_loopback()
        || a.is_link_local()
        || a.is_documentation()
        || x == 0
        || x >= 224
        || (x == 100 && (64..128).contains(&y))
        || (x == 192 && y == 0 && z == 0)
        || (x == 198 && (18..20).contains(&y)))
}

fn public_v6(a: Ipv6Addr) -> bool {
    let s = a.segments();
    let last_v4 = || Ipv4Addr::from(((s[6] as u32) << 16) | s[7] as u32);
    // An IPv4 address inside an IPv6 one (mapped, or a provider's NAT64) counts as that address.
    if a.to_ipv4_mapped().is_some() || s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return public_v4(last_v4());
    }
    // Only the global range; in it the tunnels (which hide another address) and the documentation ranges are out.
    (s[0] & 0xe000) == 0x2000
        && s[0] != 0x2002
        && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        && !(s[0] == 0x3fff && s[1] < 0x1000)
}

/// This computer's own public address, or (IPv6, where home devices have public addresses too) one in its network.
/// Nothing is sent: a UDP socket only tells which of our addresses would be used.
fn near(to: SocketAddr) -> bool {
    let any: SocketAddr = if to.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let ours = UdpSocket::bind(any)
        .and_then(|s| s.connect(to).and_then(|()| s.local_addr()))
        .map(|a| a.ip());
    ours.is_ok_and(|ours| same_place(ours, to.ip()))
}

fn same_place(ours: IpAddr, to: IpAddr) -> bool {
    match (ours, to) {
        (IpAddr::V6(a), IpAddr::V6(b)) => a.segments()[..4] == b.segments()[..4],
        _ => ours == to,
    }
}

/// The address is one of this computer's or its network's.
#[derive(Debug)]
pub struct Inside;

impl fmt::Display for Inside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("it is on this computer or in its own network, and only pages of the public web are read")
    }
}

impl std::error::Error for Inside {}

/// Looks a name up and keeps only the allowed addresses. ureq asks it for every connection, also after a redirect.
pub struct Outside(pub Allow);

impl fmt::Debug for Outside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Outside")
    }
}

impl Resolver for Outside {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut kept = self.empty();
        for a in found.iter().filter(|a| (self.0)(**a)) {
            kept.push(*a);
        }
        if kept.is_empty() {
            return Err(ureq::Error::Other(Box::new(Inside)));
        }
        Ok(kept)
    }
}

/// The most a page may load through the door, and the longest silence on one connection.
const MOST_BYTES: u64 = 60 * 1024 * 1024;
const SILENCE: Duration = Duration::from_secs(30);
const CONNECT: Duration = Duration::from_secs(8);
const MOST_HEAD: usize = 64 * 1024;

/// A proxy on this computer that only lets through to allowed addresses; closed when dropped.
pub struct Door {
    port: u16,
    closed: Arc<AtomicBool>,
}

impl Door {
    pub fn open(allow: Allow) -> Result<Door, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let closed = Arc::new(AtomicBool::new(false));
        let (shut, loaded) = (closed.clone(), Arc::new(AtomicU64::new(0)));
        std::thread::spawn(move || {
            for client in listener.incoming() {
                if shut.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(client) = client else { continue };
                let (allow, loaded) = (allow.clone(), loaded.clone());
                std::thread::spawn(move || {
                    let _ = pass(client, &allow, &loaded);
                });
            }
        });
        Ok(Door { port, closed })
    }

    /// What makes a Chromium browser use the door for everything: also for this computer's own addresses, which it
    /// would else reach directly, and with no way around it over UDP.
    pub fn browser_args(&self) -> Vec<String> {
        vec![
            format!("--proxy-server=http://127.0.0.1:{}", self.port),
            "--proxy-bypass-list=<-loopback>".into(),
            "--disable-quic".into(),
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
        ]
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        // Wakes the listener, which then ends.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

/// One connection of the browser: a tunnel (CONNECT, all of https) or one plain http request.
fn pass(mut client: TcpStream, allow: &Allow, loaded: &Arc<AtomicU64>) -> std::io::Result<()> {
    client.set_read_timeout(Some(SILENCE))?;
    client.set_write_timeout(Some(SILENCE))?;
    let mut got = Vec::new();
    let mut buf = [0u8; 8192];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = client.read(&mut buf)?;
        if n == 0 || got.len() > MOST_HEAD {
            return Ok(());
        }
        got.extend_from_slice(&buf[..n]);
    };
    let head = String::from_utf8_lossy(&got[..end]).into_owned();
    let rest = &got[end + 4..];
    let Some(way) = where_to(&head) else {
        return client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
    };
    let mut server = match connect(&way.host, way.port, allow) {
        Ok(s) => s,
        Err(status) => {
            return client.write_all(
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            );
        }
    };
    server.set_read_timeout(Some(SILENCE))?;
    server.set_write_timeout(Some(SILENCE))?;
    match &way.request {
        None => client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?,
        Some(request) => server.write_all(request.as_bytes())?,
    }
    server.write_all(rest)?;
    let (from, to, n) = (client.try_clone()?, server.try_clone()?, loaded.clone());
    let up = std::thread::spawn(move || carry(from, to, &n));
    carry(server, client, loaded);
    let _ = up.join();
    Ok(())
}

/// Carries bytes until one side ends, then ends both.
fn carry(mut from: TcpStream, mut to: TcpStream, loaded: &AtomicU64) {
    let mut buf = [0u8; 32 * 1024];
    while let Ok(n) = from.read(&mut buf) {
        if n == 0
            || loaded.fetch_add(n as u64, Ordering::Relaxed) > MOST_BYTES
            || to.write_all(&buf[..n]).is_err()
        {
            break;
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

#[derive(Debug, PartialEq)]
struct Way {
    host: String,
    port: u16,
    /// A plain request as its server wants it; None for a tunnel.
    request: Option<String>,
}

fn where_to(head: &str) -> Option<Way> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    if method == "CONNECT" {
        let (host, port) = host_port(target, 443)?;
        return Some(Way {
            host,
            port,
            request: None,
        });
    }
    let rest = target.strip_prefix("http://")?;
    let at = rest.find(['/', '?']).unwrap_or(rest.len());
    let (host, port) = host_port(&rest[..at], 80)?;
    let path = &rest[at..];
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut request = format!("{method} {slash}{path} HTTP/1.1\r\n");
    for l in lines {
        let name = l.split(':').next().unwrap_or("").to_ascii_lowercase();
        // One request for each connection: the next one may be for another server.
        if !matches!(
            name.as_str(),
            "connection" | "proxy-connection" | "keep-alive"
        ) {
            request.push_str(l);
            request.push_str("\r\n");
        }
    }
    request.push_str("Connection: close\r\n\r\n");
    Some(Way {
        host,
        port,
        request: Some(request),
    })
}

fn host_port(s: &str, port: u16) -> Option<(String, u16)> {
    let s = s.rsplit('@').next()?;
    let (host, port) = match s.rsplit_once(':') {
        Some((h, p)) if !p.ends_with(']') => (h, p.parse().ok()?),
        _ => (s, port),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (!host.is_empty()).then(|| (host.to_string(), port))
}

/// Connects to the first allowed address of a name that answers; else the status the browser gets.
fn connect(host: &str, port: u16, allow: &Allow) -> Result<TcpStream, &'static str> {
    let found: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|_| "502 Bad Gateway")?
        .collect();
    let mut kept = found.into_iter().filter(|a| allow(*a)).peekable();
    if kept.peek().is_none() {
        return Err("403 Forbidden");
    }
    kept.take(4)
        .find_map(|a| TcpStream::connect_timeout(&a, CONNECT).ok())
        .ok_or("502 Bad Gateway")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_public_web_count_as_outside() {
        for ip in [
            "1.1.1.1",
            "93.184.216.34",
            "100.63.0.1",
            "172.32.0.1",
            "198.20.0.1",
            "2606:4700::1111",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
        ] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "127.9.9.9",
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.100.100.200",
            "192.0.0.170",
            "192.0.2.1",
            "198.18.0.1",
            "224.0.0.251",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::7f00:1",
            "fe80::1",
            "fc00::1",
            "fd12::1",
            "ff02::1",
            "2001:db8::1",
            "2001::1",
            "2002:7f00:1::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.0.1",
            "64:ff9b::c0a8:1",
            "64:ff9b:1::1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_device_beside_this_computer_is_not_outside() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(same_place(ip("5.5.5.5"), ip("5.5.5.5")));
        assert!(!same_place(ip("5.5.5.5"), ip("5.5.5.6")));
        assert!(same_place(ip("2606:1:2:3::5"), ip("2606:1:2:3:aa::9")));
        assert!(!same_place(ip("2606:1:2:3::5"), ip("2606:1:2:4::5")));
        assert!(near("127.0.0.1:80".parse().unwrap()));
    }

    #[test]
    fn a_proxy_request_is_sent_on_as_its_server_wants_it() {
        let w = where_to("GET http://a.org:81/x?y=1 HTTP/1.1\r\nHost: a.org:81\r\nProxy-Connection: keep-alive\r\nAccept: */*").unwrap();
        assert_eq!((w.host.as_str(), w.port), ("a.org", 81));
        assert_eq!(
            w.request.unwrap(),
            "GET /x?y=1 HTTP/1.1\r\nHost: a.org:81\r\nAccept: */*\r\nConnection: close\r\n\r\n"
        );
        let w = where_to("GET http://a.org?q HTTP/1.1").unwrap();
        assert!(w.request.unwrap().starts_with("GET /?q HTTP/1.1"));
        let w = where_to("CONNECT [2606::1]:443 HTTP/1.1").unwrap();
        assert_eq!((w.host.as_str(), w.port, w.request), ("2606::1", 443, None));
        assert_eq!(where_to("GET /x HTTP/1.1"), None);
        assert_eq!(where_to("GET ftp://a.org/ HTTP/1.1"), None);
        assert_eq!(where_to(""), None);
    }

    fn through(door: &Door, request: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn the_door_lets_through_only_to_allowed_addresses() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in server.incoming().flatten() {
                let mut s = s;
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
            }
        });
        let get = format!("GET http://127.0.0.1:{port}/ HTTP/1.1\r\nHost: x\r\n\r\n");
        let tunnel = format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n");
        let shut = Door::open(outside()).unwrap();
        assert!(through(&shut, &get).starts_with("HTTP/1.1 403"));
        assert!(through(&shut, &tunnel).starts_with("HTTP/1.1 403"));
        let open = Door::open(Arc::new(move |a: SocketAddr| a.port() == port)).unwrap();
        assert!(through(&open, &get).ends_with("\r\n\r\nhi"));
        let out = through(&open, &format!("{tunnel}GET / HTTP/1.1\r\n\r\n"));
        assert!(
            out.starts_with("HTTP/1.1 200 Connection Established") && out.ends_with("hi"),
            "{out}"
        );
    }
}
