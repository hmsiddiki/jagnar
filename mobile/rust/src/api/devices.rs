//! PLAN-ACCOUNT-DEVICES 8 for the app: the account's devices as the phone sees them (your devices in one list, this
//! phone's own code until it is approved, and the new devices waiting for a Yes), and the owner's answer on a card.
//! The work is in crate::devices; only plain values cross.

use crate::account_list::Device;
use crate::devices::{self, Live, Seen};

/// One of your devices.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountDevice {
    /// Its id on the account ("s-…").
    pub id: String,
    pub name: String,
    pub system: String,
    /// "desktop", "server" or "phone".
    pub kind: String,
    /// Seen by jagnar.com in the last quarter of an hour.
    pub online: bool,
    /// When jagnar.com last saw it (unix seconds, 0 unknown).
    pub seen: i64,
    /// This phone itself.
    pub is_this: bool,
    /// Its lasting machine id (a pairing with the same computer tells the same one in its `hello`).
    pub machine: String,
    /// The link id it opens by (`account:<id>`), empty for this phone and for other phones (nothing to open there).
    pub link_id: String,
    /// What the app passes to open it (`link_open`), empty when it cannot be opened.
    pub kept: String,
}

/// A new device of the account waiting for a Yes: its card shows the code its own screen shows.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceAsk {
    pub id: String,
    pub name: String,
    pub code: String,
    pub sign_key: String,
    pub seal_key: String,
}

/// The account's devices as this phone sees them now.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountDevices {
    /// This phone first, then the others it trusts that are on the account's list.
    pub devices: Vec<AccountDevice>,
    /// This phone is approved: it reaches your computers and may say Yes to new devices.
    pub approved: bool,
    /// This phone's code, for the card on the computer that approves it.
    pub code: String,
    pub ask: Vec<DeviceAsk>,
}

fn shown(d: Device) -> AccountDevice {
    let opens = !d.this && d.kind != "phone";
    AccountDevice {
        link_id: if opens {
            format!("{}{}", crate::links::ACCOUNT_ID, d.id)
        } else {
            String::new()
        },
        kept: if opens {
            crate::links::account_kept(&d.id, "")
        } else {
            String::new()
        },
        id: d.id,
        name: d.name,
        system: d.system,
        kind: d.kind,
        online: d.online,
        seen: d.seen,
        is_this: d.this,
        machine: d.machine,
    }
}

fn answer(s: Seen) -> AccountDevices {
    AccountDevices {
        devices: s.devices.into_iter().map(shown).collect(),
        approved: s.approved,
        code: s.code,
        ask: s
            .ask
            .into_iter()
            .map(|r| DeviceAsk {
                code: crate::device_trust::code(&r.sign_key, &r.seal_key),
                name: r.name,
                id: r.id,
                sign_key: r.sign_key,
                seal_key: r.seal_key,
            })
            .collect(),
    }
}

/// One look at the account's devices (after a sign-in, at start, when the app comes to the front and every few
/// minutes): the very first device of an account approves itself here. An error when not signed in or offline.
pub fn account_devices() -> Result<AccountDevices, String> {
    devices::refresh_now(&Live).map(answer)
}

/// The owner's answer on a new device's card: Yes approves it with this phone's key, No is not asked again.
pub fn account_device_answer(
    sign_key: String,
    seal_key: String,
    yes: bool,
) -> Result<AccountDevices, String> {
    devices::answer_now(&Live, &sign_key, &seal_key, yes).map(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_computer_opens() {
        let d = |this: bool, kind: &str| Device {
            id: "s-5".into(),
            name: "Mac".into(),
            system: "macOS".into(),
            kind: kind.into(),
            version: String::new(),
            machine: String::new(),
            seen: 0,
            signed_in: 0,
            online: true,
            this,
            server: None,
        };
        let mac = shown(d(false, "desktop"));
        assert_eq!(mac.link_id, "account:s-5");
        assert_eq!(crate::links::link_id(&mac.kept).unwrap(), mac.link_id);
        assert!(shown(d(true, "phone")).kept.is_empty());
        assert!(shown(d(false, "phone")).link_id.is_empty());
    }
}
