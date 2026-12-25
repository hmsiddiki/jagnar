//! Signing in to Jagnar with the central Jagnar account at jagnar.com (Milestone 19; the site runs on Qlopy and offers
//! Google, Microsoft or GitHub sign-in there): OAuth 2.0 authorization code with PKCE, the way an app
//! on a computer should (RFC 8252). The site's own sign-in page opens in the user's browser (with its two-factor step,
//! if the site has one); Jagnar never sees the password. The short-lived access token lives only in memory.
//!
//! Each machine has its own account (migration M2): the sign-in is kept by the machine it belongs to, in that
//! machine's store (the system's credential store in a desktop build; in a server build, `account-sign-in.json` in its
//! data folder, readable by its own user only, never copied into backups). A browser sign-in for a master is split in
//! three: the master makes the PKCE verifier and the sign-in address (`begin`), the window opens the address in the
//! browser on its own computer and catches the answer on 127.0.0.1 (`catch_code`), and hands the one-time code to the
//! master, which alone trades it for tokens (`finish`). A server can also sign in with an application password made
//! on the site (`jagnar-master login`), sent as HTTP Basic, the way the site's REST API takes them.

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The fixed loopback address Jagnar listens on for the site's answer. Qlopy matches redirect addresses exactly, so this
/// is the address to register for the Jagnar app on the site (Settings > API > Apps).
pub const REDIRECT_PORT: u16 = 47213;
pub const REDIRECT: &str = "http://127.0.0.1:47213/callback";
/// The central account site and Jagnar's app id registered there (jagnar.com, Settings > API > Apps, "Jagnar",
/// 2026-11-29; public: apps prove themselves with PKCE, there is no client secret).
pub const HOME_SITE: &str = "https://jagnar.com";
pub const CLIENT_ID: &str = "qpc_ca8ec4dbb69092df";
/// A server build's kept sign-ins, in its data folder.
pub const KEPT_FILE: &str = "account-sign-in.json";

/// The account site and app id: jagnar.com, or a test site given in JAGNAR_ACCOUNT_SITE (and JAGNAR_ACCOUNT_CLIENT),
/// for trying the sign-in against a local copy of the site.
pub fn home() -> (String, String) {
    let site = std::env::var("JAGNAR_ACCOUNT_SITE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| HOME_SITE.into());
    let client = std::env::var("JAGNAR_ACCOUNT_CLIENT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| CLIENT_ID.into());
    (site, client)
}
const SCOPES: &str = "users:read";
const WAIT: Duration = Duration::from_secs(300);

/// A random string from an alphabet (for the PKCE verifier and the state).
pub(crate) fn random(len: usize) -> Result<String, String> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect())
}

/// The PKCE challenge for a verifier: base64url(SHA-256(verifier)) without padding.
pub fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The site's address, checked: https, or http only for this computer (a local test site).
pub fn site_url(raw: &str) -> Result<String, String> {
    let u = raw.trim().trim_end_matches('/');
    let lower = u.to_ascii_lowercase();
    let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
        .iter()
        .any(|p| {
            lower == *p
                || lower.starts_with(&format!("{p}/"))
                || lower.starts_with(&format!("{p}:"))
        });
    let ok = (lower.starts_with("https://") && u.len() > 8 || local)
        && u.len() <= 300
        && !u
            .chars()
            .any(|c| c.is_whitespace() || "\"<>\\#?".contains(c));
    if ok {
        Ok(u.to_string())
    } else {
        Err(
            "The site's address must start with https:// (or be http://localhost for a test site)."
                .into(),
        )
    }
}

pub(crate) fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// The query parameters of a request line like "GET /callback?code=..&state=.. HTTP/1.1".
pub fn query_of(request_line: &str) -> Vec<(String, String)> {
    let target = request_line.split_whitespace().nth(1).unwrap_or("");
    let q = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (dec(k), dec(v))
        })
        .collect()
}

/// The authorize page address for a sign-in that comes back to `redirect`.
pub fn authorize_url(
    site: &str,
    client_id: &str,
    redirect: &str,
    state: &str,
    challenge: &str,
) -> String {
    format!(
        "{site}/api/qlopy/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        enc(client_id),
        enc(redirect),
        enc(SCOPES),
        enc(state),
        enc(challenge)
    )
}

#[derive(Debug, Clone, Deserialize)]
struct Tokens {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
    refresh_token: String,
}

/// Who is signed in (shown in the app), and how: "browser" (the site's sign-in page) or "password" (an application
/// password given to `jagnar-master login`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Account {
    pub site: String,
    pub user_id: String,
    pub name: String,
    pub email: String,
    pub via: String,
}

/// PLAN-ACCOUNT-DEVICES 12: the account's two-step sign-in as the site tells it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoStep {
    pub on: bool,
    /// Unused backup codes (0 while off).
    pub backup_left: u64,
    /// The site's page to turn it on or off.
    pub manage: String,
}

/// A browser sign-in begun on this machine: the address the window opens, and the state its answer must carry.
#[derive(Debug, Clone, Serialize)]
pub struct Begun {
    pub url: String,
    pub state: String,
}

/// A kept sign-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Kept {
    /// From the browser: the one-use refresh token, and the access token it last gave with when that runs out (unix
    /// seconds). Every process of the machine (the app, its window and chat helpers, a test build beside it) reads
    /// the same kept sign-in; before, each kept its access token only in memory, so one renewal made all the others
    /// renew in turn (about 215 renewals an hour on the Mac instead of about 8), and every renewal is a chance to
    /// lose the sign-in.
    Browser {
        refresh: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        access: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        until: u64,
    },
    /// An application password made on the site, with the login name it belongs to.
    Password { login: String, password: String },
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// How long an access token is used: 30 s before the site's end, or half of a very short one.
fn pass_life(expires_in: u64) -> u64 {
    if expires_in > 60 {
        expires_in - 30
    } else {
        (expires_in / 2).max(1)
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Kept {
    /// A browser sign-in as the site just gave it, with its access token kept for the machine's other processes.
    fn browser(tokens: &Tokens) -> Kept {
        Kept::Browser {
            refresh: tokens.refresh_token.clone(),
            access: tokens.access_token.clone(),
            until: unix_now() + pass_life(tokens.expires_in),
        }
    }

    /// A kept text: JSON, or a bare refresh token (how This PC kept it before M2).
    fn read(text: &str) -> Option<Kept> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        serde_json::from_str(t).ok().or_else(|| {
            (!t.starts_with('{')).then(|| Kept::Browser {
                refresh: t.to_string(),
                access: String::new(),
                until: 0,
            })
        })
    }

    fn via(&self) -> &'static str {
        match self {
            Kept::Browser { .. } => "browser",
            Kept::Password { .. } => "password",
        }
    }
}

/// A secret store the app hands in (the phone: the Android Keystore through the app), keyed by site. It holds the
/// kept sign-in as text; it must keep each write before returning, as a renewed refresh token is one-use.
pub trait KeptStore: Send + Sync {
    fn read(&self, site: &str) -> Option<String>;
    fn write(&self, site: &str, text: &str) -> Result<(), String>;
    fn delete(&self, site: &str) -> Result<(), String>;
}

/// Where a machine keeps its sign-in.
enum Keep {
    /// The system's credential store, under `<prefix><site>`.
    #[cfg(feature = "desktop")]
    Store(String),
    /// A file of the machine's own, readable by its user only (a server build; a desktop build only in tests).
    #[cfg_attr(any(phone_core, all(feature = "desktop", not(test))), allow(dead_code))]
    File(PathBuf),
    /// A store the app hands in (the phone).
    #[cfg_attr(not(any(phone_core, test)), allow(dead_code))]
    Given(Box<dyn KeptStore>),
}

impl Keep {
    /// The store item's name (mk1: through secrets::store, so a Mac keeps it in its secrets file).
    #[cfg(feature = "desktop")]
    fn entry(prefix: &str, site: &str) -> String {
        format!("{prefix}{site}")
    }

    fn all(file: &Path) -> BTreeMap<String, Kept> {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save_all(file: &Path, all: &BTreeMap<String, Kept>) -> Result<(), String> {
        if all.is_empty() {
            return match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
        let tmp = file.with_extension("json.new");
        let _ = std::fs::remove_file(&tmp);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(text.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&tmp, file).map_err(|e| e.to_string())
    }

    /// rn2: the file every process that renews this sign-in locks first. The app, its core, its connection server and
    /// a test build beside it all keep one sign-in (one credential store item); the in-process lock alone let two of
    /// them renew with the same one-use token, and the site ended the sign-in as a stolen copy (owner, 2026-12-06).
    fn renew_lock_file(&self) -> PathBuf {
        match self {
            #[cfg(feature = "desktop")]
            Keep::Store(_) => {
                let who = std::env::var("USERNAME")
                    .or_else(|_| std::env::var("USER"))
                    .unwrap_or_default();
                std::env::temp_dir().join(format!("jagnar-account-renew-{who}.lock"))
            }
            Keep::File(file) => file.with_extension("renew.lock"),
            Keep::Given(_) => PathBuf::new(),
        }
    }

    /// Holds the renewal lock across processes until dropped; `None` when the lock file cannot be made (the
    /// in-process lock still holds; a store the app hands in has one process only).
    fn renew_lock(&self) -> Option<std::fs::File> {
        if matches!(self, Keep::Given(_)) {
            return None;
        }
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.renew_lock_file())
            .ok()?;
        f.lock().ok()?;
        Some(f)
    }

    fn read(&self, site: &str) -> Option<Kept> {
        match self {
            #[cfg(feature = "desktop")]
            Keep::Store(prefix) => {
                Kept::read(&crate::secrets::store::read(&Self::entry(prefix, site))?)
            }
            Keep::File(file) => Self::all(file).remove(site),
            Keep::Given(store) => Kept::read(&store.read(site)?),
        }
    }

    fn write(&self, site: &str, kept: &Kept) -> Result<(), String> {
        match self {
            #[cfg(feature = "desktop")]
            Keep::Store(prefix) => crate::secrets::store::write(
                &Self::entry(prefix, site),
                &serde_json::to_string(kept).map_err(|e| e.to_string())?,
            ),
            Keep::File(file) => {
                let mut all = Self::all(file);
                all.insert(site.to_string(), kept.clone());
                Self::save_all(file, &all)
            }
            Keep::Given(store) => store.write(
                site,
                &serde_json::to_string(kept).map_err(|e| e.to_string())?,
            ),
        }
    }

    fn forget(&self, site: &str) -> Result<(), String> {
        match self {
            #[cfg(feature = "desktop")]
            Keep::Store(prefix) => crate::secrets::store::delete(&Self::entry(prefix, site)),
            Keep::File(file) => {
                let mut all = Self::all(file);
                if all.remove(site).is_none() {
                    return Ok(());
                }
                Self::save_all(file, &all)
            }
            Keep::Given(store) => store.delete(site),
        }
    }
}

struct Session {
    site: String,
    /// The refresh token kept with it: when the kept sign-in changes (signed out, or `jagnar-master login` while the
    /// service runs), this session is not used any more.
    refresh: String,
    access: String,
    /// Unix seconds: `Instant` stands still while a phone or laptop sleeps, so a pass that had run out looked good.
    until: u64,
}

/// A browser sign-in waiting for its code.
struct Pending {
    site: String,
    client_id: String,
    /// Where the site sends the code (the token trade must name the same address).
    redirect: String,
    state: String,
    verifier: String,
    at: Instant,
}

/// rt1: renewals of a sign-in, one at a time in this program (every Accounts shares the kept token).
static REFRESHING: Mutex<()> = Mutex::new(());

pub struct Accounts {
    keep: Keep,
    session: Mutex<Option<Session>>,
    pending: Mutex<Option<Pending>>,
    /// Set to stop waiting for a sign-in (the user pressed Cancel; the window's own wait).
    cancel: std::sync::atomic::AtomicBool,
}

/// The account site's HTTP client. It trusts what the system trusts (its certificate store), so a site behind a
/// company's or a developer's own certificate authority works as it does in the browser. The phone trusts the public
/// roots built in (the system's verifier there needs the Android runtime handed in first).
pub(crate) fn agent() -> ureq::Agent {
    #[cfg(not(phone_core))]
    let roots = ureq::tls::RootCerts::PlatformVerifier;
    #[cfg(phone_core)]
    let roots = ureq::tls::RootCerts::WebPki;
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build())
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build(),
    )
}

fn post_form(url: &str, form: &[(&str, &str)]) -> Result<(u16, Value), String> {
    let mut res = agent()
        .post(url)
        .send_form(form.iter().copied())
        .map_err(|e| format!("The site could not be reached: {e}"))?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().unwrap_or_default();
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// One line in master.log when the site ends this machine's sign-in, so a sign-out can be traced afterwards: when,
/// which call, the site's answer, and which program (the installed app and a test build share one kept sign-in).
/// Never a token.
fn signed_out_note(site: &str, call: &str, status: u16, why: &str) {
    eprintln!("{}", signed_out_line(site, call, status, why));
}

fn signed_out_line(site: &str, call: &str, status: u16, why: &str) -> String {
    let program = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    format!(
        "{} Account: the site {site} ended this sign-in at {call} ({status}: {why}); the kept sign-in was removed. \
         Program {program}, process {}.",
        // Not crate::store: the phone's core compiles this file without it.
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        std::process::id()
    )
}

fn token_error(v: &Value) -> String {
    let e = v["error_description"]
        .as_str()
        .or(v["message"].as_str())
        .or(v["error"].as_str())
        .unwrap_or("The site refused the sign-in.");
    e.to_string()
}

/// The HTTP Basic header for an application password.
fn basic(login: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{login}:{password}"))
    )
}

/// Takes this computer's loopback address the site answers on.
fn listen() -> Result<TcpListener, String> {
    TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|_| {
        format!("Port {REDIRECT_PORT} on this device is in use; close what uses it and try again.")
    })
}

/// The code in the site's answer (the query of the redirect address), checked against the sign-in's state.
fn code_in(q: &[(String, String)], state: &str) -> Result<String, String> {
    let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    if get("state").as_deref() != Some(state) {
        Err("The answer did not belong to this sign-in.".into())
    } else if let Some(err) = get("error") {
        Err(get("error_description").unwrap_or(err))
    } else {
        get("code")
            .filter(|c| !c.is_empty())
            .ok_or_else(|| "The site sent no code.".into())
    }
}

/// The code in the app link the site sent the browser to (the phone: Android hands the link to the app, which a
/// loopback address cannot be, as Android freezes an app behind the browser), checked against the state.
pub fn code_from_link(link: &str, state: &str) -> Result<String, String> {
    code_in(&query_of(&format!("GET {}", link.trim())), state)
}

/// The page the browser shows after the loopback answer.
fn answer(stream: &mut std::net::TcpStream, title: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title><body style=\"font:16px system-ui;background:#141416;color:#e6e6e6;display:grid;place-items:center;height:90vh\"><div><h2>{title}</h2><p>You can close this tab and go back to Jagnar.</p></div>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
}

/// Waits for the browser to come back to the loopback address with the code (checks the state).
fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    cancel: &std::sync::atomic::AtomicBool,
    done: &str,
) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + WAIT;
    loop {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("Sign-in cancelled.".into());
        }
        if Instant::now() > deadline {
            return Err("The sign-in was not finished within 5 minutes.".into());
        }
        let (mut stream, _) = match listener.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let _ = BufReader::new(&stream).read_line(&mut line);
        if !line.starts_with("GET /callback") {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        }
        let q = query_of(&line);
        let outcome = code_in(&q, state);
        let title = match &outcome {
            Ok(_) => done,
            Err(_) if q.iter().any(|(n, _)| n == "error") => "Sign-in cancelled",
            Err(_) => "Sign-in not accepted",
        };
        answer(&mut stream, title);
        return outcome;
    }
}

impl Accounts {
    fn with(keep: Keep) -> Self {
        Self {
            keep,
            session: Mutex::default(),
            pending: Mutex::default(),
            cancel: Default::default(),
        }
    }

    /// This PC's account: the credential store under the names it always had (`account:<site>`).
    pub fn this_pc(dir: &Path) -> Self {
        #[cfg(feature = "desktop")]
        {
            let _ = dir;
            Self::with(Keep::Store("account:".into()))
        }
        #[cfg(not(feature = "desktop"))]
        Self::with(Keep::File(dir.join(KEPT_FILE)))
    }

    /// A master's own account: in a desktop build the credential store under names of its own
    /// (`master-account:<machine id>:<site>`, so a master on the same computer never shares This PC's sign-in); in a
    /// server build its own file.
    pub fn master(dir: &Path, machine_id: &str) -> Self {
        #[cfg(feature = "desktop")]
        {
            let _ = dir;
            Self::with(Keep::Store(format!("master-account:{machine_id}:")))
        }
        #[cfg(not(feature = "desktop"))]
        {
            let _ = machine_id;
            Self::with(Keep::File(dir.join(KEPT_FILE)))
        }
    }

    /// An account kept in a given file (tests).
    #[cfg(all(test, not(phone_core)))]
    fn in_file(file: PathBuf) -> Self {
        Self::with(Keep::File(file))
    }

    /// Begins a browser sign-in on this machine: the verifier stays here; the window opens the address.
    pub fn begin(&self, site: &str, client_id: &str) -> Result<Begun, String> {
        self.begin_to(site, client_id, REDIRECT)
    }

    /// Begins a browser sign-in whose answer goes to `redirect` (the phone: its own app link), an address registered
    /// for the app on the site.
    pub fn begin_to(&self, site: &str, client_id: &str, redirect: &str) -> Result<Begun, String> {
        let site = site_url(site)?;
        let client_id = client_id.trim();
        if client_id.is_empty() || client_id.len() > 60 {
            return Err("Give the app's client id from the site (Settings > API > Apps).".into());
        }
        let verifier = random(64)?;
        let state = random(24)?;
        let url = authorize_url(&site, client_id, redirect, &state, &challenge(&verifier));
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(Pending {
            site,
            client_id: client_id.to_string(),
            redirect: redirect.to_string(),
            state: state.clone(),
            verifier,
            at: Instant::now(),
        });
        Ok(Begun { url, state })
    }

    /// The window's part of a browser sign-in: opens the address with `open` and waits on this computer's loopback
    /// address for the site's answer; gives back the one-time code.
    pub fn catch_code(
        &self,
        url: &str,
        state: &str,
        open: impl FnOnce(&str) -> Result<(), String>,
        done: &str,
    ) -> Result<String, String> {
        let listener = listen()?;
        self.cancel
            .store(false, std::sync::atomic::Ordering::SeqCst);
        open(url)?;
        wait_for_code(&listener, state, &self.cancel, done)
    }

    /// A store the app hands in (the phone's Keystore).
    pub fn given(store: Box<dyn KeptStore>) -> Self {
        Self::with(Keep::Given(store))
    }

    /// Ends a browser sign-in begun here: trades the code for tokens and keeps the sign-in.
    pub fn finish(&self, state: &str, code: &str) -> Result<Account, String> {
        let p = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            match pending.take() {
                Some(p) if p.state == state && p.at.elapsed() < WAIT + Duration::from_secs(30) => p,
                other => {
                    *pending = other;
                    return Err(
                        "This sign-in was not started on this machine, or it is too old. Sign in again."
                            .into(),
                    );
                }
            }
        };
        let code = code.trim();
        if code.is_empty() || code.len() > 2000 {
            return Err("The site sent no code.".into());
        }
        let (status, v) = post_form(
            &format!("{}/api/qlopy/v1/oauth/token", p.site),
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &p.redirect),
                ("client_id", &p.client_id),
                ("code_verifier", &p.verifier),
            ],
        )?;
        if status != 200 {
            return Err(token_error(&v));
        }
        let tokens: Tokens = serde_json::from_value(v)
            .map_err(|_| "The site's answer was not understood.".to_string())?;
        self.keep
            .write(&p.site, &Kept::browser(&tokens))
            .map_err(|e| format!("The sign-in could not be kept: {e}"))?;
        self.set_session(&p.site, &tokens);
        self.me_at(&p.site, &p.client_id)
    }

    /// Signs in with an application password made on the site: checked against the site first, then kept.
    pub fn login(&self, site: &str, login: &str, password: &str) -> Result<Account, String> {
        let site = site_url(site)?;
        let (login, password) = (login.trim(), password.trim());
        if login.is_empty() || password.is_empty() {
            return Err("Give the login name and the application password.".into());
        }
        if login.contains(':') || login.len() > 200 || password.len() > 500 {
            return Err("That login name or application password is not valid.".into());
        }
        let who = self.ask_me(&site, &basic(login, password), "password")?;
        self.keep
            .write(
                &site,
                &Kept::Password {
                    login: login.into(),
                    password: password.into(),
                },
            )
            .map_err(|e| format!("The sign-in could not be kept: {e}"))?;
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(who)
    }

    fn set_session(&self, site: &str, tokens: &Tokens) {
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(Session {
            site: site.to_string(),
            refresh: tokens.refresh_token.clone(),
            access: tokens.access_token.clone(),
            until: unix_now() + pass_life(tokens.expires_in),
        });
    }

    /// The access token of the session when it belongs to this refresh token and has not run out.
    fn current(&self, site: &str, refresh: &str) -> Option<String> {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.as_ref()
            .filter(|s| s.site == site && s.refresh == refresh && s.until > unix_now())
            .map(|s| s.access.clone())
    }

    /// A valid access token for a browser sign-in: the current one, or a new one from the refresh token (which is
    /// one-use, so the new refresh token replaces it).
    fn access(&self, site: &str, client_id: &str, refresh: &str) -> Result<String, String> {
        if let Some(a) = self.current(site, refresh) {
            return Ok(a);
        }
        // rt1: one renewal at a time. Two calls at once (the devices list and the memory look when synced memory was
        // turned on) each renewed with the same one-use token; the site took both, this machine kept the token that
        // was not the site's, and its next renewal looked like a stolen copy: the site ended the sign-in. Under the
        // lock the kept token is read again: a call that waited uses what the one before it got.
        let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
        let _all = self.keep.renew_lock();
        let refresh = match self.keep.read(site) {
            // Another process of this machine renewed meanwhile and its access token is still good: use that.
            Some(Kept::Browser {
                refresh,
                access,
                until,
            }) if !access.is_empty() && until > unix_now() => {
                self.set_session(
                    site,
                    &Tokens {
                        access_token: access.clone(),
                        // pass_life takes the 30 s off again.
                        expires_in: until.saturating_sub(unix_now()) + 30,
                        refresh_token: refresh,
                    },
                );
                return Ok(access);
            }
            Some(Kept::Browser { refresh, .. }) => refresh,
            _ => refresh.to_string(),
        };
        if let Some(a) = self.current(site, &refresh) {
            return Ok(a);
        }
        let refresh = refresh.as_str();
        let (status, v) = post_form(
            &format!("{site}/api/qlopy/v1/oauth/token"),
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", client_id),
            ],
        )?;
        if status != 200 {
            // Another process renewed it meanwhile (it keeps the newer token): the sign-in is still good, so it is
            // never forgotten for that; this call asks again with the newer token.
            if let Some(Kept::Browser { refresh: newer, .. }) = self.keep.read(site)
                && newer != refresh
            {
                drop(_all);
                drop(_one);
                return self.access(site, client_id, &newer);
            }
            // The site no longer accepts this sign-in (revoked, password changed, expired).
            signed_out_note(site, "renewal", status, &token_error(&v));
            let _ = self.keep.forget(site);
            return Err(format!("Signed out by the site: {}", token_error(&v)));
        }
        let tokens: Tokens = serde_json::from_value(v)
            .map_err(|_| "The site's answer was not understood.".to_string())?;
        self.keep.write(site, &Kept::browser(&tokens))?;
        self.set_session(site, &tokens);
        Ok(tokens.access_token)
    }

    /// A new access token after the site refused `used`: that token is dropped here and in the kept sign-in, and the
    /// refresh token asks for the next one. Only a refused renewal ends the sign-in (`access` forgets it then).
    fn access_after_refusal(
        &self,
        site: &str,
        client_id: &str,
        used: &str,
    ) -> Result<String, String> {
        let refresh = {
            let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
            let _all = self.keep.renew_lock();
            let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
            if session.as_ref().is_some_and(|s| s.access == used) {
                *session = None;
            }
            drop(session);
            match self.keep.read(site) {
                Some(Kept::Browser {
                    refresh, access, ..
                }) => {
                    // Another process may have renewed meanwhile: its token stays.
                    if access == used {
                        self.keep.write(
                            site,
                            &Kept::Browser {
                                refresh: refresh.clone(),
                                access: String::new(),
                                until: 0,
                            },
                        )?;
                    }
                    refresh
                }
                _ => return Err("Not signed in.".into()),
            }
        };
        self.access(site, client_id, &refresh)
    }

    /// Asks the site who an authorization header belongs to.
    fn ask_me(&self, site: &str, authorization: &str, via: &str) -> Result<Account, String> {
        self.ask_me_status(site, authorization, via)
            .map_err(|(_, why)| why)
    }

    /// `ask_me`, with the site's status beside the error (0: not reached).
    fn ask_me_status(
        &self,
        site: &str,
        authorization: &str,
        via: &str,
    ) -> Result<Account, (u16, String)> {
        let mut res = agent()
            .get(&format!("{site}/api/qlopy/v1/users/me"))
            .header("Authorization", authorization)
            .call()
            .map_err(|e| (0, format!("The site could not be reached: {e}")))?;
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            let why = token_error(&v);
            let why = if status == 401 && via == "password" {
                format!("The site did not accept this login name and application password: {why}")
            } else {
                why
            };
            return Err((status, why));
        }
        let s = |k: &str| v[k].as_str().map(String::from).unwrap_or_default();
        let name = [s("name"), s("display_name"), s("username"), s("slug")]
            .into_iter()
            .find(|x| !x.is_empty())
            .unwrap_or_default();
        Ok(Account {
            site: site.to_string(),
            user_id: v["id"]
                .as_i64()
                .map(|i| i.to_string())
                .unwrap_or_else(|| s("id")),
            name,
            email: s("email"),
            via: via.to_string(),
        })
    }

    /// Stops waiting for a sign-in in the browser.
    pub fn cancel(&self) {
        self.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Who is signed in at a site (also after a restart, from the kept sign-in).
    pub fn me_at(&self, site: &str, client_id: &str) -> Result<Account, String> {
        let site = site_url(site)?;
        match self.keep.read(&site) {
            None => Err("Not signed in.".into()),
            Some(Kept::Browser { refresh, .. }) => {
                let token = self.access(&site, client_id.trim(), &refresh)?;
                match self.ask_me_status(&site, &format!("Bearer {token}"), "browser") {
                    Err((401, _)) => {
                        let token = self.access_after_refusal(&site, client_id.trim(), &token)?;
                        self.ask_me(&site, &format!("Bearer {token}"), "browser")
                    }
                    r => r.map_err(|(_, why)| why),
                }
            }
            Some(Kept::Password { login, password }) => {
                match self.ask_me(&site, &basic(&login, &password), "password") {
                    // The site no longer takes this application password (removed there).
                    Err(e) if e.starts_with("The site did not accept") => {
                        signed_out_note(&site, "application password", 401, &e);
                        let _ = self.keep.forget(&site);
                        Err(format!("Signed out by the site: {e}"))
                    }
                    r => r,
                }
            }
        }
    }

    /// Signs out: the device leaves the account's list at the site (O1-D; a server's application password is removed
    /// there with it), a browser sign-in is also revoked, and this machine forgets it. Offline, it is forgotten here
    /// all the same.
    pub fn sign_out(&self, site: &str, client_id: &str) -> Result<(), String> {
        let site = site_url(site)?;
        let _ = self.call_site(&site, client_id, "DELETE", "devices/me", None);
        if let Some(Kept::Browser { refresh, .. }) = self.keep.read(&site) {
            let _ = post_form(
                &format!("{site}/api/qlopy/v1/oauth/revoke"),
                &[("token", &refresh), ("client_id", client_id.trim())],
            );
        }
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.keep.forget(&site)
    }

    /// How the kept sign-in at a site was made, without asking the site ("" when none is kept).
    pub fn kept_via(&self, site: &str) -> &'static str {
        site_url(site)
            .ok()
            .and_then(|s| self.keep.read(&s))
            .map(|k| k.via())
            .unwrap_or("")
    }

    /// One request to the site; its status and answer.
    fn send_site(
        url: &str,
        method: &str,
        auth: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Value), String> {
        let a = agent();
        let sent = match (method, body) {
            ("GET", _) => a.get(url).header("Authorization", auth).call(),
            ("DELETE", _) => a.delete(url).header("Authorization", auth).call(),
            (m, b) => {
                let text = b.map(Value::to_string).unwrap_or_else(|| "{}".into());
                let req = match m {
                    "PUT" => a.put(url),
                    "POST" => a.post(url),
                    _ => a.patch(url),
                };
                req.header("Authorization", auth)
                    .header("Content-Type", "application/json")
                    .send(text)
            }
        };
        let mut res = sent.map_err(|e| format!("The site could not be reached: {e}"))?;
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok((status, v))
    }

    /// O1-D: one call to the site's devices API (`/api/jagnar/v1/<path>`) as this machine's sign-in. A refused sign-in
    /// (signed out on the website or from another device) is forgotten here and answered as "Signed out by the site".
    pub(crate) fn call_site(
        &self,
        site: &str,
        client_id: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let site = site_url(site)?;
        let url = format!("{site}/api/jagnar/v1/{path}");
        let (status, v) = match self.keep.read(&site) {
            None => return Err("Not signed in.".into()),
            Some(Kept::Browser { refresh, .. }) => {
                let token = self.access(&site, client_id.trim(), &refresh)?;
                let first = Self::send_site(&url, method, &format!("Bearer {token}"), body)?;
                if first.0 == 401 {
                    // A pass that ran out (the device slept, its clock is off) is refused like a sign-in that ended:
                    // the renewal tells which it is. Signing out at once cost a phone its sign-in on 2026-12-25.
                    let token = self.access_after_refusal(&site, client_id.trim(), &token)?;
                    Self::send_site(&url, method, &format!("Bearer {token}"), body)?
                } else {
                    first
                }
            }
            Some(Kept::Password { login, password }) => {
                Self::send_site(&url, method, &basic(&login, &password), body)?
            }
        };
        let why = v["error"]["message"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| token_error(&v));
        match status {
            200..=299 => Ok(v),
            401 => {
                signed_out_note(&site, &format!("{method} {path}"), status, &why);
                *self.session.lock().unwrap_or_else(|e| e.into_inner()) = None;
                let _ = self.keep.forget(&site);
                Err(format!("Signed out by the site: {why}"))
            }
            // O1-M: the account's memory key was started over on another device.
            409 => Err(format!("{KEY_CHANGED}{why}")),
            _ => Err(why),
        }
    }

    /// O1-D: this machine tells the site who it is (after a sign-in, at start and every hour); answers its row.
    pub fn device_report(
        &self,
        site: &str,
        client_id: &str,
        info: &DeviceInfo,
    ) -> Result<Value, String> {
        let body = serde_json::to_value(info).map_err(|e| e.to_string())?;
        self.call_site(site, client_id, "PUT", "devices/me", Some(&body))
    }

    /// The phones removed from the account on the site (lost), as (their id, when): a master removes their pairings.
    pub fn removed_devices(
        &self,
        site: &str,
        client_id: &str,
    ) -> Result<Vec<(String, i64)>, String> {
        let v = self.call_site(site, client_id, "GET", "devices/removed", None)?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        let m = r["machine"].as_str().unwrap_or("").trim();
                        let at = r["at"].as_i64()?;
                        (!m.is_empty()).then(|| (m.to_string(), at))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// O1-D: the account's signed-in devices (this one has "this": true).
    pub fn devices(&self, site: &str, client_id: &str) -> Result<Value, String> {
        self.call_site(site, client_id, "GET", "devices", None)
    }

    /// O1-D: renames a device of the account; answers the list.
    pub fn device_rename(
        &self,
        site: &str,
        client_id: &str,
        id: &str,
        name: &str,
    ) -> Result<Value, String> {
        let id = device_id(id)?;
        let body = serde_json::json!({ "name": name.trim() });
        self.call_site(
            site,
            client_id,
            "PATCH",
            &format!("devices/{id}"),
            Some(&body),
        )
    }

    /// O1-D: signs another device of the account out; answers the list.
    pub fn device_sign_out(&self, site: &str, client_id: &str, id: &str) -> Result<Value, String> {
        let id = device_id(id)?;
        self.call_site(site, client_id, "DELETE", &format!("devices/{id}"), None)
    }

    /// PLAN-ACCOUNT-DEVICES 4: this device approves device `id` of the account with its signature of the device's
    /// keys at `at`; answers the list.
    pub fn device_approve(
        &self,
        site: &str,
        client_id: &str,
        id: &str,
        at: i64,
        signature: &str,
    ) -> Result<Value, String> {
        let id = device_id(id)?;
        let body = serde_json::json!({ "at": at, "signature": signature });
        self.call_site(
            site,
            client_id,
            "POST",
            &format!("devices/{id}/approve"),
            Some(&body),
        )
    }

    /// O1-M: one call to the account's synced memory (`memory...` under the Jagnar API) as this machine's sign-in.
    pub fn memory_call(
        &self,
        site: &str,
        client_id: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let ok = path == "memory"
            || path.strip_prefix("memory/").is_some_and(|p| {
                p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/.-".contains(&b))
                    && !p.contains("..")
            });
        if !ok {
            return Err("That is not a memory address.".into());
        }
        self.call_site(site, client_id, method, path, body)
    }

    /// PLAN-ACCOUNT-DEVICES 12: whether two-step sign-in (an authenticator app code) is on for the account, and the
    /// page on the site to turn it on or off. The code itself is asked by the site's sign-in page in the browser (the
    /// app's sign-in goes through it), so the app only shows the state and the way to that page.
    pub fn two_step(&self, site: &str, client_id: &str) -> Result<TwoStep, String> {
        let site = site_url(site)?;
        let v = self.call_site(&site, client_id, "GET", "two-step", None)?;
        let on = v["on"]
            .as_bool()
            .ok_or_else(|| "The site's answer was not understood.".to_string())?;
        // Only a page of the account's own site is opened, whatever the answer says.
        let manage = v["manage"]
            .as_str()
            .filter(|m| m.starts_with(&format!("{site}/")))
            .map(String::from)
            .unwrap_or_else(|| format!("{site}/account/two-step"));
        Ok(TwoStep {
            on,
            backup_left: if on {
                v["backupLeft"].as_u64().unwrap_or(0)
            } else {
                0
            },
            manage,
        })
    }
}

/// The start of an error that says the account's memory key changed (started over on another device).
pub const KEY_CHANGED: &str = "Memory key changed: ";

pub fn is_key_changed(e: &str) -> bool {
    e.starts_with(KEY_CHANGED)
}

/// A device id as the site makes them ("s-" or "p-" and hex), so nothing else goes into an address.
pub(crate) fn device_id(id: &str) -> Result<&str, String> {
    let ok = id.len() <= 20
        && (id.starts_with("s-") || id.starts_with("p-"))
        && id.len() > 2
        && id[2..].bytes().all(|b| b.is_ascii_hexdigit());
    if ok {
        Ok(id)
    } else {
        Err("That is not a device of this account.".into())
    }
}

/// O1-D: how often a master tells the site who it is (and so finds out it was signed out): every hour, or every
/// JAGNAR_DEVICE_CHECK_SECS seconds (at least 5) for a test.
pub fn device_check_every() -> Duration {
    std::env::var("JAGNAR_DEVICE_CHECK_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|s| Duration::from_secs(s.max(5)))
        .unwrap_or(Duration::from_secs(3600))
}

/// Whether an error says the site ended this machine's sign-in (signed out on the website or elsewhere).
pub fn is_signed_out_by_site(e: &str) -> bool {
    e.starts_with("Signed out by the site")
}

/// O1-D: what a machine tells the site about itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub system: String,
    /// "desktop" (the app), "server" (a master without a window) or "phone".
    pub kind: String,
    pub version: String,
    /// The master's lasting machine id: one machine keeps one row on the site.
    pub machine: String,
    /// PLAN-ACCOUNT-DEVICES 2: the device's public keys (device_keys.rs), base64; empty when it has none yet.
    #[serde(rename = "signKey", default, skip_serializing_if = "String::is_empty")]
    pub sign_key: String,
    #[serde(rename = "sealKey", default, skip_serializing_if = "String::is_empty")]
    pub seal_key: String,
    /// The signing key's signature of `report_message` at `proof_at`: the site lets a device act on the account's
    /// other devices (sign out, rename) only when it proves it holds its key, since the public keys are on the list
    /// for anyone signed in to copy. Empty (left out) when the account id is not known yet.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proof: String,
    #[serde(rename = "proofAt", default, skip_serializing_if = "no_time")]
    pub proof_at: i64,
}

fn no_time(n: &i64) -> bool {
    *n == 0
}

/// What a device signs to prove, in its report, that it holds the signing key it reports (the site checks the same
/// text, authenticate inc/devices.php qna_device_report_message).
pub fn report_message(uid: &str, sign_key: &str, seal_key: &str, at: i64) -> String {
    format!("jagnar-device-report-v1\n{uid}\n{sign_key}\n{seal_key}\n{at}")
}

impl DeviceInfo {
    /// The phone app: its id is kept on the phone (a machine id of its own), its name the one the owner gave it.
    pub fn phone(name: &str, phone_id: &str, version: &str) -> Self {
        Self {
            name: name.trim().to_string(),
            system: "Android".into(),
            kind: "phone".into(),
            version: version.trim().to_string(),
            machine: phone_id.trim().to_string(),
            sign_key: String::new(),
            seal_key: String::new(),
            proof: String::new(),
            proof_at: 0,
        }
    }

    #[cfg(not(phone_core))]
    pub fn this_device(machine_id: &str) -> Self {
        let system = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            other => other,
        };
        Self {
            name: crate::master::hostname(),
            system: system.into(),
            kind: if cfg!(feature = "desktop") {
                "desktop"
            } else {
                "server"
            }
            .into(),
            version: env!("CARGO_PKG_VERSION").into(),
            machine: machine_id.into(),
            sign_key: String::new(),
            seal_key: String::new(),
            proof: String::new(),
            proof_at: 0,
        }
        .with_keys()
    }

    /// The proof that this report comes from the holder of its signing key (account `uid`, signed by `keys`, whose
    /// public halves must be the reported ones); nothing when the account id or the keys are missing.
    pub fn with_proof(mut self, uid: &str, keys: &crate::device_keys::DeviceKeys, at: i64) -> Self {
        let p = keys.public();
        if uid.trim().is_empty()
            || self.sign_key.is_empty()
            || p.sign_key != self.sign_key
            || p.seal_key != self.seal_key
        {
            return self;
        }
        self.proof =
            keys.sign(report_message(uid.trim(), &self.sign_key, &self.seal_key, at).as_bytes());
        self.proof_at = at;
        self
    }

    /// This device's public keys added (none when the store would not give a key).
    #[cfg(not(phone_core))]
    pub fn with_keys(mut self) -> Self {
        if let Some(p) = crate::device_keys::this_public() {
            self.sign_key = p.sign_key;
            self.seal_key = p.seal_key;
        }
        self
    }
}

/// Reads a line from the terminal without showing it (an application password).
pub fn read_hidden(prompt: &str) -> Result<String, String> {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let quiet = hidden::Quiet::start();
    let mut line = String::new();
    let r = std::io::stdin().read_line(&mut line);
    drop(quiet);
    eprintln!();
    r.map_err(|e| e.to_string())?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg(unix)]
mod hidden {
    /// Turns the terminal's echo off while it lives (nothing happens when the input is not a terminal).
    pub struct Quiet(bool);

    impl Quiet {
        pub fn start() -> Self {
            let tty = std::process::Command::new("stty")
                .arg("-echo")
                .stdin(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            Self(tty)
        }
    }

    impl Drop for Quiet {
        fn drop(&mut self) {
            if self.0 {
                let _ = std::process::Command::new("stty")
                    .arg("echo")
                    .stdin(std::process::Stdio::inherit())
                    .status();
            }
        }
    }
}

#[cfg(windows)]
mod hidden {
    use std::ffi::c_void;

    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn GetConsoleMode(handle: *mut c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: *mut c_void, mode: u32) -> i32;
    }

    /// Turns the console's echo off while it lives (nothing happens when the input is not a console).
    pub struct Quiet(Option<(*mut c_void, u32)>);

    impl Quiet {
        pub fn start() -> Self {
            // SAFETY: the standard input handle of this process, read and set with the console's own calls.
            unsafe {
                let h = GetStdHandle(STD_INPUT_HANDLE);
                let mut mode = 0u32;
                if h.is_null() || GetConsoleMode(h, &mut mode) == 0 {
                    return Self(None);
                }
                if SetConsoleMode(h, mode & !ENABLE_ECHO_INPUT) == 0 {
                    return Self(None);
                }
                Self(Some((h, mode)))
            }
        }
    }

    impl Drop for Quiet {
        fn drop(&mut self) {
            if let Some((h, mode)) = self.0 {
                // SAFETY: puts back the mode read in `start` on the same handle.
                unsafe {
                    SetConsoleMode(h, mode);
                }
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod hidden {
    pub struct Quiet;

    impl Quiet {
        pub fn start() -> Self {
            Quiet
        }
    }
}

/// `jagnar-master login`: signs a master in with an application password. Reads the login name and the password from
/// the terminal (the password not shown), or the password from standard input with `--password-stdin`.
pub fn cli_login(
    accounts: &Accounts,
    site: Option<&str>,
    password_stdin: bool,
) -> Result<(), String> {
    let (home_site, _) = home();
    let site = site_url(site.unwrap_or(&home_site))?;
    eprintln!(
        "Sign this machine in to {site} with an application password (make one on the site under Machine passwords)."
    );
    eprint!("Login name: ");
    let _ = std::io::stderr().flush();
    let mut login = String::new();
    let password = if password_stdin {
        // The login name comes first on its own line, then the password.
        std::io::stdin()
            .read_line(&mut login)
            .map_err(|e| e.to_string())?;
        eprintln!();
        let mut p = String::new();
        std::io::stdin()
            .read_line(&mut p)
            .map_err(|e| e.to_string())?;
        p
    } else {
        std::io::stdin()
            .read_line(&mut login)
            .map_err(|e| e.to_string())?;
        read_hidden("Application password: ")?
    };
    let who = accounts.login(&site, login.trim(), password.trim())?;
    println!(
        "Signed in as {}{} on {site}.",
        if who.name.is_empty() {
            "this account"
        } else {
            &who.name
        },
        if who.email.is_empty() {
            String::new()
        } else {
            format!(" ({})", who.email)
        }
    );
    Ok(())
}

/// `jagnar-master logout`: forgets the master's sign-in (a browser sign-in is revoked at the site too).
pub fn cli_logout(accounts: &Accounts, site: Option<&str>) -> Result<(), String> {
    let (home_site, client) = home();
    let site = site_url(site.unwrap_or(&home_site))?;
    let via = accounts.kept_via(&site);
    accounts.sign_out(&site, &client)?;
    println!(
        "{}",
        match via {
            "" => format!("Not signed in to {site}."),
            "password" => format!(
                "Signed out of {site}. This machine is off your devices there, and its application password is removed."
            ),
            _ => format!("Signed out of {site}. This machine is off your devices there."),
        }
    );
    Ok(())
}

#[cfg(all(test, not(phone_core)))]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_the_standard_example() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let v = random(64).unwrap();
        assert_eq!(v.len(), 64);
        assert_ne!(v, random(64).unwrap());
    }

    #[test]
    fn site_addresses_must_be_https_or_this_computer() {
        assert_eq!(
            site_url("https://example.com/").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            site_url(" http://localhost/amirularham ").unwrap(),
            "http://localhost/amirularham"
        );
        assert!(site_url("http://localhost:8080").is_ok());
        assert!(
            site_url("http://example.com").is_err(),
            "plain http elsewhere"
        );
        assert!(site_url("http://localhost.evil.com").is_err());
        assert!(site_url("https://").is_err());
        assert!(site_url("https://example.com/a b").is_err());
    }

    #[test]
    fn the_authorize_address_and_the_callback_are_read_right() {
        let u = authorize_url("https://shop.example", "app 1", REDIRECT, "st8", "ch");
        assert!(u.starts_with(
            "https://shop.example/api/qlopy/oauth/authorize?response_type=code&client_id=app%201"
        ));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A47213%2Fcallback"));
        assert!(u.contains("code_challenge=ch&code_challenge_method=S256"));
        let q = query_of("GET /callback?code=abc%2B1&state=st8 HTTP/1.1");
        assert_eq!(
            q,
            vec![
                ("code".into(), "abc+1".into()),
                ("state".into(), "st8".into())
            ]
        );
    }

    /// The loopback listener takes the code only with the right state, and answers the browser with a page.
    #[test]
    fn the_listener_checks_the_state() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            use std::io::Read;
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /callback?code=c0de&state=good HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            let mut page = String::new();
            let _ = s.read_to_string(&mut page);
            page
        });
        assert_eq!(
            wait_for_code(&l, "good", &Default::default(), "Signed in to Jagnar").unwrap(),
            "c0de"
        );
        assert!(browser.join().unwrap().contains("Signed in to Jagnar"));

        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /callback?code=c0de&state=forged HTTP/1.1\r\n\r\n")
                .unwrap();
        });
        assert!(wait_for_code(&l, "good", &Default::default(), "Signed in to Jagnar").is_err());
    }

    /// The phone's answer comes in its app link: the code only with the right state, the site's "no" as its words.
    #[test]
    fn the_code_is_read_from_the_app_link() {
        let link = "dev.jagnar.mobile:/signed-in?code=c0de%2B1&state=good";
        assert_eq!(code_from_link(link, "good").unwrap(), "c0de+1");
        assert_eq!(
            code_from_link(
                "dev.jagnar.mobile:/signed-in?code=c0de&state=forged",
                "good"
            )
            .unwrap_err(),
            "The answer did not belong to this sign-in."
        );
        assert_eq!(
            code_from_link(
                "dev.jagnar.mobile:/signed-in?error=access_denied&error_description=The+user+said+no.&state=good",
                "good"
            )
            .unwrap_err(),
            "The user said no."
        );
        assert_eq!(
            code_from_link(
                "dev.jagnar.mobile:/signed-in?error=access_denied&state=good",
                "good"
            )
            .unwrap_err(),
            "access_denied"
        );
        assert_eq!(
            code_from_link("dev.jagnar.mobile:/signed-in?state=good", "good").unwrap_err(),
            "The site sent no code."
        );
        assert!(code_from_link("dev.jagnar.mobile:/signed-in", "good").is_err());
    }

    /// A store the app hands in, in memory (as the phone's Keystore is, through the app).
    #[derive(Default, Clone)]
    struct MemoryStore(std::sync::Arc<Mutex<BTreeMap<String, String>>>);

    impl KeptStore for MemoryStore {
        fn read(&self, site: &str) -> Option<String> {
            self.0.lock().unwrap().get(site).cloned()
        }
        fn write(&self, site: &str, text: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(site.into(), text.into());
            Ok(())
        }
        fn delete(&self, site: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(site);
            Ok(())
        }
    }

    /// A sign-in kept in a store the app hands in: kept there, renewed there (the new one-use token replaces the old)
    /// and forgotten there on sign-out.
    #[test]
    fn a_given_store_keeps_renews_and_forgets_the_sign_in() {
        let (site, _log) = fake_site();
        let store = MemoryStore::default();
        let a = Accounts::given(Box::new(store.clone()));
        assert_eq!(a.me_at(&site, "jagnar-test").unwrap_err(), "Not signed in.");
        // As the phone does: the answer goes to its app link, which the token trade names too.
        let link = "dev.jagnar.mobile:/signed-in";
        let begun = a.begin_to(&site, "jagnar-test", link).unwrap();
        let q = query_of(&format!(
            "GET {} HTTP/1.1",
            &begun.url[begun.url.find("/api").unwrap()..]
        ));
        let get = |k: &str| q.iter().find(|(n, _)| n == k).unwrap().1.clone();
        assert_eq!(get("redirect_uri"), link);
        let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
        write!(s, "SETCHALLENGE {}\r\n\r\n", get("code_challenge")).unwrap();
        drop(s);
        let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
        write!(s, "SETREDIRECT {link}\r\n\r\n").unwrap();
        drop(s);
        std::thread::sleep(Duration::from_millis(100));
        let who = a.finish(&begun.state, "good-code").unwrap();
        assert_eq!(
            (who.name.as_str(), who.via.as_str()),
            ("Test Owner", "browser")
        );
        let kept = store.read(&site).unwrap();
        assert!(kept.contains("\"kind\":\"browser\""), "{kept}");
        assert_eq!(a.kept_via(&site), "browser");

        // After a restart (a new Accounts on the same store) the sign-in is still there and, its short first access
        // token run out, renews into the store.
        std::thread::sleep(Duration::from_millis(1100));
        let again = Accounts::given(Box::new(store.clone()));
        assert_eq!(
            again.me_at(&site, "jagnar-test").unwrap().name,
            "Test Owner"
        );
        assert_ne!(
            store.read(&site).unwrap(),
            kept,
            "the renewed one-use token replaced the old one"
        );

        again.sign_out(&site, "jagnar-test").unwrap();
        assert_eq!(store.read(&site), None);
        assert_eq!(again.kept_via(&site), "");
    }

    #[test]
    fn cancel_stops_waiting_for_the_browser() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let started = Instant::now();
        assert_eq!(
            wait_for_code(&l, "s", &cancel, "Signed in to Jagnar").unwrap_err(),
            "Sign-in cancelled."
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(
            home().0.starts_with("http"),
            "jagnar.com unless a test site is given"
        );
    }

    /// A stand-in Qlopy site: checks the PKCE verifier against the challenge like Qlopy does, gives tokens (one-use
    /// refresh), answers users/me for the right token, and takes a revoke.
    fn fake_site() -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use std::io::Read;
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let log: std::sync::Arc<Mutex<Vec<String>>> = Default::default();
        let base2 = base.clone();
        let log2 = log.clone();
        std::thread::spawn(move || {
            let mut challenge = String::new();
            let mut two_step = String::new();
            let mut redirect = REDIRECT.to_string();
            let mut refresh = "r1".to_string();
            let mut signed_out = false;
            let mut stale = "none".to_string();
            for stream in l.incoming().flatten() {
                let mut s = stream;
                // The whole request: the headers, then as much body as Content-Length says.
                let mut data = Vec::new();
                let mut buf = [0u8; 4096];
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    data.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let len = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if body.len() >= len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&data).to_string();
                let line = req.lines().next().unwrap_or("").to_string();
                let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                let form: Vec<(String, String)> = query_of(&format!("POST /?{body} HTTP/1.1"));
                let f = |k: &str| {
                    form.iter()
                        .find(|(n, _)| n == k)
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default()
                };
                let (status, json) = if let Some(c) = line.strip_prefix("SETCHALLENGE ") {
                    challenge = c.trim().to_string();
                    (200, "{}".to_string())
                } else if let Some(r) = line.strip_prefix("SETREDIRECT ") {
                    redirect = r.trim().to_string();
                    (200, "{}".to_string())
                } else if line.starts_with("POST /api/qlopy/v1/oauth/token") {
                    log2.lock().unwrap().push(f("grant_type"));
                    if f("grant_type") == "authorization_code"
                        && f("code") == "good-code"
                        && challenge_ok(&f("code_verifier"), &challenge)
                        && f("redirect_uri") == redirect
                    {
                        (200, r#"{"access_token":"a1","token_type":"Bearer","expires_in":1,"refresh_token":"r1"}"#.to_string())
                    } else if f("grant_type") == "refresh_token" && f("refresh_token") == refresh {
                        refresh = "r2".into();
                        (200, r#"{"access_token":"a2","token_type":"Bearer","expires_in":900,"refresh_token":"r2"}"#.to_string())
                    } else {
                        (400, r#"{"error":"invalid_grant","error_description":"The code is not valid."}"#.to_string())
                    }
                } else if let Some(token) = line.strip_prefix("STALE ") {
                    // This access token has run out at the site; the sign-in itself goes on.
                    stale = format!("Bearer {}", token.trim());
                    (200, "{}".to_string())
                } else if line.contains(" /api/") && req.contains(&stale) {
                    (
                        401,
                        r#"{"error":{"message":"Authentication failed."}}"#.to_string(),
                    )
                } else if line.starts_with("GET /api/qlopy/v1/users/me") {
                    if req.contains("Bearer a1")
                        || req.contains("Bearer a2")
                        || req.contains(&basic("owner", "good-pw"))
                    {
                        (
                            200,
                            r#"{"id":7,"name":"Test Owner","email":"owner@example.com"}"#
                                .to_string(),
                        )
                    } else {
                        (401, r#"{"message":"Not signed in."}"#.to_string())
                    }
                } else if line.starts_with("POST /api/qlopy/v1/oauth/revoke") {
                    log2.lock().unwrap().push(format!("revoke {}", f("token")));
                    (200, "{}".to_string())
                } else if line.starts_with("SIGNEDOUT") {
                    // O1-D: the owner signs this device out on the website.
                    signed_out = true;
                    (200, "{}".to_string())
                } else if line.contains(" /api/jagnar/v1/memory") {
                    // O1-M: a write with an old key id is refused with 409; the rest answers what it got.
                    let what = line.split(' ').take(2).collect::<Vec<_>>().join(" ");
                    log2.lock()
                        .unwrap()
                        .push(format!("{what} {body}").trim().to_string());
                    if body.contains("\"old\"") {
                        (
                            409,
                            r#"{"error":{"code":"started_over","message":"The memory key has changed.","status":409}}"#
                                .to_string(),
                        )
                    } else {
                        (
                            200,
                            r#"{"key_id":"a1b2c3d4e5f60718","files":[]}"#.to_string(),
                        )
                    }
                } else if let Some(mode) = line.strip_prefix("TWOSTEP ") {
                    // Step 12: what the next two-step answers say (on, off, foreign, bad).
                    two_step = mode.trim().to_string();
                    (200, "{}".to_string())
                } else if line.starts_with("GET /api/jagnar/v1/two-step") {
                    if signed_out
                        || !(req.contains("Bearer a1")
                            || req.contains("Bearer a2")
                            || req.contains(&basic("owner", "good-pw")))
                    {
                        (
                            401,
                            r#"{"error":{"code":"invalid_credentials","message":"Authentication failed.","status":401}}"#
                                .to_string(),
                        )
                    } else {
                        let page = format!("{base2}/account/two-step");
                        let v = match two_step.as_str() {
                            "on" => {
                                serde_json::json!({"on": true, "backupLeft": 9, "manage": page})
                            }
                            "foreign" => {
                                serde_json::json!({"on": true, "backupLeft": 3, "manage": "https://elsewhere.example/account/two-step"})
                            }
                            "bad" => serde_json::json!({"enabled": 1}),
                            _ => serde_json::json!({"on": false, "backupLeft": 4, "manage": page}),
                        };
                        (200, v.to_string())
                    }
                } else if line.contains(" /api/jagnar/v1/devices") {
                    let authed = !signed_out
                        && (req.contains("Bearer a1")
                            || req.contains("Bearer a2")
                            || req.contains(&basic("owner", "good-pw")));
                    let what = line.split(' ').take(2).collect::<Vec<_>>().join(" ");
                    if !authed {
                        (
                            401,
                            r#"{"error":{"code":"invalid_credentials","message":"Authentication failed.","status":401}}"#
                                .to_string(),
                        )
                    } else {
                        log2.lock()
                            .unwrap()
                            .push(format!("{what} {body}").trim().to_string());
                        let list = r#"[{"id":"s-1","name":"Test PC","this":true},{"id":"s-2","name":"Laptop","this":false}]"#;
                        match what.as_str() {
                            "PUT /api/jagnar/v1/devices/me" => {
                                (200, r#"{"id":"s-1","name":"Test PC","this":true}"#.to_string())
                            }
                            "DELETE /api/jagnar/v1/devices/me" => (200, "{}".to_string()),
                            "GET /api/jagnar/v1/devices/removed" => (
                                200,
                                r#"[{"machine":"ph-1","at":1700000000},{"machine":"","at":5},{"machine":"ph-2"}]"#
                                    .to_string(),
                            ),
                            "PATCH /api/jagnar/v1/devices/s-9" => (
                                400,
                                r#"{"error":{"code":"invalid","message":"That device is not signed in any more.","status":400}}"#
                                    .to_string(),
                            ),
                            _ => (200, list.to_string()),
                        }
                    }
                } else {
                    (404, "{}".to_string())
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                );
            }
        });
        (base, log)
    }

    /// rn2: renewing a sign-in is one at a time across processes too (the app's parts and a test build beside it keep
    /// one sign-in): the lock file is held while one renews, and a second holder waits.
    #[test]
    fn renewing_a_sign_in_locks_across_processes() {
        let dir = tempfile::tempdir().unwrap();
        let keep = Keep::File(dir.path().join(KEPT_FILE));
        assert_eq!(
            keep.renew_lock_file(),
            dir.path().join(KEPT_FILE).with_extension("renew.lock")
        );
        let held = keep.renew_lock().expect("the lock is taken");
        // Another process opens the same file: it cannot take the lock while this one holds it.
        let other = std::fs::OpenOptions::new()
            .write(true)
            .open(keep.renew_lock_file())
            .unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        assert!(other.try_lock().is_ok(), "free again once the renewal ends");
    }

    fn challenge_ok(verifier: &str, expected: &str) -> bool {
        challenge(verifier) == expected
    }

    /// The browser sign-in in its three parts against the stand-in site, kept in a file (a server's store): reads who
    /// signed in, refreshes, signs out.
    #[test]
    fn signs_in_refreshes_and_signs_out_against_a_test_site() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(KEPT_FILE);
        // The master's part: it makes the address; the window (here: this test) opens it and catches the code.
        let master = Accounts::in_file(file.clone());
        let begun = master.begin(&site, "jagnar-test").unwrap();
        let q = query_of(&format!(
            "GET {} HTTP/1.1",
            &begun.url[begun.url.find("/api").unwrap()..]
        ));
        let get = |k: &str| {
            q.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        assert_eq!(get("code_challenge_method"), "S256");
        assert_eq!(get("redirect_uri"), REDIRECT);
        assert_eq!(get("state"), begun.state);
        let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
        write!(s, "SETCHALLENGE {}\r\n\r\n", get("code_challenge")).unwrap();
        drop(s);
        std::thread::sleep(Duration::from_millis(100));

        // A code with another sign-in's state is refused, and the real one still finishes afterwards.
        assert!(master.finish("forged", "good-code").is_err());
        assert!(
            Accounts::in_file(file.clone())
                .finish(&begun.state, "good-code")
                .is_err(),
            "only the machine that began it can finish it"
        );
        let who = master.finish(&begun.state, "good-code").unwrap();
        assert_eq!(
            (
                who.name.as_str(),
                who.email.as_str(),
                who.user_id.as_str(),
                who.via.as_str()
            ),
            ("Test Owner", "owner@example.com", "7", "browser")
        );
        assert!(
            master.finish(&begun.state, "good-code").is_err(),
            "a sign-in finishes once"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // The first access token was short-lived: the next question refreshes it (one-use refresh token).
        std::thread::sleep(Duration::from_millis(1100));
        let fresh = Accounts::in_file(file.clone());
        assert_eq!(
            fresh.me_at(&site, "jagnar-test").unwrap().name,
            "Test Owner",
            "after a restart, from the kept sign-in"
        );
        // Signing out leaves the devices list (O1-D) with the access token the restarted copy kept (no second refresh:
        // processes sharing a sign-in use one renewal), then revokes the newest refresh token, read from the file.
        master.sign_out(&site, "jagnar-test").unwrap();
        let calls = log.lock().unwrap().clone();
        assert_eq!(
            calls,
            vec![
                "authorization_code",
                "refresh_token",
                "DELETE /api/jagnar/v1/devices/me",
                "revoke r2"
            ]
        );
        assert!(!file.exists(), "nothing kept after signing out");
        assert_eq!(
            fresh.me_at(&site, "jagnar-test").unwrap_err(),
            "Not signed in."
        );
    }

    /// rt1: calls at once with a run-out access token renew the sign-in once; the others use what it got. Before,
    /// each renewed with the same one-use token and the site ended the sign-in (This PC signed out, 2026-11-30).
    #[test]
    fn calls_at_once_renew_the_sign_in_once() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(KEPT_FILE);
        let a = std::sync::Arc::new(Accounts::in_file(file.clone()));
        a.keep
            .write(
                &site,
                &Kept::Browser {
                    refresh: "r1".into(),
                    access: String::new(),
                    until: 0,
                },
            )
            .unwrap();
        let calls: Vec<_> = (0..4)
            .map(|_| {
                let (a, site) = (a.clone(), site.clone());
                std::thread::spawn(move || a.me_at(&site, "jagnar-test").map(|w| w.name))
            })
            .collect();
        for c in calls {
            assert_eq!(c.join().unwrap().unwrap(), "Test Owner");
        }
        let renewals = log
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == "refresh_token")
            .count();
        assert_eq!(renewals, 1, "renewed once");
        assert!(file.exists(), "still signed in");
    }

    /// The Mac 2026-12-07: the installed app, its helpers and a test build share one kept sign-in. Each kept its access
    /// token only in memory, so a renewal by one made the next call of every other renew too (about 215 renewals an
    /// hour). The access token is kept with the sign-in now: other processes use it until it runs out.
    #[test]
    fn processes_sharing_a_sign_in_use_one_renewal() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(KEPT_FILE);
        let app = Accounts::in_file(file.clone());
        app.keep
            .write(
                &site,
                &Kept::Browser {
                    refresh: "r1".into(),
                    access: String::new(),
                    until: 0,
                },
            )
            .unwrap();
        let helper = Accounts::in_file(file.clone());
        let test_build = Accounts::in_file(file.clone());
        for _ in 0..3 {
            for a in [&app, &helper, &test_build] {
                assert_eq!(a.me_at(&site, "jagnar-test").unwrap().name, "Test Owner");
            }
        }
        let renewals = |log: &std::sync::Arc<std::sync::Mutex<Vec<String>>>| {
            log.lock()
                .unwrap()
                .iter()
                .filter(|c| *c == "refresh_token")
                .count()
        };
        assert_eq!(renewals(&log), 1, "renewed once for all three");
        // A kept access token that has run out is renewed as before.
        let Some(Kept::Browser {
            refresh, access, ..
        }) = app.keep.read(&site)
        else {
            panic!()
        };
        assert!(!access.is_empty(), "the access token is kept");
        app.keep
            .write(
                &site,
                &Kept::Browser {
                    refresh,
                    access,
                    until: 1,
                },
            )
            .unwrap();
        let fresh = Accounts::in_file(file.clone());
        fresh.me_at(&site, "jagnar-test").unwrap();
        assert_eq!(renewals(&log), 2);
    }

    /// `jagnar-master login`: an application password is checked at the site before it is kept, sent as HTTP Basic,
    /// and signing out forgets it here without an OAuth revoke (the site removes the password when the device leaves
    /// its list: DELETE devices/me, O1-D).
    #[test]
    fn an_application_password_signs_a_master_in() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(KEPT_FILE);
        let a = Accounts::in_file(file.clone());
        let e = a.login(&site, "owner", "wrong").unwrap_err();
        assert!(e.starts_with("The site did not accept"), "{e}");
        assert!(!file.exists(), "a refused password is not kept");
        assert!(a.login(&site, "own:er", "x").is_err());
        let who = a.login(&site, "owner", " good-pw ").unwrap();
        assert_eq!(
            (who.name.as_str(), who.via.as_str()),
            ("Test Owner", "password")
        );
        assert_eq!(a.kept_via(&site), "password");
        assert_eq!(
            Accounts::in_file(file.clone())
                .me_at(&site, "x")
                .unwrap()
                .via,
            "password",
            "after a restart"
        );
        a.sign_out(&site, "x").unwrap();
        assert!(!file.exists());
        assert!(
            !log.lock().unwrap().iter().any(|c| c.starts_with("revoke")),
            "an application password is not revoked from here"
        );
    }

    fn device() -> DeviceInfo {
        DeviceInfo {
            name: "Test PC".into(),
            system: "Windows".into(),
            kind: "desktop".into(),
            version: "0.1.60".into(),
            machine: "m-1".into(),
            sign_key: String::new(),
            seal_key: String::new(),
            proof: String::new(),
            proof_at: 0,
        }
    }

    /// PLAN-ACCOUNT-DEVICES 2: this device's report carries its public keys (never a private half); a report
    /// without keys leaves them out, so an older site sees what it always did.
    #[test]
    fn a_device_report_carries_its_public_keys() {
        let me = DeviceInfo::this_device("m-1");
        let keys = crate::device_keys::this_public().unwrap();
        assert_eq!(
            (me.sign_key.as_str(), me.seal_key.as_str()),
            (keys.sign_key.as_str(), keys.seal_key.as_str())
        );
        let sent = serde_json::to_value(&me).unwrap();
        assert_eq!(sent["signKey"], keys.sign_key);
        assert_eq!(sent["sealKey"], keys.seal_key);
        let plain = serde_json::to_value(device()).unwrap();
        assert!(plain.get("signKey").is_none() && plain.get("sealKey").is_none());
        let back: DeviceInfo = serde_json::from_value(plain).unwrap();
        assert_eq!(back, device());
    }

    /// A report proves it comes from the holder of its signing key (the text jagnar.com checks), and carries no proof
    /// without the account id or with keys that are not the reported ones.
    #[test]
    fn a_device_report_proves_it_holds_its_key() {
        let keys = crate::device_keys::DeviceKeys::for_test();
        let p = keys.public();
        let mut info = device();
        info.sign_key = p.sign_key.clone();
        info.seal_key = p.seal_key.clone();
        let proven = info.clone().with_proof("7", &keys, 1_766_500_000);
        assert_eq!(proven.proof_at, 1_766_500_000);
        let text = format!(
            "jagnar-device-report-v1\n7\n{}\n{}\n1766500000",
            p.sign_key, p.seal_key
        );
        assert_eq!(
            report_message("7", &p.sign_key, &p.seal_key, 1_766_500_000),
            text
        );
        assert!(crate::device_keys::verify(
            &p.sign_key,
            text.as_bytes(),
            &proven.proof
        ));
        let sent = serde_json::to_value(&proven).unwrap();
        assert_eq!(
            (sent["proof"].as_str(), sent["proofAt"].as_i64()),
            (Some(proven.proof.as_str()), Some(1_766_500_000))
        );

        assert!(
            info.clone().with_proof(" ", &keys, 1).proof.is_empty(),
            "no account id, no proof"
        );
        let other = crate::device_keys::DeviceKeys::for_test();
        assert!(
            info.clone().with_proof("7", &other, 1).proof.is_empty(),
            "keys not the reported ones"
        );
        let plain = serde_json::to_value(device()).unwrap();
        assert!(plain.get("proof").is_none() && plain.get("proofAt").is_none());
    }

    /// O1-D: a signed-in machine says who it is, lists the account's devices, renames and signs out another one, and
    /// signing out here takes it off the list at the site (DELETE devices/me) before it forgets the sign-in.
    #[test]
    fn o1d_devices_are_reported_listed_renamed_and_signed_out() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(KEPT_FILE);
        let a = Accounts::in_file(file.clone());
        assert_eq!(
            a.device_report(&site, "x", &device()).unwrap_err(),
            "Not signed in.",
            "nothing is sent without a sign-in"
        );
        a.login(&site, "owner", "good-pw").unwrap();
        let me = a.device_report(&site, "x", &device()).unwrap();
        assert_eq!(me["id"], "s-1");
        let list = a.devices(&site, "x").unwrap();
        assert_eq!(list.as_array().unwrap().len(), 2);
        a.device_rename(&site, "x", "s-2", "Zorin laptop").unwrap();
        assert_eq!(
            a.device_rename(&site, "x", "s-9", "Gone").unwrap_err(),
            "That device is not signed in any more.",
            "the site's own words come through"
        );
        a.device_sign_out(&site, "x", "s-2").unwrap();
        assert!(
            a.device_rename(&site, "x", "../users", "x").is_err(),
            "only device ids go into the address"
        );
        a.sign_out(&site, "x").unwrap();
        assert!(!file.exists());
        let calls = log.lock().unwrap().clone();
        let put = calls
            .iter()
            .find(|c| c.starts_with("PUT /api/jagnar/v1/devices/me"))
            .unwrap();
        for part in [
            r#""name":"Test PC""#,
            r#""machine":"m-1""#,
            r#""kind":"desktop""#,
            r#""version":"0.1.60""#,
        ] {
            assert!(put.contains(part), "{put}");
        }
        assert!(calls.iter().any(
            |c| c.starts_with("PATCH /api/jagnar/v1/devices/s-2") && c.contains("Zorin laptop")
        ));
        assert!(calls.contains(&"DELETE /api/jagnar/v1/devices/s-2".to_string()));
        assert_eq!(
            calls.last().map(String::as_str),
            Some("DELETE /api/jagnar/v1/devices/me"),
            "signing out here takes this device off the list"
        );
    }

    /// Mobile step 8: a phone reports itself as one, and a master reads the phones removed on the site (rows without
    /// an id or a time are left out).
    #[test]
    fn a_phone_reports_itself_and_removed_phones_are_read() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let a = Accounts::in_file(dir.path().join(KEPT_FILE));
        a.login(&site, "owner", "good-pw").unwrap();
        a.device_report(&site, "x", &DeviceInfo::phone(" Pixel ", "ph-1", "0.1.0"))
            .unwrap();
        let calls = log.lock().unwrap().clone();
        let put = calls
            .iter()
            .find(|c| c.starts_with("PUT /api/jagnar/v1/devices/me"))
            .unwrap();
        for part in [
            r#""name":"Pixel""#,
            r#""machine":"ph-1""#,
            r#""kind":"phone""#,
            r#""system":"Android""#,
        ] {
            assert!(put.contains(part), "{put}");
        }
        assert_eq!(
            a.removed_devices(&site, "x").unwrap(),
            vec![("ph-1".to_string(), 1_700_000_000)]
        );
    }

    /// PLAN-ACCOUNT-DEVICES 12: the app reads whether two-step sign-in is on and where to change it; only a page of the
    /// account's own site is taken; an answer without the state is an error, not "off"; a sign-in ended on the site is
    /// told as signed out.
    #[test]
    fn two_step_state_is_read_from_the_site() {
        let (site, _log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let a = Accounts::in_file(dir.path().join(KEPT_FILE));
        assert_eq!(a.two_step(&site, "x").unwrap_err(), "Not signed in.");
        a.login(&site, "owner", "good-pw").unwrap();
        let say = |mode: &str| {
            let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
            write!(s, "TWOSTEP {mode}\r\n\r\n").unwrap();
            let mut buf = [0u8; 256];
            let _ = std::io::Read::read(&mut s, &mut buf);
        };
        let page = format!("{site}/account/two-step");
        assert_eq!(
            a.two_step(&site, "x").unwrap(),
            TwoStep {
                on: false,
                backup_left: 0,
                manage: page.clone()
            },
            "off: no backup codes counted"
        );
        say("on");
        assert_eq!(
            a.two_step(&site, "x").unwrap(),
            TwoStep {
                on: true,
                backup_left: 9,
                manage: page.clone()
            }
        );
        let v = serde_json::to_value(a.two_step(&site, "x").unwrap()).unwrap();
        assert_eq!(v["backupLeft"], 9, "the window gets camelCase");
        say("foreign");
        assert_eq!(
            a.two_step(&site, "x").unwrap().manage,
            page,
            "a page elsewhere is replaced by the account site's own"
        );
        say("bad");
        assert!(
            a.two_step(&site, "x").is_err(),
            "no state: an error, never taken for off"
        );
        let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
        write!(s, "SIGNEDOUT\r\n\r\n").unwrap();
        drop(s);
        std::thread::sleep(Duration::from_millis(100));
        let e = a.two_step(&site, "x").unwrap_err();
        assert!(is_signed_out_by_site(&e), "{e}");
    }

    /// A pass the site no longer takes (the phone slept past its end) is renewed and the call made again; the sign-in
    /// is only forgotten when the site has ended it.
    #[test]
    fn a_pass_that_ran_out_is_renewed_and_does_not_sign_out() {
        let say = |site: &str, what: &str| {
            let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
            write!(s, "{what}\r\n\r\n").unwrap();
            let _ = std::io::Read::read(&mut s, &mut [0u8; 256]);
        };
        for who in [false, true] {
            let (site, log) = fake_site();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(KEPT_FILE);
            let a = Accounts::in_file(file.clone());
            let kept = Kept::Browser {
                refresh: "r1".into(),
                access: "a1".into(),
                until: unix_now() + 800,
            };
            a.keep.write(&site, &kept).unwrap();
            say(&site, "STALE a1");
            if who {
                assert_eq!(a.me_at(&site, "x").unwrap().name, "Test Owner");
            } else {
                assert_eq!(a.devices(&site, "x").unwrap().as_array().unwrap().len(), 2);
            }
            assert!(
                matches!(a.keep.read(&site), Some(Kept::Browser { refresh, access, .. }) if refresh == "r2" && access == "a2")
            );
            let renewals = |l: &[String]| l.iter().filter(|c| *c == "refresh_token").count();
            assert_eq!(renewals(&log.lock().unwrap()), 1);
            say(&site, "SIGNEDOUT");
            let e = a.devices(&site, "x").unwrap_err();
            assert!(is_signed_out_by_site(&e), "{e}");
            assert!(!file.exists(), "ended at the site: forgotten here");
        }
        // The pass's end is by the clock on the wall, which goes on while the device sleeps.
        let a = Accounts::in_file(tempfile::tempdir().unwrap().path().join(KEPT_FILE));
        let tokens = |n| Tokens {
            access_token: "a1".into(),
            expires_in: n,
            refresh_token: "r1".into(),
        };
        a.set_session("s", &tokens(900));
        assert_eq!(a.current("s", "r1").as_deref(), Some("a1"));
        a.session.lock().unwrap().as_mut().unwrap().until = unix_now() - 1;
        assert_eq!(a.current("s", "r1"), None);
    }

    /// O1-D: signed out on the website, the machine finds out on its next call, forgets the sign-in and says so.
    #[test]
    fn o1d_a_device_signed_out_on_the_website_finds_out_and_forgets_it() {
        let (site, _log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(KEPT_FILE);
        let a = Accounts::in_file(file.clone());
        a.login(&site, "owner", "good-pw").unwrap();
        a.device_report(&site, "x", &device()).unwrap();
        let mut s = std::net::TcpStream::connect(site.trim_start_matches("http://")).unwrap();
        write!(s, "SIGNEDOUT\r\n\r\n").unwrap();
        drop(s);
        std::thread::sleep(Duration::from_millis(100));
        let e = a.device_report(&site, "x", &device()).unwrap_err();
        assert!(is_signed_out_by_site(&e), "{e}");
        assert!(!file.exists(), "the sign-in is forgotten");
        assert_eq!(a.me_at(&site, "x").unwrap_err(), "Not signed in.");
    }

    /// O1-M: the memory calls go to the Jagnar API as this sign-in (POST included); a 409 reads as "key changed";
    /// only memory addresses are sent.
    #[test]
    fn o1m_memory_calls_reach_the_site_and_a_changed_key_is_told() {
        let (site, log) = fake_site();
        let dir = tempfile::tempdir().unwrap();
        let a = Accounts::in_file(dir.path().join(KEPT_FILE));
        a.login(&site, "owner", "good-pw").unwrap();
        let st = a.memory_call(&site, "x", "GET", "memory", None).unwrap();
        assert_eq!(st["key_id"], "a1b2c3d4e5f60718");
        a.memory_call(
            &site,
            "x",
            "POST",
            "memory/key/request",
            Some(&serde_json::json!({"public": "p"})),
        )
        .unwrap();
        let e = a
            .memory_call(
                &site,
                "x",
                "PUT",
                "memory/files/abc.qxm",
                Some(&serde_json::json!({"key_id": "old"})),
            )
            .unwrap_err();
        assert!(is_key_changed(&e), "{e}");
        assert!(
            a.memory_call(&site, "x", "GET", "devices", None).is_err(),
            "not a memory address"
        );
        assert!(
            a.memory_call(&site, "x", "GET", "memory/../users/me", None)
                .is_err()
        );
        let calls = log.lock().unwrap().clone();
        assert!(
            calls.contains(&"GET /api/jagnar/v1/memory".to_string()),
            "{calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("POST /api/jagnar/v1/memory/key/request"))
        );
    }

    #[test]
    fn this_device_names_the_system_and_kind() {
        let d = DeviceInfo::this_device("m-7");
        assert_eq!(d.machine, "m-7");
        assert!(["Windows", "macOS", "Linux"].contains(&d.system.as_str()) || !d.system.is_empty());
        assert!(d.kind == "desktop" || d.kind == "server");
        assert_eq!(d.version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn a_bare_refresh_token_from_before_reads_as_a_browser_sign_in() {
        assert_eq!(
            Kept::read("r-old"),
            Some(Kept::Browser {
                refresh: "r-old".into(),
                access: String::new(),
                until: 0,
            })
        );
        let k = Kept::Password {
            login: "a".into(),
            password: "b".into(),
        };
        assert_eq!(Kept::read(&serde_json::to_string(&k).unwrap()), Some(k));
        assert_eq!(Kept::read("{broken"), None);
        assert_eq!(Kept::read("  "), None);
    }

    #[test]
    fn the_kept_file_holds_one_sign_in_per_site() {
        let dir = tempfile::tempdir().unwrap();
        let keep = Keep::File(dir.path().join(KEPT_FILE));
        let a = Kept::Browser {
            refresh: "r".into(),
            access: "a".into(),
            until: 99,
        };
        let b = Kept::Password {
            login: "o".into(),
            password: "p".into(),
        };
        keep.write("https://a.example", &a).unwrap();
        keep.write("https://b.example", &b).unwrap();
        assert_eq!(keep.read("https://a.example"), Some(a));
        keep.forget("https://a.example").unwrap();
        keep.forget("https://a.example").unwrap();
        assert_eq!(keep.read("https://a.example"), None);
        assert_eq!(keep.read("https://b.example"), Some(b));
    }

    // Owner 2026-12-07: the Mac, its test build and the laptop were all found signed out with nothing in the logs.
    #[test]
    fn a_sign_out_by_the_site_leaves_a_line_to_trace_it() {
        let l = signed_out_line("https://jagnar.com", "renewal", 400, "invalid_grant");
        assert!(
            l.contains("https://jagnar.com")
                && l.contains("renewal")
                && l.contains("400: invalid_grant"),
            "{l}"
        );
        assert!(
            l.contains(&format!("process {}", std::process::id())),
            "{l}"
        );
        // The program's full path (a Windows path starts with a drive letter, not "/").
        let program = std::env::current_exe().unwrap().display().to_string();
        assert!(l.contains(&format!("Program {program},")), "{l}");
    }
}
