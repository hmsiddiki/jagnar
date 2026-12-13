//! Grants and grant requests for processes name stable things, never a process number (which is reused and often gone
//! by the time the owner answers): the program, the port it listens on, a piece of its command line, or "the test
//! servers this run started". Also the closed list of breadths a reply may give a grant beyond the thing asked.
//!
//! The target words of a process grant:
//! - `php.exe port 8765`: that program listening on that port, whatever its number;
//! - `node cmd artisan serve`: that program with those words in its command line (no port to name);
//! - `php.exe`: that program by name alone (`taskkill /IM php.exe`);
//! - `test servers started by this run`: any local test server the run itself started.

use crate::own_process::ProcInfo;

/// The target of a grant to stop any local test server the run started.
pub const OWN_SERVERS: &str = "test servers started by this run";
/// The target of a grant to write to the run's own copy site.
pub const OWN_SITE: &str = "the run's own copy site";

/// What a grant's words name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pattern {
    pub name: Option<String>,
    pub port: Option<u16>,
    pub cmd: Option<String>,
    /// The test servers this run started.
    pub own: bool,
}

/// A program name without its folder and `.exe`, lower case, for comparing.
pub fn base_name(n: &str) -> String {
    let n = n.trim().trim_matches(['"', '\'']);
    let n = n.rsplit(['/', '\\']).next().unwrap_or(n).to_lowercase();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

/// A target read into what it names.
pub fn parse(target: &str) -> Pattern {
    let t = target.trim();
    if t.eq_ignore_ascii_case(OWN_SERVERS) {
        return Pattern {
            own: true,
            ..Default::default()
        };
    }
    let (head, cmd) = match t.split_once(" cmd ") {
        Some((h, c)) => (
            h.trim(),
            Some(c.trim().to_string()).filter(|c| !c.is_empty()),
        ),
        None => (t, None),
    };
    let (name, port) = match head.rsplit_once(" port ") {
        Some((n, p)) => match p.trim().parse::<u16>() {
            Ok(p) => (n.trim(), Some(p)),
            Err(_) => (head, None),
        },
        None => (head, None),
    };
    Pattern {
        name: Some(name.to_string()).filter(|n| !n.is_empty()),
        port,
        cmd,
        own: false,
    }
}

/// The target words that name a running process by what it is.
pub fn words_for(i: &ProcInfo) -> String {
    match i.ports.first() {
        Some(p) => format!("{} port {p}", i.name),
        None => {
            // The command line after the program itself, short.
            let rest = i
                .cmdline
                .trim()
                .split_once(char::is_whitespace)
                .map(|(_, r)| r.trim())
                .unwrap_or("");
            let rest: String = rest.chars().take(60).collect();
            if rest.is_empty() {
                i.name.clone()
            } else {
                format!("{} cmd {}", i.name, rest.trim())
            }
        }
    }
}

impl Pattern {
    /// Whether a running process is what the words name.
    pub fn matches_info(&self, i: &ProcInfo) -> bool {
        if self.own {
            return false;
        }
        let Some(name) = &self.name else { return false };
        base_name(name) == base_name(&i.name)
            && self.port.is_none_or(|p| i.ports.contains(&p))
            && self
                .cmd
                .as_ref()
                .is_none_or(|c| i.cmdline.contains(c.as_str()))
    }

    /// Whether the words of a stop command (`php -S 127.0.0.1:8765`, `php.exe`, `$(lsof -t -i:8765)`) are what this
    /// names. A program named alone is covered only by a grant that names it alone.
    pub fn matches_words(&self, w: &str) -> bool {
        if self.own {
            return false;
        }
        let w = w.trim().trim_matches(['"', '\'']);
        let Some(name) = &self.name else { return false };
        if self.port.is_none() && self.cmd.is_none() {
            return !w.contains(char::is_whitespace) && base_name(w) == base_name(name);
        }
        if (w.starts_with("$(") || w.starts_with('`')) && w.contains("lsof") {
            return self.port.is_some_and(|p| ports_in(w) == vec![p]);
        }
        let first = w.split_whitespace().next().unwrap_or("");
        if base_name(first) != base_name(name) {
            return false;
        }
        self.port.is_none_or(|p| ports_in(w).contains(&p))
            && self.cmd.as_ref().is_none_or(|c| w.contains(c.as_str()))
    }
}

/// The ports a stop command's words name (`:8765`, a bare number after `-i` or `-p`).
fn ports_in(w: &str) -> Vec<u16> {
    let mut out: Vec<u16> = w
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| n.len() >= 2 && n.len() <= 5)
        .filter_map(|n| n.parse().ok())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A local test server by what it is (the words that started it are in its command line, or it listens on the
/// loopback by a development server's program).
pub fn looks_like_test_server(i: &ProcInfo) -> bool {
    !super::commands::parse(&i.cmdline).servers.is_empty()
        || (!i.ports.is_empty()
            && (i.cmdline.contains("127.0.0.1") || i.cmdline.contains("localhost")))
}

/// How much further than the thing asked a reply may reach: a closed list, each one a fixed grant. A word the model
/// invents is not on it, so nothing broader than these (and never the never-list) can come out of a reply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Breadth {
    OwnServers,
    OwnSite,
}

impl Breadth {
    pub fn parse(s: &str) -> Option<Breadth> {
        match s.trim().to_lowercase().as_str() {
            "own_servers" => Some(Breadth::OwnServers),
            "own_site" => Some(Breadth::OwnSite),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Breadth::OwnServers => "own_servers",
            Breadth::OwnSite => "own_site",
        }
    }

    /// The grant it stands for: kind, target, action.
    pub fn grant(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Breadth::OwnServers => ("process", OWN_SERVERS, "stop"),
            Breadth::OwnSite => ("url", OWN_SITE, "write"),
        }
    }

    pub fn words(self) -> String {
        let (k, t, a) = self.grant();
        format!("{a} {k} {t}")
    }
}

/// The breadths a reading named, in its order, each once; names not on the list are dropped.
pub fn breadths(names: &[String]) -> Vec<Breadth> {
    let mut out: Vec<Breadth> = Vec::new();
    for n in names {
        if let Some(b) = Breadth::parse(n)
            && !out.contains(&b)
        {
            out.push(b);
        }
    }
    out
}
