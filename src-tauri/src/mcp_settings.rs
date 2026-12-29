//! PLAN-SELF 3: the chats' tools for Jagnar's own settings on this computer. Owner 2026-12-27: the chats and the voice
//! are built on Jagnar, so "what is my wake word" or "set the listening sign to the bubble" must work from a chat.
//!
//! `settings_get` reads the settings the master keeps (settings.rs; the voice's under the "voice" key, with their
//! defaults filled in by voice::settings_of). Secrets never come out: a value under a name that looks like a key,
//! token, password, secret or credential shows only as "set" or "not set" (any casing, at any depth), and model keys
//! are never read: the master says only whether a provider has one. Addresses, emails and commands are left out.
//!
//! `settings_set` changes one plain value (asked every time: agent::SETTINGS_SET_TOOL, the user's Allow for that key
//! and that value). The voice's go through the master's `voice_set`, the rest through `settings_set`, which tells the
//! windows that follow the settings, so the change shows there and their next save carries it.

use serde_json::{Map, Value, json};

/// The two tools as the chats see them.
pub fn tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "settings_get",
            "description": "Read Jagnar's settings on this computer (what Settings shows). `part`: \"voice\" (the voice: wake, wake_name = the user's own calling name besides Jagnar, wake_words, sign = how it shows it listens: \"notice\" or \"bubble\", stay = keep listening, read_replies, user_name, personality, speed, languages ...), \"app\" (everything else: appearance, updates, notifications, agents, models, memory, chat handover ...), or one dotted name like \"voice.sign\" or \"appearance.uiScale\"; empty = all. Keys, tokens and passwords show only as set or not set; addresses are left out. Use it to answer questions about Jagnar's settings instead of guessing, and before settings_set.",
            "inputSchema": {"type": "object", "properties": {
                "part": {"type": "string", "description": "\"voice\", \"app\", a dotted name, or empty for all."}
            }}
        }),
        json!({
            "name": "settings_set",
            "description": "Change one of Jagnar's settings on this computer: one plain value (true or false, a number, a text, or a list of texts) under its dotted name as settings_get shows it, like \"voice.sign\" to \"bubble\". The new value must be of the same kind as the old one. Jagnar asks the user Allow / Deny first, every time; a Deny means: leave it as it is, and say so. The answer says the old and the new value, and the Settings page shows the change. Keys, tokens, passwords, addresses and commands are never changed here: the user sets those in Settings.",
            "inputSchema": {"type": "object", "properties": {
                "key": {"type": "string", "description": "The dotted name, as settings_get shows it."},
                "value": {"description": "The new value, of the same kind as the old one."},
                "say": {"type": "string", "description": "The question the user is asked, naming the change (\"Set the listening sign to the bubble?\")."}
            }, "required": ["key", "value", "say"]}
        }),
    ]
}

/// Words in a setting's name that mark a secret (compared without case, `_` or `-`).
const SECRET_WORDS: [&str; 10] = [
    "key",
    "token",
    "password",
    "passwd",
    "secret",
    "credential",
    "pairing",
    "auth",
    "cookie",
    "private",
];

/// Names whose values are addresses, places on other machines or commands: left out.
const LEFT_OUT_NAMES: [&str; 13] = [
    "url",
    "relay",
    "server",
    "serverdir",
    "target",
    "host",
    "address",
    "email",
    "ip",
    "endpoint",
    "command",
    "start",
    "identity",
];

/// The window's own keys: never a machine's setting.
const WINDOW_KEYS: [&str; 2] = ["masters", "account"];

const LEFT_OUT: &str = "(left out)";
/// A longer list shows only how many items it has; a longer text is cut.
const LIST_SHOWN: usize = 12;
const TEXT_SHOWN: usize = 200;

fn norm(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a setting's name marks a secret.
pub fn secret_name(name: &str) -> bool {
    let n = norm(name);
    SECRET_WORDS.iter().any(|w| n.contains(w))
}

/// Whether a setting's value is left out by its name (an address, a command).
fn left_out_name(name: &str) -> bool {
    let n = norm(name);
    LEFT_OUT_NAMES.contains(&n.as_str())
        || n.ends_with("url")
        || n.ends_with("email")
        || n.ends_with("address")
}

/// Whether a text looks like an address: a link, an email, user@host, or an IP address.
fn address_like(s: &str) -> bool {
    let t = s.trim();
    if t.contains("://") {
        return true;
    }
    if let Some((a, b)) = t.split_once('@')
        && !a.is_empty()
        && !b.is_empty()
        && !t.contains(char::is_whitespace)
    {
        return true;
    }
    let parts: Vec<&str> = t.split(['.', ':']).collect();
    parts.len() >= 4
        && parts
            .iter()
            .take(4)
            .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
}

/// "set" or "not set" for a secret's value.
fn presence(v: &Value) -> &'static str {
    let empty = match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::Number(_) => false,
    };
    if empty { "not set" } else { "set" }
}

/// A value as a chat may see it, under its setting's name.
fn clean_at(name: &str, v: &Value) -> Value {
    if secret_name(name) {
        return json!(presence(v));
    }
    if left_out_name(name) && presence(v) == "set" {
        return json!(LEFT_OUT);
    }
    match v {
        Value::String(s) if address_like(s) => json!(LEFT_OUT),
        Value::String(s) if s.chars().count() > TEXT_SHOWN => {
            json!(format!(
                "{}…",
                s.chars().take(TEXT_SHOWN).collect::<String>()
            ))
        }
        Value::Array(a) if a.len() > LIST_SHOWN => json!(format!("[{} items]", a.len())),
        Value::Array(a) => Value::Array(a.iter().map(|x| clean_at("", x)).collect()),
        Value::Object(o) => clean_object(o),
        _ => v.clone(),
    }
}

fn clean_object(o: &Map<String, Value>) -> Value {
    Value::Object(o.iter().map(|(k, x)| (k.clone(), clean_at(k, x))).collect())
}

/// The voice's settings and the rest ("app"), cleaned for a chat.
fn parts(all: &Map<String, Value>) -> (Value, Value) {
    let voice = crate::voice::settings_of(all);
    let app: Map<String, Value> = all
        .iter()
        .filter(|(k, _)| {
            k.as_str() != crate::voice::SETTINGS_KEY && !WINDOW_KEYS.contains(&k.as_str())
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (clean_at("voice", &voice), clean_object(&app))
}

fn lookup<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |at, seg| match at {
        Value::Object(o) => o.get(*seg),
        Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

const GET_NOTE: &str = "Keys, tokens and passwords show only as set or not set; addresses and commands are left out. \
Change one value with settings_set (the user is asked first).";

/// `settings_get`'s text from the kept settings (`all`, as the master's `settings_get` answers them).
pub fn get_text(all: &Map<String, Value>, part: &str) -> Result<String, String> {
    let (voice, app) = parts(all);
    let part = part.trim().trim_matches('.');
    let body = match part.to_lowercase().as_str() {
        "" | "all" => format!("Voice settings: {voice}\nApp settings: {app}"),
        "voice" => format!("Voice settings: {voice}"),
        "app" => format!("App settings: {app}"),
        _ => {
            let segs: Vec<&str> = part.split('.').map(str::trim).collect();
            let found = if segs[0].eq_ignore_ascii_case(crate::voice::SETTINGS_KEY) {
                lookup(&voice, &segs[1..])
            } else {
                lookup(&app, &segs)
            };
            match found {
                Some(v) => format!("{part}: {v}"),
                None => {
                    let tops: Vec<&String> = app
                        .as_object()
                        .map(|o| o.keys().collect())
                        .unwrap_or_default();
                    return Err(format!(
                        "No setting named {part}. Parts: voice (voice.<name>), app; the app's are: {}.",
                        tops.iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        }
    };
    Ok(format!("{body}\n{GET_NOTE}"))
}

/// Where a change goes.
#[derive(Debug, PartialEq)]
pub enum Target {
    /// The voice's own settings (`voice_set`): the keys and values to merge in.
    Voice(Map<String, Value>),
    /// A machine setting (`settings_set`): the whole new value of its top key.
    App(String, Value),
}

/// One change, checked: what it was, what it becomes and where it goes.
#[derive(Debug)]
pub struct Change {
    pub key: String,
    pub old: Value,
    pub new: Value,
    pub target: Target,
}

fn plain(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::Number(_) | Value::String(_))
}

/// The new value in the old one's kind: a text that holds JSON of the old kind ("true", "1.2") is taken as that.
fn same_kind(old: &Value, new: &Value) -> Option<Value> {
    let kind = |v: &Value| match v {
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        _ => 0,
    };
    let fits = |v: &Value| {
        kind(v) == kind(old)
            && match v {
                Value::Array(a) => a.iter().all(plain),
                _ => plain(v),
            }
    };
    if fits(new) {
        return Some(new.clone());
    }
    if let (Value::String(s), false) = (new, old.is_string()) {
        return serde_json::from_str::<Value>(s.trim()).ok().filter(fits);
    }
    None
}

fn set_at(v: &mut Value, path: &[&str], new: Value) -> bool {
    let Some((first, rest)) = path.split_first() else {
        *v = new;
        return true;
    };
    let next = match v {
        Value::Object(o) => o.get_mut(*first),
        Value::Array(a) => first.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
        _ => None,
    };
    next.is_some_and(|n| set_at(n, rest, new))
}

/// Checks one `settings_set` change against the kept settings.
pub fn plan_change(all: &Map<String, Value>, key: &str, value: &Value) -> Result<Change, String> {
    let key = key.trim().trim_matches('.');
    let segs: Vec<&str> = key.split('.').map(str::trim).collect();
    if key.is_empty() || segs.iter().any(|s| s.is_empty()) {
        return Err("Give the setting's dotted name, as settings_get shows it.".into());
    }
    if segs.iter().any(|s| secret_name(s)) {
        return Err(format!(
            "Nothing was changed: {key} is a key or a secret, and keys are set by the user in Settings, never by a chat."
        ));
    }
    if segs.iter().any(|s| left_out_name(s)) || WINDOW_KEYS.contains(&segs[0]) {
        return Err(format!(
            "Nothing was changed: {key} holds an address, a command or a sign-in; the user changes it in Settings."
        ));
    }
    let voice = segs[0].eq_ignore_ascii_case(crate::voice::SETTINGS_KEY);
    let current = if voice {
        if segs.len() != 2 {
            return Err(format!(
                "Nothing was changed: {key} is not one plain voice setting (voice.<name>, as settings_get shows them)."
            ));
        }
        crate::voice::settings_of(all).get(segs[1]).cloned()
    } else {
        all.get(segs[0])
            .and_then(|top| lookup(top, &segs[1..]))
            .cloned()
    };
    let Some(old) = current else {
        return Err(format!(
            "Nothing was changed: there is no setting named {key} (settings_get lists them)."
        ));
    };
    if !(plain(&old) || matches!(&old, Value::Array(a) if a.iter().all(plain))) {
        return Err(format!(
            "Nothing was changed: {key} is a group of settings; change one value inside it ({key}.<name>)."
        ));
    }
    if old.as_str().is_some_and(address_like) {
        return Err(format!(
            "Nothing was changed: {key} holds an address; the user changes it in Settings."
        ));
    }
    let Some(new) = same_kind(&old, value) else {
        return Err(format!(
            "Nothing was changed: {key} is {old}, so the new value must be of the same kind, not {value}."
        ));
    };
    if new.as_str().is_some_and(address_like) {
        return Err(
            "Nothing was changed: addresses are set by the user in Settings, not by a chat."
                .to_string(),
        );
    }
    let target = if voice {
        let mut values = Map::new();
        values.insert(segs[1].to_string(), new.clone());
        // Keep listening switched by a chat is the user's own switch, as when switched by hand (owner 2026-12-22).
        if segs[1] == "stay" {
            values.insert(
                "stay_by".into(),
                json!(if new == true { "user" } else { "" }),
            );
        }
        Target::Voice(values)
    } else {
        let mut top = all.get(segs[0]).cloned().unwrap_or(Value::Null);
        if !set_at(&mut top, &segs[1..], new.clone()) {
            return Err(format!("Nothing was changed: {key} could not be reached."));
        }
        Target::App(segs[0].to_string(), top)
    };
    Ok(Change {
        key: key.to_string(),
        old,
        new,
        target,
    })
}

/// What the chat is told after a change was saved.
pub fn changed_text(c: &Change) -> String {
    if c.old == c.new {
        format!("{} was already {}; nothing changed.", c.key, c.new)
    } else {
        format!(
            "Changed {}: {} -> {}. The Settings page shows it now.",
            c.key, c.old, c.new
        )
    }
}

/// The kept settings with, for each model provider, whether it has a key (`has`, by provider id; never the key).
pub fn with_key_presence(
    mut all: Map<String, Value>,
    has: impl Fn(&str) -> bool,
) -> Map<String, Value> {
    if let Some(Value::Array(list)) = all.get_mut("brain").and_then(|b| b.get_mut("providers")) {
        for p in list.iter_mut() {
            let id = p["id"].as_str().unwrap_or("").to_string();
            if !id.is_empty() && p.is_object() {
                p["key"] = json!(has(&id));
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Db;

    /// The settings of a database as the master's `settings_get` answers them.
    fn kept(db: &Db) -> Map<String, Value> {
        crate::settings::get_all(db).unwrap()
    }

    fn all(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn secrets_never_come_out_even_nested_and_in_any_casing() {
        // Owner 2026-12-27: the chats must know Jagnar's settings, but no key, token or password ever goes to a model.
        let db = Db::open_in_memory().unwrap();
        crate::settings::set_many(
            &db,
            &all(json!({
                "brain": {"providers": [{"id": "groq", "name": "Groq", "url": "https://api.groq.com/openai/v1",
                    "API_Key": "gsk-SECRETVALUE1"}]},
                "voice": {"sign": "bubble", "deepgramToken": "dg-SECRETVALUE2", "search_url": "http://10.0.0.5:8080"},
                "remoteAccess": {"enabled": true, "relay": "wss://relay.example.com", "name": "Mac"},
                "memoryDisk": {"mode": "server", "server": "neel@192.168.0.230", "Pass-Word": "hunter2SECRET"},
                "team": {"lead": {"Secret": {"deep": "SECRETVALUE3"}}, "empty_token": ""},
                "notes_mail": "someone@example.com",
                "startup": [{"name": "db", "command": "mysqld --password=SECRETVALUE4"}]
            })),
        )
        .unwrap();
        let text = get_text(&with_key_presence(kept(&db), |id| id == "groq"), "").unwrap();
        for leak in [
            "SECRETVALUE",
            "hunter2",
            "gsk-",
            "dg-",
            "relay.example.com",
            "192.168",
            "10.0.0.5",
            "someone@",
            "api.groq.com",
            "mysqld",
        ] {
            assert!(!text.contains(leak), "{leak} in {text}");
        }
        assert!(text.contains(r#""API_Key":"set""#), "{text}");
        assert!(text.contains(r#""key":"set""#), "{text}");
        assert!(text.contains(r#""deepgramToken":"set""#), "{text}");
        assert!(text.contains(r#""Secret":"set""#), "{text}");
        assert!(text.contains(r#""empty_token":"not set""#), "{text}");
        assert!(text.contains(r#""sign":"bubble""#), "{text}");
        // One dotted setting, and a secret asked for by name still shows only as set.
        assert_eq!(
            get_text(&kept(&db), "voice.sign").unwrap().lines().next(),
            Some(r#"voice.sign: "bubble""#)
        );
        assert!(get_text(&kept(&db), "memoryDisk.pass-word").is_err());
        assert!(
            get_text(&kept(&db), "memoryDisk.Pass-Word")
                .unwrap()
                .starts_with(r#"memoryDisk.Pass-Word: "set""#)
        );
        assert!(get_text(&kept(&db), "nothing.here").is_err());
    }

    #[test]
    fn a_change_checks_the_name_the_kind_and_refuses_secrets_and_addresses() {
        let kept = all(json!({
            "voice": {"sign": "notice", "api_key": "x"},
            "appearance": {"uiScale": 1.0, "minimap": true},
            "remoteAccess": {"relay": "wss://r.example.com", "enabled": true},
            "brain": {"providers": [{"id": "groq"}]}
        }));
        let c = plan_change(&kept, "voice.sign", &json!("bubble")).unwrap();
        assert_eq!(c.target, Target::Voice(all(json!({"sign": "bubble"}))));
        assert_eq!(
            changed_text(&c),
            r#"Changed voice.sign: "notice" -> "bubble". The Settings page shows it now."#
        );
        let c = plan_change(&kept, "appearance.minimap", &json!("false")).unwrap();
        assert_eq!(
            c.target,
            Target::App(
                "appearance".into(),
                json!({"uiScale": 1.0, "minimap": false})
            )
        );
        // Keep listening switched by a chat counts as the user's own switch.
        let c = plan_change(&kept, "voice.stay", &json!(true)).unwrap();
        assert_eq!(
            c.target,
            Target::Voice(all(json!({"stay": true, "stay_by": "user"})))
        );
        for (key, value, why) in [
            ("voice.sign", json!(3), "same kind"),
            ("appearance.uiScale", json!("big"), "same kind"),
            ("voice.api_key", json!("y"), "keys are set by the user"),
            (
                "VOICE.Deepgram_TOKEN",
                json!("y"),
                "keys are set by the user",
            ),
            ("remoteAccess.relay", json!("wss://evil"), "address"),
            ("voice.user_name", json!("me@evil.example"), "address"),
            ("brain.providers", json!([]), "group"),
            ("appearance", json!(1), "group"),
            ("voice.nothing", json!(1), "no setting"),
            ("masters", json!([]), "address, a command or a sign-in"),
        ] {
            let e = plan_change(&kept, key, &value).unwrap_err();
            assert!(
                e.starts_with("Nothing was changed") && e.contains(why),
                "{key}: {e}"
            );
        }
    }
}
