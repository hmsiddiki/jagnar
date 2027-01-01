//! PLAN-MULTI-RELAY 2: the relays a device may use. Jagnar's own relay is built in; more relays come with the
//! signed public knowledge (part `relays`), so adding or stopping a relay needs no app update:
//!
//!   "relays": { "needs": "0.1.120", "items": [
//!     { "address": "wss://203.0.113.7:47443#pin=...", "name": "Bangladesh",
//!       "region": { "country": "BD", "place": "Dhaka" } },
//!     { "address": "wss://de.relay.example", "name": "Germany", "region": { "country": "DE", "place": "Falkenstein" },
//!       "stopped": true } ] }
//!
//! A stopped relay, or one no longer in the kept release, is dropped at the next read. The helpers take a list or a
//! pack, so the linking and picking code can use them on any list; `relays` reads the kept release.

#[cfg(not(phone_core))]
use crate::knowledge_pack::{self, Pack};
use crate::relay_client::{DEFAULT_RELAY, check_relay_url, split_pin};
#[cfg(not(phone_core))]
use crate::store::Db;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where a relay stands: an ISO country code ("SG") and a short place name ("Singapore").
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Region {
    pub country: String,
    pub place: String,
}

/// One relay a device may link to.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayEntry {
    /// `wss://host[:port]`, maybe with `#pin=<sha256>` for a certificate the relay made itself.
    pub address: String,
    pub name: String,
    pub region: Region,
    #[serde(default)]
    pub stopped: bool,
}

/// Jagnar's own relay (relay.jagnar.com, Singapore): always in the list, first.
pub fn default_relay() -> RelayEntry {
    RelayEntry {
        address: DEFAULT_RELAY.to_string(),
        name: "Jagnar relay".into(),
        region: Region {
            country: "SG".into(),
            place: "Singapore".into(),
        },
        stopped: false,
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

fn short(what: &str, s: &str, max: usize) -> Result<(), String> {
    if s.is_empty() || s.chars().count() > max || s.chars().any(char::is_control) {
        return Err(format!("{what} must be a name up to {max} characters."));
    }
    Ok(())
}

/// Checks one `relays` item of a knowledge release; answers its address as it is used.
pub fn check_item(it: &Value) -> Result<String, String> {
    let raw = text(it, "address");
    let shown = if raw.is_empty() { "(none)" } else { raw };
    // An empty address means the default to a typed field; in a list it is a mistake.
    if raw.is_empty() {
        return Err("a relay has no address.".into());
    }
    let address = check_relay_url(raw).map_err(|e| format!("{shown}: {e}"))?;
    short(&format!("{shown}: \"name\""), text(it, "name"), 40)?;
    let region = &it["region"];
    let country = text(region, "country");
    if country.len() != 2 || !country.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(format!(
            "{shown}: \"region\".\"country\" must be a two-letter country code (\"SG\")."
        ));
    }
    short(
        &format!("{shown}: \"region\".\"place\""),
        text(region, "place"),
        40,
    )?;
    if it.get("stopped").is_some_and(|s| !s.is_boolean()) {
        return Err(format!("{shown}: \"stopped\" must be true or false."));
    }
    Ok(address)
}

/// The same relay whatever the case of its scheme and host (the pin is compared as it is).
pub fn same_key(address: &str) -> String {
    let (base, pin) = split_pin(address);
    format!(
        "{}#{}",
        base.trim_end_matches('/').to_ascii_lowercase(),
        pin.unwrap_or("")
    )
}

/// The relays a device may use from a list: the built-in default first, then the listed ones in their order;
/// stopped ones, broken addresses and repeats are dropped. The default stays even when the list marks it stopped
/// (it is the one every Jagnar knows); a listed default only lends it its name and region.
pub fn usable(listed: &[RelayEntry]) -> Vec<RelayEntry> {
    let mut out = vec![default_relay()];
    let mut seen = vec![same_key(DEFAULT_RELAY)];
    for r in listed {
        let Ok(address) = check_relay_url(&r.address) else {
            continue;
        };
        if r.address.trim().is_empty() {
            continue;
        }
        let key = same_key(&address);
        if key == seen[0] {
            out[0].name = r.name.clone();
            out[0].region = r.region.clone();
            continue;
        }
        if r.stopped || seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(RelayEntry {
            address,
            ..r.clone()
        });
    }
    out
}

#[cfg(not(phone_core))]
/// The relays from a knowledge release, or the default alone without one.
pub fn from_pack(pack: Option<&Pack>) -> Vec<RelayEntry> {
    usable(&pack.map(Pack::relays).unwrap_or_default())
}

#[cfg(not(phone_core))]
/// The relays from the release this machine keeps, checked with `key` for Jagnar `app`.
pub fn relays_with(db: &Db, key: &str, app: &str) -> Vec<RelayEntry> {
    from_pack(knowledge_pack::kept_with(db, key, app).as_ref())
}

#[cfg(not(phone_core))]
/// The relays this device may use now.
pub fn relays(db: &Db) -> Vec<RelayEntry> {
    from_pack(knowledge_pack::kept(db).as_ref())
}

#[cfg(all(test, not(phone_core)))]
#[path = "relay_list_tests.rs"]
mod tests;
