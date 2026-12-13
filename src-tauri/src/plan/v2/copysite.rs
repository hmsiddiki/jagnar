//! Url and page checks (and addresses inside command checks, F49) in a copy-first run (Zorin 2026-12-10, bank plan b4 static-site): the steps work in the
//! sibling folder `<project>-jagnar-copy`, but a check's address names the original project's site, so it would check
//! the untouched original. The runner finds where the copy is served and checks there:
//! - under a shared web root (WNMP's www, say: the project at http://host/<name>/), the copy is the sibling path
//!   http://host/<name>-jagnar-copy/, used once one GET of a probe file written in the copy proves it;
//! - else, when the server on the check's local port serves the original folder, the runner serves the copy itself on
//!   a free local port (`static_server.rs`) until the run ends.
//!
//! Each address moved is one timeline line (from what address to what address, and why); the step's packet tells its
//! agent the copy's address. A run not on a copy moves nothing.

use crate::plan::env::RunEnv;
use crate::static_server::StaticServer;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The timeline line for a check address moved to the copy (data: `from`, `to`).
pub const EVENT: &str = "check_url_for_copy";
pub const SERVER_STARTED_EVENT: &str = "copy_server_started";
pub const SERVER_STOPPED_EVENT: &str = "copy_server_stopped";

/// One address moved to the copy: every check address under `from` goes under `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub from: String,
    pub to: String,
    /// Why, in a sentence (the timeline line's reason).
    pub why: String,
    /// The runner's own server for the copy: its port and folder (None under a shared web root).
    pub served: Option<(u16, PathBuf)>,
}

/// `url` with its start moved by the first of `moves` (from, to) it is under; unchanged when it is under none.
pub fn rewrite(moves: &[(String, String)], url: &str) -> String {
    for (from, to) in moves {
        if let Some(rest) = url.strip_prefix(from.as_str())
            && (rest.is_empty() || rest.starts_with(['/', '?', '#']))
        {
            return format!("{to}{rest}");
        }
    }
    url.to_string()
}

/// A character that may go on an address's host, port or path part (so `http://127.0.0.1:4300` is not the start of
/// `http://127.0.0.1:43001` and `http://localhost/bakery` is not the start of `http://localhost/bakery2`).
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '%' | '~')
}

/// The web addresses written in a command (F49, Zorin b4: a check `curl -fsS http://127.0.0.1:4300/ | grep ...`).
pub fn urls_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = text[at..].find("http").map(|i| i + at) {
        let rest = &text[i..];
        let start = rest.starts_with("http://") || rest.starts_with("https://");
        let before = text[..i].chars().next_back();
        let end = rest
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '`' | ')' | '(' | '<' | '>' | '|' | ';' | '&' | '\\' | '$'
                    )
            })
            .unwrap_or(rest.len());
        if start && !before.is_some_and(|c| c.is_ascii_alphanumeric()) {
            out.push(rest[..end].to_string());
        }
        at = i + end.max(4);
    }
    out
}

/// A command with every address in it moved by `moves` (F49): an address goes only when it is under a move's start
/// (the next character is not part of a host, port or path name).
pub fn rewrite_text(moves: &[(String, String)], text: &str) -> String {
    let mut t = text.to_string();
    for (from, to) in moves {
        let mut out = String::with_capacity(t.len());
        let mut rest = t.as_str();
        while let Some(i) = rest.find(from.as_str()) {
            let after = &rest[i + from.len()..];
            out.push_str(&rest[..i]);
            if after.chars().next().is_some_and(name_char) {
                out.push_str(from);
            } else {
                out.push_str(to);
            }
            rest = after;
        }
        out.push_str(rest);
        t = out;
    }
    t
}

/// The scheme with host and port of an address (`http://localhost:8080`), its port, and the path after it.
fn split(url: &str) -> Option<(String, u16, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    if host.is_empty() {
        return None;
    }
    let port = match host.rsplit_once(':') {
        Some((_, p)) if !p.ends_with(']') => p.parse().ok()?,
        _ if scheme.eq_ignore_ascii_case("https") => 443,
        _ => 80,
    };
    Some((format!("{scheme}://{host}"), port, path.to_string()))
}

fn local_host(origin: &str) -> bool {
    let host = origin.split_once("://").map(|(_, h)| h).unwrap_or(origin);
    let host = match host.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]"
    )
}

fn get(url: &str) -> Option<String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    agent.get(url).call().ok()?.body_mut().read_to_string().ok()
}

/// What a copy-first run moved so far, and the servers it started for the copy (stopped when this is dropped).
pub struct CopySite {
    real: PathBuf,
    copy: PathBuf,
    /// Addresses (scheme, host and port) already looked at, whether or not they moved.
    tried: HashSet<String>,
    pub moved: Vec<Moved>,
    servers: Vec<StaticServer>,
}

impl CopySite {
    pub fn new(real: &Path, copy: &Path) -> CopySite {
        CopySite {
            real: real.to_path_buf(),
            copy: copy.to_path_buf(),
            tried: HashSet::new(),
            moved: Vec::new(),
            servers: Vec::new(),
        }
    }

    /// The (from, to) pairs to rewrite check addresses with.
    pub fn moves(&self) -> Vec<(String, String)> {
        self.moved
            .iter()
            .map(|m| (m.from.clone(), m.to.clone()))
            .collect()
    }

    /// Looks once at each new address among `urls` and answers what it moved for them (new ones only).
    pub fn find(&mut self, urls: &[String], env: &dyn RunEnv) -> Vec<Moved> {
        let mut out = Vec::new();
        for u in urls {
            let Some((origin, port, path)) = split(u.trim()) else {
                continue;
            };
            if rewrite(&self.moves(), u) != *u || !self.tried.insert(origin.clone()) {
                continue;
            }
            let found = self
                .sibling_path(&origin, &path)
                .or_else(|| self.own_server(&origin, port, env));
            if let Some(m) = found {
                self.moved.push(m.clone());
                out.push(m);
            }
        }
        out
    }

    /// A shared web root: the address's first path part is the project's folder name and the copy's folder name
    /// beside it answers with a probe file written in the copy (removed again at once).
    fn sibling_path(&self, origin: &str, path: &str) -> Option<Moved> {
        let name = self.real.file_name()?.to_string_lossy().to_string();
        let copy_name = self.copy.file_name()?.to_string_lossy().to_string();
        let first = path.trim_start_matches('/').split(['/', '?', '#']).next()?;
        if !first.eq_ignore_ascii_case(&name) {
            return None;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let token = format!("jagnar copy probe {stamp}");
        let probe = format!("jagnar-probe-{stamp}.txt");
        std::fs::write(self.copy.join(&probe), &token).ok()?;
        let to = format!("{origin}/{copy_name}");
        let answered = get(&format!("{to}/{probe}"));
        let _ = std::fs::remove_file(self.copy.join(&probe));
        if !answered?.contains(&token) {
            return None;
        }
        let from = format!("{origin}/{first}");
        Some(Moved {
            why: format!(
                "url checks: {from}/ serves the original project and its run copy answers beside it at {to}/ on the \
                 same web server (one GET of a probe file in the copy proved it), so this run checks the copy's \
                 pages there"
            ),
            from,
            to,
            served: None,
        })
    }

    /// The server on a local port serves the original folder (its working folder or a folder on its command line):
    /// the runner serves the same folder of the copy on a free local port.
    fn own_server(&mut self, origin: &str, port: u16, env: &dyn RunEnv) -> Option<Moved> {
        if !local_host(origin) {
            return None;
        }
        let by = env.server_on_port(port)?;
        let cwd = by.cwd.clone();
        let named = by.command.iter().skip(1).filter_map(|a| {
            let p = Path::new(a);
            let p = match &cwd {
                Some(c) if p.is_relative() => c.join(p),
                _ => p.to_path_buf(),
            };
            p.is_dir().then_some(p)
        });
        let folder = named
            .chain(cwd.clone())
            .find(|f| f.starts_with(&self.real))?;
        let inner = folder.strip_prefix(&self.real).ok()?.to_path_buf();
        let dir = self.copy.join(&inner);
        if !dir.is_dir() {
            return None;
        }
        let srv = StaticServer::start(&dir).ok()?;
        let p = srv.port();
        self.servers.push(srv);
        let to = format!("http://127.0.0.1:{p}");
        Some(Moved {
            why: format!(
                "url checks: the server on port {port} serves the original folder {}, not this run's copy, so the \
                 runner serves the copy's {} on port {p} until the run ends and checks the copy's pages there",
                folder.display(),
                dir.display()
            ),
            from: origin.to_string(),
            to,
            served: Some((p, dir)),
        })
    }

    /// Stops the runner's servers for the copy; answers the ports they used.
    pub fn stop(&mut self) -> Vec<u16> {
        let mut ports = Vec::new();
        for mut s in self.servers.drain(..) {
            ports.push(s.port());
            s.stop();
        }
        ports
    }
}

/// What a step's agent is told about one moved address (its packet).
pub fn note(from: &str, to: &str) -> String {
    format!(
        "This run works on a copy: the pages of the original project at {from}/ are served from the copy at {to}/. \
         Open and test your work at {to}/ (the runner checks there); {from}/ still shows the untouched original."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_move_only_under_their_start() {
        let m = vec![(
            "http://localhost/bakery".to_string(),
            "http://localhost/bakery-jagnar-copy".to_string(),
        )];
        assert_eq!(
            rewrite(&m, "http://localhost/bakery/menu.html?x=1"),
            "http://localhost/bakery-jagnar-copy/menu.html?x=1"
        );
        assert_eq!(
            rewrite(&m, "http://localhost/bakery"),
            "http://localhost/bakery-jagnar-copy"
        );
        assert_eq!(
            rewrite(&m, "http://localhost/bakery2/"),
            "http://localhost/bakery2/"
        );
        assert_eq!(
            split("http://127.0.0.1:4300/menu.html"),
            Some(("http://127.0.0.1:4300".into(), 4300, "/menu.html".into()))
        );
        assert_eq!(
            split("http://localhost"),
            Some(("http://localhost".into(), 80, String::new()))
        );
        assert!(local_host("http://localhost:8080") && !local_host("https://example.com"));
    }

    #[test]
    fn f49_addresses_inside_a_command_are_found_and_moved() {
        let cmd = "p=$(curl -fsS http://127.0.0.1:4300/) && m=$(curl -fsS 'http://127.0.0.1:4300/menu.html') \
                   && curl http://127.0.0.1:43001/x && echo shttp://no";
        assert_eq!(
            urls_in(cmd),
            vec![
                "http://127.0.0.1:4300/",
                "http://127.0.0.1:4300/menu.html",
                "http://127.0.0.1:43001/x"
            ]
        );
        let m = vec![(
            "http://127.0.0.1:4300".to_string(),
            "http://127.0.0.1:5123".to_string(),
        )];
        assert_eq!(
            rewrite_text(&m, cmd),
            "p=$(curl -fsS http://127.0.0.1:5123/) && m=$(curl -fsS 'http://127.0.0.1:5123/menu.html') \
                   && curl http://127.0.0.1:43001/x && echo shttp://no"
        );
        let m = vec![(
            "http://localhost/bakery".to_string(),
            "http://localhost/bakery-jagnar-copy".to_string(),
        )];
        assert_eq!(
            rewrite_text(
                &m,
                "curl http://localhost/bakery && curl http://localhost/bakery2/"
            ),
            "curl http://localhost/bakery-jagnar-copy && curl http://localhost/bakery2/"
        );
    }
}
