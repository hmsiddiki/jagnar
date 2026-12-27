//! PLAN-SELF 1: a short live "About this Jagnar" text for the chats and the voice. Owner 2026-12-27: a chat on Windows,
//! asked to find the jagnar project on the Mac, said it could not use the Mac, though both are linked through the
//! account. The text names this machine, the user's linked machines (account devices and paired ones) with their state,
//! the main features, where settings live and how to reach another machine (the machine tools, mcp_machines.rs, and
//! `jagnar-master on <machine> run` as the fallback).
//!
//! Names only: no keys, tokens, addresses or emails ever go in (a machine name that carries one has it taken out).
//! Built once when a session starts, so the chat's instructions stay the same for its whole life (cache friendly).

use std::sync::{Arc, RwLock};

/// Whether a linked machine is reachable now, as far as this machine knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Online,
    Offline,
    Unknown,
}

/// One linked machine, as the brief names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub name: String,
    /// "desktop", "server" or "phone" ("" not known).
    pub kind: String,
    /// "Windows", "macOS", "Linux" or "" (not known).
    pub system: String,
    pub state: State,
    /// Its id for the machine tools (a server entry's or an account device's); never shown in the brief.
    pub id: String,
}

/// Whether a word looks like something that must never be shown: an email, an address (IP, URL, host:port), or a key
/// or token (long letters and digits mixed, or a known key start).
fn secret_like(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric());
    if w.is_empty() {
        return false;
    }
    let lower = w.to_lowercase();
    if word.contains('@') || word.contains("://") || lower.starts_with("www.") {
        return true;
    }
    // IPv4 (1.2.3.4, with or without a port) and IPv6 (many colons of hex).
    let dots = w.split('.').count();
    if dots >= 4
        && w.split(['.', ':'])
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    if w.matches(':').count() >= 2 && w.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
        return true;
    }
    // host:port
    if let Some((_, port)) = w.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    // A domain name (a dot and a known ending).
    if [
        ".com", ".net", ".org", ".io", ".dev", ".site", ".top", ".local", ".lan",
    ]
    .iter()
    .any(|end| lower.ends_with(end) && lower.len() > end.len())
    {
        return true;
    }
    for start in [
        "sk-",
        "sk_",
        "ghp_",
        "gho_",
        "github_pat_",
        "xox",
        "aiza",
        "eyj",
        "nvapi-",
        "pk_",
    ] {
        if lower.starts_with(start) && w.len() > start.len() + 6 {
            return true;
        }
    }
    let has_digit = w.chars().any(|c| c.is_ascii_digit());
    let has_alpha = w.chars().any(|c| c.is_ascii_alphabetic());
    w.len() >= 20 && has_digit && has_alpha
}

/// A machine name safe to show: words that look like addresses, emails or keys left out, double quotes made single
/// (a .cmd wrapper's command line cannot carry them), at most 40 characters. Empty when nothing is left.
pub fn clean_name(name: &str) -> String {
    let kept: Vec<String> = name
        .split_whitespace()
        .filter(|w| !secret_like(w))
        .map(|w| w.replace('"', "'"))
        .collect();
    let joined = kept.join(" ");
    joined
        .chars()
        .take(40)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The brief itself, from what is known. `program` is the path of the jagnar-master command on this machine ("" not
/// known); `machines` are the other linked machines (this one left out).
pub fn brief_text(this_name: &str, machines: &[Machine], program: &str) -> String {
    let this = match clean_name(this_name) {
        n if n.is_empty() => "this computer".to_string(),
        n => n,
    };
    let mut out = String::from("About this Jagnar (live, for you to know without searching):\n");
    out.push_str(&format!("- You run on: {this}.\n"));
    let listed: Vec<String> = machines
        .iter()
        .filter_map(|m| {
            let name = clean_name(&m.name);
            if name.is_empty() {
                return None;
            }
            let state = match m.state {
                State::Online => "online",
                State::Offline => "offline now",
                State::Unknown => "state not known",
            };
            let what: Vec<&str> = [m.system.as_str(), m.kind.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            let what = if what.is_empty() {
                String::new()
            } else {
                format!("{}, ", what.join(" "))
            };
            Some(format!("  - {name} ({what}{state})"))
        })
        .collect();
    if listed.is_empty() {
        out.push_str(
            "- Linked machines: none besides this one (or the list could not be read now).\n",
        );
    } else {
        out.push_str(
            "- The user's linked machines (signed in to the same Jagnar account, or paired with this one):\n",
        );
        for line in &listed {
            out.push_str(line);
            out.push('\n');
        }
    }
    let cmd = if program.trim().is_empty() || program.contains('"') {
        "jagnar-master".to_string()
    } else {
        format!("'{}'", program.trim())
    };
    out.push_str(&format!(
        "- Reaching another machine: use your Jagnar tools machines_list (names, online or not), machine_files (list, \
read and find files there, read-only) and machine_run (a shell command there; the user is asked first; PowerShell on \
Windows, the machine's own shell elsewhere). Without those tools, in a terminal here: {cmd} on <machine name> run \
'<command>' (quote a name with spaces; in a PowerShell terminal put & before the quoted program). That machine needs \
one project open in Jagnar. Never say a linked machine cannot be reached: try it (offline ones may answer too), and \
say what came back. Phones cannot run commands.\n"
    ));
    out.push_str(
        "- Features: plans run step by step (Plan view); the voice (Hey Jagnar) talks and works the computer; screen \
jobs work apps and websites; its own web search and reader; reminders and tasks (timed jobs); skills the user \
taught; the phone app (Android) follows chats and machines.\n",
    );
    out.push_str(
        "- Settings (gear button): Agents, Models and providers, Team, Servers, Memory, Tasks and reminders, Backups, \
Account, Layout, Appearance, Languages, Start-up, Notifications, Voice, Updates (Mac permissions on a Mac). Read \
them with your Jagnar tool settings_get (like voice.wake_name, voice.sign) and change one value with settings_set \
(the user is asked first; say the old and the new value). Keys and secrets are never read or shown: the user sets \
those in Settings.\n",
    );
    out.push_str(
        "- Questions about Jagnar itself (how to do something in it): ask your jagnar_help tool, never guess.",
    );
    out
}

type Source = Arc<dyn Fn() -> Option<String> + Send + Sync>;
static LIVE: RwLock<Option<Source>> = RwLock::new(None);

/// The master gives the way to build the brief from its live state (the last master started wins).
pub fn set_live(source: impl Fn() -> Option<String> + Send + Sync + 'static) {
    *LIVE.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(source));
}

/// The brief from the live state, or none when no master gave one (a session never fails for it).
pub fn live() -> Option<String> {
    let source = LIVE.read().unwrap_or_else(|e| e.into_inner()).clone()?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source()))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, kind: &str, system: &str, state: State) -> Machine {
        Machine {
            name: name.into(),
            kind: kind.into(),
            system: system.into(),
            state,
            id: String::new(),
        }
    }

    #[test]
    fn the_brief_lists_the_linked_machines_with_their_state_and_how_to_reach_them() {
        // Owner 2026-12-27: a chat on Windows said it could not use the Mac, though both are on the account.
        let text = brief_text(
            "Windows-PC",
            &[
                m("Mac-mini", "desktop", "macOS", State::Online),
                m("neel-X390", "desktop", "Linux", State::Offline),
                m("Pixel 8", "phone", "Android", State::Unknown),
            ],
            "/usr/local/bin/jagnar-master",
        );
        assert!(text.contains("You run on: Windows-PC."), "{text}");
        assert!(text.contains("Mac-mini (macOS desktop, online)"), "{text}");
        assert!(
            text.contains("neel-X390 (Linux desktop, offline now)"),
            "{text}"
        );
        assert!(
            text.contains("Pixel 8 (Android phone, state not known)"),
            "{text}"
        );
        assert!(
            text.contains("'/usr/local/bin/jagnar-master' on <machine name> run"),
            "{text}"
        );
        assert!(text.contains("Never say a linked machine cannot be reached"));
        // PLAN-SELF 2 (owner 2026-12-27): the tools first, the terminal command as the fallback.
        let tools = text.find("machines_list").unwrap();
        assert!(text.contains("machine_files") && text.contains("machine_run"));
        assert!(
            tools < text.find("on <machine name> run").unwrap(),
            "{text}"
        );
        assert!(text.contains("PowerShell"));
        assert!(text.contains("jagnar_help"));
        assert!(text.contains("put & before the quoted program"));
        for part in [
            "Hey Jagnar",
            "Plan view",
            "web search",
            "reminders",
            "skills",
            "phone app",
            "Voice",
            "Account",
        ] {
            assert!(text.contains(part), "{part}");
        }
        // Short, and carried by a .cmd wrapper's command line.
        assert!(text.lines().count() <= 25, "{}", text.lines().count());
        assert!(!text.contains('"'));
    }

    #[test]
    fn no_key_token_address_or_email_ever_shows_even_in_odd_names() {
        // Owner 2026-12-27: names only; a server's name may be its ssh address.
        let odd = [
            m("neel@192.168.0.230", "server", "", State::Online),
            m("Box 10.0.0.5:22", "server", "", State::Offline),
            m("vm fe80::1ff:fe23:4567:890a", "server", "", State::Unknown),
            m(
                "key sk-ant-abcdefghijklmnop123",
                "desktop",
                "",
                State::Online,
            ),
            m(
                "tok ghp_ABCDEFGHIJ0123456789xyz",
                "desktop",
                "",
                State::Online,
            ),
            m("relay.qanuvi.com", "server", "", State::Online),
            m("wss://relay.example.net", "server", "", State::Online),
            m("say \"hi\"", "desktop", "", State::Online),
        ];
        let text = brief_text("me owner@example.com", &odd, "");
        for bad in [
            "@",
            "192.168",
            "10.0.0.5",
            "fe80",
            "sk-ant",
            "ghp_",
            "qanuvi.com",
            "://",
            "example",
            "\"",
        ] {
            assert!(!text.contains(bad), "{bad} in {text}");
        }
        // What is left of a name stays; a name with nothing left is not listed.
        assert!(text.contains("You run on: me."), "{text}");
        assert!(text.contains("Box (server, offline now)"), "{text}");
        assert!(text.contains("say 'hi'"), "{text}");
        assert!(
            !text.contains("  - (") && !text.contains("  -  ("),
            "{text}"
        );
        assert!(text.contains("jagnar-master on <machine name> run"));
    }

    #[test]
    fn no_linked_machines_is_said_plainly() {
        let text = brief_text("", &[], "");
        assert!(text.contains("You run on: this computer."));
        assert!(text.contains("Linked machines: none besides this one"));
        // Machines that only had unsafe names count as none.
        let text = brief_text("Mac", &[m("10.1.2.3", "server", "", State::Online)], "");
        assert!(
            text.contains("Linked machines: none besides this one"),
            "{text}"
        );
    }

    #[test]
    fn ordinary_names_are_kept_as_they_are() {
        for name in [
            "Neel's Mac mini",
            "Windows-PC",
            "neel-X390",
            "basevm376",
            "Pixel 8 Pro",
        ] {
            assert_eq!(clean_name(name), name);
        }
    }
}
