//! O1-K: knowledge releases (format 2). The knowledge is made in its own workspace (`jagnar-brain`), released on its
//! own and signed on This PC; every machine takes a newer release by itself with the app update check, keeps it in
//! its own database (the signature is checked again on every read) and says in one Inbox line what it learned.
//!
//!   { "format": 2, "version": 2, "published": "2026-11-30", "note": "what is new",
//!     "parts": { "freeProviders": { "needs": "0.1.60", "checkedOn": "2026-11-30", "items": [...] },
//!                "guides": {...}, "localModels": {...}, "modelNotes": {...}, "responses": {...} } }
//!
//! Each part says the oldest Jagnar it needs; an older Jagnar skips that part and takes the rest. A release never
//! overrides the user's memory, settings, model order, run rules or never-lists; smart responses only use what the
//! run already does (wait, or tell the step's next try).

use crate::knowledge;
use crate::store::{Db, now};
use regex::{Regex, RegexBuilder};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Where a release is published, beside the format 1 file older windows read.
pub const DEFAULT_URL: &str = "https://download.jagnar.com/releases/knowledge2.json";
/// The newest format this Jagnar reads.
pub const FORMAT: u64 = 2;
/// The kept release (its text and signature) and the last check, in the machine's database.
const KEPT: &str = "knowledge-release";
const CHECKED: &str = "knowledge-checked";
/// The Inbox line a taken release leaves.
pub const INBOX_KEY: &str = "knowledge:";

const PARTS: [&str; 9] = [
    "claudeModels",
    "guides",
    "freeProviders",
    "localModels",
    "modelNotes",
    "modelStrength",
    "paidRoles",
    "relays",
    "responses",
];

/// Where releases are looked for: the built-in address, or `JAGNAR_KNOWLEDGE_URL` (a test address).
pub fn url() -> String {
    std::env::var("JAGNAR_KNOWLEDGE_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .map(|u| u.trim().to_string())
        .unwrap_or_else(|| DEFAULT_URL.into())
}

fn local(url: &str) -> bool {
    [
        "http://127.0.0.1:",
        "http://localhost:",
        "http://127.0.0.1/",
        "http://localhost/",
    ]
    .iter()
    .any(|s| url.starts_with(s))
}

/// The key a release is checked with: Jagnar's own, or for a test address on this machine only a throwaway test key
/// in `JAGNAR_KNOWLEDGE_TEST_KEY`.
pub fn trusted_key_for(url: &str, test_key: Option<&str>) -> String {
    match test_key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) if local(url) => k.to_string(),
        _ => knowledge::PUBLIC_KEY.to_string(),
    }
}

pub fn trusted_key() -> String {
    trusted_key_for(
        &url(),
        std::env::var("JAGNAR_KNOWLEDGE_TEST_KEY").ok().as_deref(),
    )
}

/// One smart response: when the agent's own error end matches `when`, the run waits (`wait`, like an outage) or
/// tells the step's next try what to do (`tell`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub id: String,
    pub when: String,
    #[serde(rename = "do")]
    pub act: String,
    #[serde(default)]
    pub minutes: u64,
    pub say: String,
}

impl Response {
    fn pattern(&self) -> Option<Regex> {
        RegexBuilder::new(&self.when)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .build()
            .ok()
    }

    pub fn matches(&self, text: &str) -> bool {
        self.pattern().is_some_and(|r| r.is_match(text))
    }
}

/// A release as this Jagnar uses it: the parts it can use, and the ones that need a newer Jagnar.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub version: u64,
    pub published: String,
    pub note: String,
    /// Part name -> `{checkedOn?, items}`; only the parts this Jagnar can use.
    pub parts: Map<String, Value>,
    /// Parts left out because they need a newer Jagnar.
    pub skipped: Vec<String>,
}

impl Pack {
    pub fn responses(&self) -> Vec<Response> {
        self.parts
            .get("responses")
            .and_then(|p| serde_json::from_value(p["items"].clone()).ok())
            .unwrap_or_default()
    }

    /// The Claude model rows it brings (ids, prices, served or retired), before the built-in table.
    pub fn claude_models(&self) -> Vec<crate::claude_models::ModelRow> {
        self.parts
            .get("claudeModels")
            .and_then(|p| serde_json::from_value(p["items"].clone()).ok())
            .unwrap_or_default()
    }

    /// PLAN-MULTI-RELAY 2: the relays it lists (stopped ones included; `relay_list` picks the usable ones).
    pub fn relays(&self) -> Vec<crate::relay_list::RelayEntry> {
        self.parts
            .get("relays")
            .and_then(|p| serde_json::from_value(p["items"].clone()).ok())
            .unwrap_or_default()
    }

    /// What it brings, for the Inbox line ("3 free providers, notes for 4 models, 2 smart responses").
    pub fn summary(&self) -> String {
        let n = |part: &str| {
            self.parts
                .get(part)
                .and_then(|p| p["items"].as_array())
                .map_or(0, Vec::len)
        };
        let mut out = Vec::new();
        let mut say = |count: usize, one: &str, many: &str| match count {
            0 => {}
            1 => out.push(format!("1 {one}")),
            c => out.push(format!("{c} {many}")),
        };
        say(n("guides"), "setup guide", "setup guides");
        say(n("freeProviders"), "free provider", "free providers");
        say(n("localModels"), "local model", "local models");
        say(n("modelNotes"), "model note", "model notes");
        say(n("modelStrength"), "model strength", "model strengths");
        say(n("responses"), "smart response", "smart responses");
        say(n("claudeModels"), "Claude model", "Claude models");
        say(n("relays"), "relay", "relays");
        say(
            n("paidRoles"),
            "paid agent's voice roles",
            "paid agents' voice roles",
        );
        out.join(", ")
    }
}

const DATE_LEN: usize = 10;

fn is_date(s: &str) -> bool {
    s.len() == DATE_LEN
        && s.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

fn is_version(s: &str) -> bool {
    !s.is_empty()
        && s.split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'))
}

fn https(url: &str) -> bool {
    url.starts_with("https://") && url.len() <= 300
}

fn long(what: &str, s: &str, max: usize) -> Result<(), String> {
    if s.chars().count() > max {
        return Err(format!("{what} is longer than {max} characters."));
    }
    Ok(())
}

/// Checks one part's items; answers them as they are kept.
fn check_items(part: &str, items: &[Value]) -> Result<(), String> {
    if items.len() > 500 {
        return Err(format!("{part}: more than 500 items."));
    }
    let mut ids = std::collections::HashSet::new();
    for it in items {
        if !it.is_object() {
            return Err(format!("{part}: an item is not an object."));
        }
        let id = match part {
            "guides" => text(it, "provider"),
            "localModels" => text(it, "name"),
            "modelNotes" | "modelStrength" => text(it, "model"),
            "paidRoles" => text(it, "agent"),
            "relays" => text(it, "address"),
            _ => text(it, "id"),
        };
        // PLAN-MULTI-RELAY 2: a relay is known by its address (it may carry #pin=), checked like a typed one.
        if part == "relays" {
            let address = crate::relay_list::check_item(it).map_err(|e| format!("{part}: {e}"))?;
            if !ids.insert(crate::relay_list::same_key(&address)) {
                return Err(format!("{part}: {address} appears twice."));
            }
            continue;
        }
        let shown = if id.is_empty() { "(none)" } else { id };
        // PLAN-VOICE-HANDS 19: a strength row's pattern may have "*" anywhere ("gemini*pro").
        let bare = if part == "modelStrength" {
            id.replace('*', "")
        } else {
            id.trim_end_matches('*').to_string()
        };
        if !id_ok(&bare) {
            return Err(format!("{part}: a bad name or id: {shown}."));
        }
        // A local model may be listed once per role (a coder and a chat model of the same name).
        let unique = if part == "localModels" {
            format!("{id}|{}", text(it, "role"))
        } else {
            id.to_string()
        };
        if !ids.insert(unique) {
            return Err(format!("{part}: {id} appears twice."));
        }
        match part {
            "freeProviders" => {
                if !matches!(text(it, "how"), "key" | "sign-in") {
                    return Err(format!(
                        "{part}: {id}: \"how\" must be \"key\" or \"sign-in\"."
                    ));
                }
                if !https(text(it, "url")) {
                    return Err(format!(
                        "{part}: {id}: the address must start with https://."
                    ));
                }
                long(&format!("{part}: {id}: the note"), text(it, "note"), 400)?;
            }
            "localModels" => {
                if !matches!(text(it, "role"), "coder" | "chat") {
                    return Err(format!(
                        "{part}: {id}: \"role\" must be \"coder\" or \"chat\"."
                    ));
                }
                let size = it.get("sizeGb").and_then(Value::as_f64).unwrap_or(0.0);
                if !(size > 0.0 && size < 2000.0) {
                    return Err(format!("{part}: {id}: sizeGb must be a size in GB."));
                }
                long(&format!("{part}: {id}: the note"), text(it, "note"), 200)?;
            }
            "modelStrength" => {
                let score = it.get("score").and_then(Value::as_f64).unwrap_or(-1.0);
                if !(0.0..=100.0).contains(&score) {
                    return Err(format!(
                        "{part}: {id}: score must be a number from 0 to 100."
                    ));
                }
            }
            "modelNotes" => {
                if !matches!(text(it, "tools"), "" | "reliable" | "unreliable") {
                    return Err(format!(
                        "{part}: {id}: \"tools\" must be \"reliable\", \"unreliable\" or left out."
                    ));
                }
                long(&format!("{part}: {id}: good"), text(it, "good"), 200)?;
                long(
                    &format!("{part}: {id}: problems"),
                    text(it, "problems"),
                    300,
                )?;
                if text(it, "good").is_empty()
                    && text(it, "problems").is_empty()
                    && text(it, "tools").is_empty()
                {
                    return Err(format!("{part}: {id}: the note says nothing."));
                }
            }
            "claudeModels" => {
                let price_ok = it["price"].as_array().is_some_and(|a| {
                    a.len() == 2
                        && a.iter()
                            .all(|p| p.as_f64().is_some_and(|p| (0.0..1000.0).contains(&p)))
                });
                if !price_ok {
                    return Err(format!(
                        "{part}: {id}: \"price\" must be [input, output] in US dollars per million tokens."
                    ));
                }
                let r: crate::claude_models::ModelRow = serde_json::from_value(it.clone())
                    .map_err(|e| format!("{part}: {id}: {e}."))?;
                if r.label.trim().is_empty() || r.label.chars().count() > 40 {
                    return Err(format!(
                        "{part}: {id}: \"label\" must be a name up to 40 characters."
                    ));
                }
                if r.family.is_empty()
                    || r.family.len() > 20
                    || !r.family.chars().all(|c| c.is_ascii_lowercase())
                {
                    return Err(format!(
                        "{part}: {id}: \"family\" must be a lowercase word (\"opus\")."
                    ));
                }
                if !matches!(r.status.as_str(), "served" | "retiring" | "retired") {
                    return Err(format!(
                        "{part}: {id}: \"status\" must be \"served\", \"retiring\" or \"retired\"."
                    ));
                }
                if !r.retires.is_empty() && !is_date(&r.retires) {
                    return Err(format!("{part}: {id}: \"retires\" must be a date."));
                }
            }
            // PLAN-VOICE-HANDS 38: a paid agent's voice roles, its cheapest fast talker and its balanced reviewer, each a
            // model id or a family word ("haiku", "opus").
            "paidRoles" => {
                for role in ["talker", "reviewer"] {
                    let m = text(it, role);
                    if !id_ok(m) {
                        return Err(format!(
                            "{part}: {id}: \"{role}\" must be a model id or a family word (\"opus\")."
                        ));
                    }
                }
            }
            "responses" => {
                let r: Response = serde_json::from_value(it.clone())
                    .map_err(|e| format!("{part}: {id}: {e}."))?;
                if r.when.trim().is_empty() || r.when.len() > 200 {
                    return Err(format!(
                        "{part}: {id}: \"when\" must be a pattern up to 200 characters."
                    ));
                }
                if r.pattern().is_none() {
                    return Err(format!(
                        "{part}: {id}: \"when\" is not a pattern that reads."
                    ));
                }
                match r.act.as_str() {
                    "wait" if (1..=120).contains(&r.minutes) => {}
                    "wait" => return Err(format!("{part}: {id}: a wait is 1 to 120 minutes.")),
                    "tell" => {}
                    _ => {
                        return Err(format!(
                            "{part}: {id}: \"do\" must be \"wait\" or \"tell\"."
                        ));
                    }
                }
                if r.say.trim().is_empty() {
                    return Err(format!("{part}: {id}: \"say\" is empty."));
                }
                long(&format!("{part}: {id}: say"), &r.say, 600)?;
            }
            _ => {
                // Guides: their steps are checked by the window's own guide check; here only the shape.
                if !it.get("steps").is_some_and(Value::is_array) {
                    return Err(format!("{part}: {id}: a guide needs its steps."));
                }
            }
        }
    }
    Ok(())
}

/// Reads a release for Jagnar `app` (its version): every part is checked, also the ones it skips, so a release with
/// a broken part is refused everywhere.
pub fn parse(text_in: &str, app: &str) -> Result<Pack, String> {
    let v: Value = serde_json::from_str(text_in)
        .map_err(|_| "The knowledge release is not JSON.".to_string())?;
    let format = v["format"].as_u64().unwrap_or(0);
    if format > FORMAT {
        return Err("This knowledge release needs a newer Jagnar.".into());
    }
    if format != FORMAT {
        return Err("The knowledge release has no format 2.".into());
    }
    let version = v["version"]
        .as_u64()
        .filter(|n| *n >= 1)
        .ok_or("The knowledge release has no version.")?;
    let published = text(&v, "published").to_string();
    if !is_date(&published) {
        return Err("The knowledge release has no publishing date.".into());
    }
    let note = text(&v, "note").to_string();
    long("The note", &note, 500)?;
    let parts = v["parts"]
        .as_object()
        .ok_or("The knowledge release has no parts.")?;
    let mut pack = Pack {
        version,
        published,
        note,
        ..Pack::default()
    };
    for (name, part) in parts {
        if !PARTS.contains(&name.as_str()) {
            // A kind this Jagnar does not know yet: a newer one uses it.
            pack.skipped.push(name.clone());
            continue;
        }
        let needs = text(part, "needs");
        if !is_version(needs) {
            return Err(format!("{name}: \"needs\" must be a Jagnar version."));
        }
        let items = part["items"]
            .as_array()
            .ok_or(format!("{name}: no items."))?;
        check_items(name, items)?;
        let checked_on = text(part, "checkedOn");
        if !checked_on.is_empty() && !is_date(checked_on) {
            return Err(format!("{name}: checkedOn must be a date."));
        }
        if crate::claude_update::is_newer(needs, app) {
            pack.skipped.push(name.clone());
            continue;
        }
        let mut kept = json!({"items": items});
        if !checked_on.is_empty() {
            kept["checkedOn"] = json!(checked_on);
        }
        pack.parts.insert(name.clone(), kept);
    }
    pack.skipped.sort();
    if pack.parts.is_empty() && pack.skipped.is_empty() {
        return Err("The knowledge release brings nothing.".into());
    }
    Ok(pack)
}

fn flag(db: &Db, key: &str) -> Option<Value> {
    db.conn()
        .query_row("SELECT value FROM flags WHERE key = ?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
}

fn set_flag(db: &Db, key: &str, value: &Value) -> Result<(), String> {
    db.conn()
        .execute(
            "INSERT INTO flags (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value.to_string(), now()],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

const APP: &str = env!("CARGO_PKG_VERSION");

/// The release this machine keeps, its signature checked again, or None.
pub fn kept_with(db: &Db, key: &str, app: &str) -> Option<Pack> {
    let k = flag(db, KEPT)?;
    let (body, sig) = (k["body"].as_str()?, k["sig"].as_str()?);
    knowledge::verify(body.as_bytes(), sig, key).ok()?;
    parse(body, app).ok()
}

pub fn kept(db: &Db) -> Option<Pack> {
    kept_with(db, &trusted_key(), APP)
}

/// The smart responses this machine knows (none without a release).
pub fn responses(db: &Db) -> Vec<Response> {
    kept(db).map(|p| p.responses()).unwrap_or_default()
}

/// Takes a fetched release: its signature must match and it must be newer than the kept one (never an older one).
/// Answers the pack when it was taken.
pub fn take(db: &Db, body: &str, sig: &str, key: &str, app: &str) -> Result<Option<Pack>, String> {
    knowledge::verify(body.as_bytes(), sig, key)?;
    let pack = parse(body, app)?;
    if kept_with(db, key, app).is_some_and(|k| k.version >= pack.version) {
        return Ok(None);
    }
    set_flag(db, KEPT, &json!({"body": body, "sig": sig}))?;
    Ok(Some(pack))
}

fn fetch_pair(url: &str) -> Result<(String, String), String> {
    if !url.starts_with("https://") && !local(url) {
        return Err("Knowledge is only fetched over https.".into());
    }
    let body = crate::master_update::fetch_bytes(url)?
        .ok_or(format!("{url} has no knowledge release yet."))?;
    let sig = crate::master_update::fetch_bytes(&format!("{url}.sig"))?
        .ok_or(format!("{url}.sig is missing."))?;
    if body.len() > 1024 * 1024 {
        return Err("The knowledge release is bigger than 1 MB.".into());
    }
    Ok((
        String::from_utf8(body)
            .map_err(|_| "The knowledge release is not UTF-8 text.".to_string())?,
        String::from_utf8_lossy(&sig).trim().to_string(),
    ))
}

/// The Inbox line a taken release leaves.
pub fn inbox_item(pack: &Pack) -> crate::inbox::NewItem {
    let mut lines = vec![];
    if !pack.note.is_empty() {
        lines.push(pack.note.clone());
    }
    let s = pack.summary();
    if !s.is_empty() {
        lines.push(format!("It knows now: {s}."));
    }
    if !pack.skipped.is_empty() {
        lines.push("Some of it needs a newer Jagnar and comes with the next update.".into());
    }
    crate::inbox::NewItem {
        kind_of: "info".into(),
        kind: "knowledge".into(),
        title: format!("Jagnar learned something new (knowledge {})", pack.version),
        text: lines.join("\n"),
        key: Some(format!("{INBOX_KEY}{}", pack.version)),
        open: Some(json!({"label": "Look at it", "view": "agents"})),
        form: None,
        source: None,
    }
}

/// One look for a newer release (with the app update check): taken by itself when found, with one Inbox line told
/// through `tell`. The result of the look is kept for the state.
pub fn check_with(db: &Db, url: &str, key: &str, app: &str, tell: &dyn Fn(&Value)) -> Value {
    let result = fetch_pair(url).and_then(|(body, sig)| take(db, &body, &sig, key, app));
    let error = match &result {
        Ok(Some(pack)) => {
            if let Ok((added, new)) = crate::inbox::add_new(db, &inbox_item(pack))
                && new
            {
                tell(&json!({"change": "add", "item": added, "new": new}));
            }
            String::new()
        }
        Ok(None) => String::new(),
        Err(e) => e.clone(),
    };
    // Older knowledge lines go once a newer release is kept: the line of an earlier release, and a window's
    // "Newer knowledge from Jagnar (version 1)" from before 0.1.60, whose Yes no longer exists.
    if let Some(kept) = kept_with(db, key, app) {
        let now_key = format!("{INBOX_KEY}{}", kept.version);
        let old: Vec<String> = crate::inbox::list(db)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| i.key)
            .filter(|k| k.starts_with(INBOX_KEY) && *k != now_key)
            .collect();
        for k in old {
            if crate::inbox::resolve(db, &k).unwrap_or(false) {
                tell(&json!({"change": "remove", "item": null}));
            }
        }
    }
    let _ = set_flag(db, CHECKED, &json!({"at": now(), "error": error}));
    state_with(db, key, app)
}

pub fn check(db: &Db, tell: &dyn Fn(&Value)) -> Value {
    check_with(db, &url(), &trusted_key(), APP, tell)
}

/// What the window shows: the kept release's parts for this Jagnar, and the last look.
pub fn state_with(db: &Db, key: &str, app: &str) -> Value {
    let c = flag(db, CHECKED).unwrap_or(Value::Null);
    json!({
        "release": kept_with(db, key, app),
        "checkedAt": c["at"].as_i64().unwrap_or(0),
        "error": c["error"].as_str().unwrap_or(""),
    })
}

pub fn state(db: &Db) -> Value {
    state_with(db, &trusted_key(), APP)
}

#[cfg(test)]
#[path = "knowledge_pack_tests.rs"]
mod tests;
