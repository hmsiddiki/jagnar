//! Set up like my other device (O1-S): each signed-in device with synced memory keeps a sealed set-up copy on the
//! account (`<device>.qxs`, sealed with the account's memory key like the memory itself): the settings that travel,
//! which tools it has, and its model keys. A new device can copy another device's set-up once, when the user says Yes:
//! settings (ticked), keys (only when ticked), and the window installs the missing tools with the installers Jagnar
//! already has. No leaves the device as a fresh install. After the copy, each device keeps its own settings.

use crate::memory_account::Ctx;
use crate::memory_key::MemKey;
use base64::Engine;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
/// The settings that travel. Everything else belongs to the machine (projects, folders, servers, pairings, start-up
/// list, remote access, backups, the memory disk choice, run rules per project, window sizes).
pub const TRAVEL: &[&str] = &[
    "ai",
    "agent",
    "compression",
    "agents",
    "monthlyBudgetUsd",
    "memoryContext",
    "memoryBudget",
    "brain",
    "team",
    "approveMinutes",
    "appearance",
    "updates",
    "languages",
    "chatHandover",
    "chatCleanupDays",
    "notifications",
    "omniMuted",
    "tabsFollowProject",
];
/// Parts of travelling settings that name something on one machine: kept as they are here.
const STAY: &[(&str, &str)] = &[("languages", "xdebugFile"), ("languages", "toolsOff")];
/// What a machine remembers of its last written copy (a hash), so it writes only when something changed.
const SEEN_KEY: &str = "setupCopySeen";
/// The tools a set-up can need, as the installers name them.
pub const TOOLS: &[&str] = &["claude", "node", "omniroute", "ollama"];

/// The settings of `all` that travel, with the parts that name this machine taken out.
pub fn travel(all: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for k in TRAVEL {
        if let Some(v) = all.get(*k) {
            out.insert((*k).into(), v.clone());
        }
    }
    for (k, part) in STAY {
        if let Some(Value::Object(o)) = out.get_mut(*k) {
            o.remove(*part);
        }
    }
    // An agent's own address (a proxy on that computer) stays with that computer.
    if let Some(Value::Object(agents)) = out.get_mut("agents") {
        for a in agents.values_mut() {
            if let Value::Object(a) = a {
                a.remove("baseUrl");
            }
        }
    }
    out
}

/// The values to write here from a copy's travelling settings: what names this machine stays as it is here.
pub fn merged(here: &Map<String, Value>, copy: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in copy {
        if !TRAVEL.contains(&k.as_str()) {
            continue;
        }
        let mut v = v.clone();
        for (sk, part) in STAY {
            if sk == k
                && let (Value::Object(o), Some(h)) =
                    (&mut v, here.get(k).and_then(|h| h.get(*part)))
            {
                o.insert((*part).into(), h.clone());
            }
        }
        if k == "agents"
            && let Value::Object(agents) = &mut v
        {
            for (name, a) in agents.iter_mut() {
                if let Value::Object(a) = a {
                    a.remove("baseUrl");
                    if let Some(u) = here
                        .get("agents")
                        .and_then(|h| h.get(name))
                        .and_then(|h| h.get("baseUrl"))
                    {
                        a.insert("baseUrl".into(), u.clone());
                    }
                }
            }
        }
        out.insert(k.clone(), v);
    }
    out
}

/// Which of the tools this machine has.
pub fn tools_here() -> BTreeMap<String, bool> {
    let t = crate::local_servers::tools();
    BTreeMap::from([
        ("claude".into(), crate::agent::find_claude().is_some()),
        ("node".into(), t.node),
        ("omniroute".into(), t.omniroute),
        ("ollama".into(), t.ollama),
    ])
}

/// The model keys this machine has for the providers in its settings.
fn keys_here(settings: &Map<String, Value>) -> BTreeMap<String, String> {
    providers(settings)
        .into_iter()
        .filter_map(|id| crate::model_keys::get(&id).map(|k| (id, k)))
        .collect()
}

fn providers(settings: &Map<String, Value>) -> Vec<String> {
    settings
        .get("brain")
        .and_then(|b| b["providers"].as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| p["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// This machine's copy, as it is now.
pub fn copy_now(db: &crate::store::Db, keys: BTreeMap<String, String>) -> Value {
    let all = crate::settings::get_all(db).unwrap_or_default();
    json!({
        "format": 1,
        "name": crate::master::hostname(),
        "system": crate::account::DeviceInfo::this_device("").system,
        "settings": travel(&all),
        "tools": tools_here(),
        "keys": keys,
    })
}

fn own_name(ctx: &Ctx) -> String {
    format!("{}.qxs", crate::memory_disk::device(ctx.dir).id)
}

/// Which sign-in wrote this machine's copy when the account last listed it without a name, so a copy whose writer
/// stays nameless is written again only once.
const NAMELESS_KEY: &str = "setupCopyNameless";

/// Writes this machine's copy when it changed since the last write (called at each look while synced memory is on,
/// with the memory state `st` the account gave at that look).
pub fn keep_written(ctx: &Ctx, key: &MemKey, st: &Value) -> Result<bool, String> {
    let all = crate::settings::get_all(ctx.db).unwrap_or_default();
    keep_written_with(ctx, key, st, keys_here(&all))
}

/// The copy must go up again although nothing changed: the account has none of this machine, or the sign-in that
/// wrote it is gone (signed in again since), so other devices would list it without a name.
fn copy_lost(st: &Value, own: &str, all: &Map<String, Value>) -> Option<String> {
    let files = st["files"].as_array()?;
    let Some(f) = files.iter().find(|f| f["name"].as_str() == Some(own)) else {
        return Some(String::new());
    };
    let writer = f["device"].as_str().unwrap_or("");
    let nameless = f["device_name"].as_str().unwrap_or("").is_empty();
    (nameless && all.get(NAMELESS_KEY).and_then(Value::as_str) != Some(writer))
        .then(|| writer.to_string())
}

/// The same with the keys given (tests never read the real credential store).
pub fn keep_written_with(
    ctx: &Ctx,
    key: &MemKey,
    st: &Value,
    keys: BTreeMap<String, String>,
) -> Result<bool, String> {
    let all = crate::settings::get_all(ctx.db).unwrap_or_default();
    let lost = copy_lost(st, &own_name(ctx), &all);
    let copy = copy_now(ctx.db, keys);
    let plain = serde_json::to_vec(&copy).map_err(|e| e.to_string())?;
    let hash: String = Sha256::digest(&plain)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        + &key.id();
    if lost.is_none() && all.get(SEEN_KEY).and_then(Value::as_str) == Some(hash.as_str()) {
        return Ok(false);
    }
    let mut with_time = copy;
    with_time["at"] = json!(crate::store::now());
    let sealed = key.seal(&serde_json::to_vec(&with_time).map_err(|e| e.to_string())?)?;
    ctx.site.call(
        "PUT",
        &format!("memory/files/{}", own_name(ctx)),
        Some(&json!({"data": B64.encode(sealed), "key_id": key.id()})),
    )?;
    let mut m = Map::new();
    m.insert(SEEN_KEY.into(), json!(hash));
    if let Some(writer) = lost.filter(|w| !w.is_empty()) {
        m.insert(NAMELESS_KEY.into(), json!(writer));
    }
    crate::settings::set_many(ctx.db, &m)?;
    Ok(true)
}

/// Another device's set-up copy, as the account lists it (no key needed to list).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub file: String,
    pub name: String,
    pub system: String,
    pub at: i64,
}

/// The other devices' copies, newest first.
pub fn list(ctx: &Ctx) -> Result<Vec<Listed>, String> {
    let st = ctx.site.call("GET", "memory", None)?;
    let own = own_name(ctx);
    let mut out: Vec<Listed> = st["files"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|f| {
            let file = f["name"].as_str()?.to_string();
            (file.ends_with(".qxs") && file != own).then(|| Listed {
                file,
                name: f["device_name"].as_str().unwrap_or("").to_string(),
                system: f["device_system"].as_str().unwrap_or("").to_string(),
                at: f["at"].as_i64().unwrap_or(0),
            })
        })
        .collect();
    out.sort_by_key(|l| std::cmp::Reverse(l.at));
    Ok(out)
}

fn read(ctx: &Ctx, file: &str) -> Result<Value, String> {
    if !file.ends_with(".qxs") || file.contains('/') {
        return Err("That is not a set-up copy.".into());
    }
    let key = ctx
        .keys
        .key()
        .ok_or_else(|| "This device does not have your account's memory key yet.".to_string())?;
    let v = ctx
        .site
        .call("GET", &format!("memory/files/{file}"), None)?;
    let sealed = B64
        .decode(v["data"].as_str().unwrap_or(""))
        .map_err(|_| "The site sent a set-up copy that is not base64.".to_string())?;
    serde_json::from_slice(&key.open(&sealed)?).map_err(|e| e.to_string())
}

/// What copying a device's set-up would do here.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub name: String,
    pub system: String,
    pub at: i64,
    /// The travelling settings it has.
    pub settings: Vec<String>,
    /// The providers it has keys for.
    pub keys: Vec<String>,
    /// Tools it has that this machine lacks.
    pub missing: Vec<String>,
    /// Models on its Ollama (the window offers to get them here, with what fits).
    pub local_models: Vec<String>,
}

pub fn preview(ctx: &Ctx, file: &str) -> Result<Preview, String> {
    let c = read(ctx, file)?;
    let settings: Vec<String> = c["settings"]
        .as_object()
        .map(|o| {
            o.keys()
                .filter(|k| TRAVEL.contains(&k.as_str()))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let here = tools_here();
    let missing = TOOLS
        .iter()
        .filter(|t| c["tools"][**t].as_bool() == Some(true) && here.get(**t) != Some(&true))
        .map(|t| (*t).to_string())
        .collect();
    let local_models = c["settings"]["brain"]["models"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["id"].as_str()?.strip_prefix("ollama/").map(String::from))
                .collect()
        })
        .unwrap_or_default();
    // The name the account gives the device (renamed on the website or in the app), else its computer name.
    let listed = list(ctx)
        .ok()
        .and_then(|l| l.into_iter().find(|l| l.file == file));
    let pick = |site: Option<String>, own: &str| {
        site.filter(|s| !s.is_empty())
            .unwrap_or_else(|| own.to_string())
    };
    Ok(Preview {
        name: pick(
            listed.as_ref().map(|l| l.name.clone()),
            c["name"].as_str().unwrap_or(""),
        ),
        system: pick(listed.map(|l| l.system), c["system"].as_str().unwrap_or("")),
        at: c["at"].as_i64().unwrap_or(0),
        settings,
        keys: c["keys"]
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default(),
        missing,
        local_models,
    })
}

/// What copying did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub settings: usize,
    pub keys: Vec<String>,
    /// Keys that could not be kept here (a server reads them from its environment), with why.
    pub key_problems: Vec<String>,
}

/// Copies a device's set-up here, once: its travelling settings (what names this machine stays), and its keys only
/// when `with_keys`. Marks the offer as done.
pub fn apply(
    ctx: &Ctx,
    file: &str,
    with_settings: bool,
    with_keys: bool,
) -> Result<Applied, String> {
    apply_with(ctx, file, with_settings, with_keys, &|id, k| {
        crate::model_keys::set(id, k)
    })
}

/// The same with where keys are kept given (tests never write the real credential store).
pub fn apply_with(
    ctx: &Ctx,
    file: &str,
    with_settings: bool,
    with_keys: bool,
    keep_key: &dyn Fn(&str, &str) -> Result<(), String>,
) -> Result<Applied, String> {
    let c = read(ctx, file)?;
    let here = crate::settings::get_all(ctx.db)?;
    let mut done = Applied {
        settings: 0,
        keys: Vec::new(),
        key_problems: Vec::new(),
    };
    let mut values = if with_settings {
        merged(&here, c["settings"].as_object().unwrap_or(&Map::new()))
    } else {
        Map::new()
    };
    done.settings = values.len();
    if with_keys && let Some(keys) = c["keys"].as_object() {
        for (id, k) in keys {
            let Some(k) = k.as_str() else { continue };
            match keep_key(id, k) {
                Ok(()) => done.keys.push(id.clone()),
                Err(e) => done.key_problems.push(format!("{id}: {e}")),
            }
        }
    }
    values.insert(OFFER_KEY.into(), json!("done"));
    crate::settings::set_many(ctx.db, &values)?;
    Ok(done)
}

/// The machine's answer to the offer: "" (not asked yet), "no" or "done" (kept in its own settings, never travels).
pub const OFFER_KEY: &str = "setupOffer";

#[cfg(test)]
#[path = "setup_copy_tests.rs"]
mod tests;
