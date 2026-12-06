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

fn machine(p: &Paired) -> Result<PairedMachine, String> {
    Ok(PairedMachine {
        id: p.master_id.clone(),
        name: p.master_name.clone(),
        relay: p.relay.clone(),
        kept_name: format!("{KEPT_PREFIX}{}", p.master_id),
        kept: serde_json::to_string(p).map_err(|e| e.to_string())?,
    })
}

/// Pairs this phone with a master by the code it shows (`relay` empty: Jagnar's own relay).
pub fn pair_machine(
    relay: String,
    code: String,
    phone_name: String,
) -> Result<PairedMachine, String> {
    machine(&crate::master::pair(&relay, &code, &phone_name)?)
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
}
