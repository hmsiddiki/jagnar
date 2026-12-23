//! Paired machines as the app keeps them (docs/PLAN-MOBILE.md step 4): a pairing is made here and handed to the app
//! as text for its secret store (the Android Keystore), under `machine:<master id>`; the app hands it back when it
//! opens a session. The pairing key never sits in a plain file.

use crate::relay_client::Paired;

/// The prefix of a kept pairing's name in the app's secret store (the master's id follows it).
pub const KEPT_PREFIX: &str = "machine:";

/// A paired machine: what the app shows, and `kept`, the whole pairing (key included) for its secret store.
#[derive(Debug, Clone, PartialEq)]
pub struct PairedMachine {
    pub id: String,
    pub name: String,
    pub relay: String,
    /// The name it is kept under in the secret store.
    pub kept_name: String,
    pub kept: String,
}

/// A relay address as the app shows and passes it: empty for Jagnar's own relay.
fn shown_relay(relay: &str) -> String {
    if relay.trim().trim_end_matches('/') == crate::relay_client::DEFAULT_RELAY {
        String::new()
    } else {
        relay.to_string()
    }
}

fn machine(p: &Paired) -> Result<PairedMachine, String> {
    Ok(PairedMachine {
        id: p.master_id.clone(),
        name: p.master_name.clone(),
        relay: shown_relay(&p.relay),
        kept_name: format!("{KEPT_PREFIX}{}", p.master_id),
        kept: serde_json::to_string(p).map_err(|e| e.to_string())?,
    })
}

/// Pairs this phone with a master by the code it shows (`relay` empty: Jagnar's own relay). `phone_id` is this
/// phone's id on the Jagnar account (`account_report` sends the same): removed on jagnar.com, the master removes it.
pub fn pair_machine(
    relay: String,
    code: String,
    phone_name: String,
    phone_id: String,
) -> Result<PairedMachine, String> {
    machine(&crate::master::pair(&relay, &code, &phone_name, &phone_id)?)
}

/// What a scanned QR code or a typed code says: the relay to pair through and the code (step 5).
#[derive(Debug, Clone, PartialEq)]
pub struct PairLink {
    pub relay: String,
    pub code: String,
}

/// Reads a master's pairing QR code (`jagnar://pair?code=…[&relay=…]`) or a code typed alone (Jagnar's relay).
#[flutter_rust_bridge::frb(sync)]
pub fn read_pair_link(text: String) -> Result<PairLink, String> {
    let (relay, code) = crate::relay_client::read_pair_link(&text)?;
    Ok(PairLink {
        relay: shown_relay(&relay),
        code,
    })
}

/// A kept pairing read back (at start); an error when the text is not a whole pairing.
#[flutter_rust_bridge::frb(sync)]
pub fn read_kept_machine(kept: String) -> Result<PairedMachine, String> {
    let p: Paired = serde_json::from_str(&kept)
        .map_err(|_| "This kept pairing could not be read.".to_string())?;
    if p.master_id.is_empty() || p.key.is_empty() || p.pairing.is_empty() {
        return Err("This kept pairing is not whole.".into());
    }
    machine(&p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_pairing_reads_back_whole_or_not_at_all() {
        let p = Paired {
            relay: "wss://relay.example".into(),
            master_id: "m1".into(),
            master_name: "Office Mac".into(),
            pairing: "p1".into(),
            key: "a2V5".into(),
        };
        let m = machine(&p).unwrap();
        assert_eq!(m.kept_name, "machine:m1");
        assert_eq!(read_kept_machine(m.kept.clone()).unwrap(), m);
        assert!(read_kept_machine("{}".into()).is_err());
        assert!(read_kept_machine("not json".into()).is_err());
        let half = m.kept.replace("a2V5", "");
        assert!(read_kept_machine(half).is_err());
    }

    #[test]
    fn a_scanned_or_typed_code_reads_as_relay_and_code() {
        let own = crate::relay_client::pair_link("wss://relay.example.org:8443", "K7QF-29MX-T4HD");
        assert_eq!(
            read_pair_link(own).unwrap(),
            PairLink {
                relay: "wss://relay.example.org:8443".into(),
                code: "K7QF-29MX-T4HD".into()
            }
        );
        let typed = read_pair_link(" k7qf 29mx t4hd ".into()).unwrap();
        assert_eq!(typed.code, "K7QF-29MX-T4HD");
        assert_eq!(typed.relay, "", "Jagnar's own relay is given as no address");
        assert!(read_pair_link("https://example.com/x".into()).is_err());
    }
}
