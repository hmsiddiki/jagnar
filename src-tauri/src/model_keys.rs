//! Model providers' keys on this machine (Milestone 24; per machine since 24z3 D1). The desktop build keeps them in
//! the system's credential store; a server build (no credential store) reads `JAGNAR_KEY_<PROVIDER>` from its
//! environment, and the window cannot add or remove them there. Either build also takes the environment variable when
//! the store has none. The key itself never goes to the window.
//!
//! A master that runs as its own program on a desktop keeps its keys under names of its own (`master-models:<id>`), so
//! a master on the same computer as the window never shares This PC's keys (`models:<id>`).

use std::sync::atomic::{AtomicBool, Ordering};

static MASTER: AtomicBool = AtomicBool::new(false);

/// Called once by a master at start-up: its keys get its own names in the credential store.
pub fn use_master_names() {
    MASTER.store(true, Ordering::Relaxed);
}

/// Whether this program is a master with names of its own (a master on This PC's own data is not).
pub fn is_master() -> bool {
    MASTER.load(Ordering::Relaxed)
}

fn entry(endpoint: &str) -> String {
    entry_for(MASTER.load(Ordering::Relaxed), endpoint)
}

fn entry_for(master: bool, endpoint: &str) -> String {
    if master {
        format!("master-models:{endpoint}")
    } else {
        format!("models:{endpoint}")
    }
}

/// Where this build keeps model keys: "store" (the credential store) or "environment" (a server).
pub fn kind() -> &'static str {
    crate::secrets::kind()
}

/// The environment variable that holds a provider's key: `JAGNAR_KEY_OPENROUTER` for `openrouter`.
pub fn env_name(endpoint: &str) -> String {
    format!("JAGNAR_KEY_{}", endpoint.to_uppercase().replace('-', "_"))
}

/// A provider's key: the credential store, or the environment variable.
pub fn get(endpoint: &str) -> Option<String> {
    crate::secrets::store::read(&entry(endpoint))
        .or_else(|| crate::brain::env_key(endpoint))
        .filter(|k| !k.trim().is_empty())
}

/// Whether a provider has a key (in any slot, PLAN-ASSISTANT 2).
pub fn has(endpoint: &str) -> bool {
    get(endpoint).is_some() || (2..=MAX_KEYS).any(|s| get_slot(endpoint, s).is_some())
}

/// What a server says when the window tries to save or forget a key.
pub fn env_only(endpoint: &str) -> String {
    format!(
        "This server reads model keys from its environment. Set (or remove) {} where jagnar-master starts, for example in its systemd unit, then restart it.",
        env_name(endpoint)
    )
}

/// Keeps a provider's key (an empty key forgets it). A server build cannot, and says where to set it.
pub fn set(endpoint: &str, key: &str) -> Result<(), String> {
    if kind() == "environment" {
        return Err(env_only(endpoint));
    }
    if key.trim().is_empty() {
        return crate::secrets::store::delete(&entry(endpoint));
    }
    crate::secrets::store::write(&entry(endpoint), key.trim())
        .map_err(|e| format!("The key could not be kept: {e}"))
}

/// The endpoint with this machine's key for it.
pub fn with_key(mut ep: crate::llm::Endpoint) -> crate::llm::Endpoint {
    // The first slot's key, else the first kept one (the first was forgotten, others kept).
    ep.key = get(&ep.id).or_else(|| keys(&ep.id).into_iter().next());
    ep
}

/// PLAN-ASSISTANT 2: keys a provider may have (several Google AI Studio keys; when one hits its limit the next is used).
pub const MAX_KEYS: usize = 5;

/// A key's place in the store: slot 1 is the provider's own entry (as before), others `<id>#<slot>`.
fn slot_name(endpoint: &str, slot: usize) -> String {
    if slot <= 1 {
        endpoint.to_string()
    } else {
        format!("{endpoint}#{slot}")
    }
}

/// The key in one slot (slot 1 also takes the environment variable).
pub fn get_slot(endpoint: &str, slot: usize) -> Option<String> {
    if slot <= 1 {
        return get(endpoint);
    }
    crate::secrets::store::read(&entry(&slot_name(endpoint, slot))).filter(|k| !k.trim().is_empty())
}

/// Keeps (or with an empty key forgets, with its note) the key in one slot.
pub fn set_slot(endpoint: &str, slot: usize, key: &str) -> Result<(), String> {
    if !(1..=MAX_KEYS).contains(&slot) {
        return Err(format!("A provider keeps at most {MAX_KEYS} keys."));
    }
    if key.trim().is_empty() {
        let _ = set_note(endpoint, slot, "");
    }
    if slot == 1 {
        return set(endpoint, key);
    }
    if kind() == "environment" {
        return Err(env_only(endpoint));
    }
    let name = entry(&slot_name(endpoint, slot));
    if key.trim().is_empty() {
        return crate::secrets::store::delete(&name);
    }
    crate::secrets::store::write(&name, key.trim())
        .map_err(|e| format!("The key could not be kept: {e}"))
}

/// The account note the user typed for a key ("work Gmail"); kept beside the key, never the key itself.
pub fn note(endpoint: &str, slot: usize) -> String {
    crate::secrets::store::read(&entry(&format!("{}:note", slot_name(endpoint, slot))))
        .unwrap_or_default()
}

/// Keeps (or with empty text forgets) a key's account note.
pub fn set_note(endpoint: &str, slot: usize, text: &str) -> Result<(), String> {
    let name = entry(&format!("{}:note", slot_name(endpoint, slot)));
    let text: String = text.trim().chars().take(60).collect();
    if text.is_empty() {
        return crate::secrets::store::delete(&name);
    }
    crate::secrets::store::write(&name, &text)
        .map_err(|e| format!("The note could not be kept: {e}"))
}

/// A provider's keys in slot order (empty slots left out).
pub fn keys(endpoint: &str) -> Vec<String> {
    (1..=MAX_KEYS)
        .filter_map(|s| get_slot(endpoint, s))
        .collect()
}

/// The last 4 characters of a key, all the window ever sees of it.
pub fn last4(key: &str) -> String {
    let k: Vec<char> = key.trim().chars().collect();
    k[k.len().saturating_sub(4)..].iter().collect()
}

/// A provider's keys for the window: slot, last 4 characters and note.
pub fn list(endpoint: &str) -> Vec<serde_json::Value> {
    (1..=MAX_KEYS)
        .filter_map(|s| {
            get_slot(endpoint, s).map(
                |k| serde_json::json!({"slot": s, "last4": last4(&k), "note": note(endpoint, s)}),
            )
        })
        .collect()
}

/// The first empty slot after the first (where "Add another key" puts a key), if any.
pub fn free_slot(endpoint: &str) -> Option<usize> {
    (2..=MAX_KEYS).find(|&s| get_slot(endpoint, s).is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_shows_only_its_last_4_characters() {
        assert_eq!(last4("AIzaSyD-abcdWXYZ"), "WXYZ");
        assert_eq!(last4(" ab "), "ab");
        assert_eq!(slot_name("gemini", 1), "gemini");
        assert_eq!(slot_name("gemini", 3), "gemini#3");
    }

    #[test]
    fn a_master_keeps_its_keys_under_names_of_its_own() {
        assert_eq!(entry_for(false, "openrouter"), "models:openrouter");
        assert_eq!(entry_for(true, "openrouter"), "master-models:openrouter");
    }

    #[test]
    fn the_environment_name_matches_the_agents_one() {
        assert_eq!(env_name("open-router"), "JAGNAR_KEY_OPEN_ROUTER");
        let name = env_name("d1test-env");
        // SAFETY: no other test reads or writes this variable.
        unsafe { std::env::set_var(&name, "k1") };
        assert_eq!(crate::brain::env_key("d1test-env").as_deref(), Some("k1"));
        assert!(has("d1test-env"));
        unsafe { std::env::remove_var(&name) };
    }

    #[test]
    fn a_server_says_where_to_set_a_key() {
        let t = env_only("openrouter");
        assert!(t.contains("JAGNAR_KEY_OPENROUTER") && t.contains("restart"));
    }
}
