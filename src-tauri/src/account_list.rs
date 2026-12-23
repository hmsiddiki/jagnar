//! PLAN-ACCOUNT-DEVICES 5: your devices in one list, no pairing.
//!
//! The master keeps the account's devices that are "yours" here: a device whose signing key this device trusts
//! (device_trust.rs: its own key, keys it approved, keys whose approval checks out) AND that is on the account's list
//! on jagnar.com. A device the site lists but this device does not trust is left out, and a machine that is only paired
//! (another person's, or one of yours not signed in) is not in it: the window shows those under "Other people's
//! machines". The list is built from the same device list the five-minute trust check reads (master.rs), so there is
//! no second poller, and windows hear of a change on the `remote_watch` stream as `{"accountDevices": [...]}`.

use crate::device_trust::{Trust, rows};
use serde::Serialize;
use serde_json::{Value, json};

/// A device seen by the site within this long counts as online (the trust check asks every five minutes, and any
/// call a device makes to the site counts as seen).
pub const ONLINE_FOR: i64 = 15 * 60;

/// One of your devices, for the window's machine list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// The site's device id ("s-…" or "p-…").
    pub id: String,
    pub name: String,
    pub system: String,
    /// "desktop", "server" or "phone".
    pub kind: String,
    pub version: String,
    /// The device's lasting machine id (the same as its master's hello says).
    pub machine: String,
    /// When the site last saw it, and when it signed in (unix seconds; 0 unknown).
    pub seen: i64,
    pub signed_in: i64,
    /// Seen by the site within `ONLINE_FOR`.
    pub online: bool,
    /// This device itself (always first).
    pub this: bool,
    /// The id of a server entry on this machine that reaches it already (a pairing), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

/// The server entry (pairing) on this machine that is the same computer as a device: the same machine id. A name alone
/// never counts (PLAN-ACCOUNT-DEVICES 13): another person's computer paired here may carry the same name as one of
/// yours ("MacBook Pro"), and opening your device must never open theirs.
pub fn server_for(servers: &[Value], machine: &str) -> Option<String> {
    let field = |s: &Value, k: &str| s[k].as_str().unwrap_or("").trim().to_string();
    if machine.is_empty() {
        return None;
    }
    servers
        .iter()
        .find(|s| field(s, "machineId") == machine)
        .map(|s| field(s, "id"))
}

/// Your devices from the site's list (`v`, GET devices) and what this device trusts: this device first, then the
/// others by name. `servers` is this machine's server list (to note an existing pairing); `now` in unix seconds.
pub fn build(v: &Value, trust: &Trust, servers: &[Value], now: i64) -> Vec<Device> {
    let trusted = |k: &str| !k.is_empty() && (k == trust.me || trust.keys.contains_key(k));
    let keys: std::collections::HashMap<String, String> =
        rows(v).into_iter().map(|r| (r.id, r.sign_key)).collect();
    let num = |r: &Value, k: &str| r[k].as_i64().unwrap_or(0);
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").trim().to_string();
    let mut out: Vec<Device> = v
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|r| {
            let id = text(r, "id");
            let this = r["this"].as_bool().unwrap_or(false);
            // This device is on its own list as itself; another only with a key it trusts.
            if id.is_empty() || !(this || keys.get(&id).is_some_and(|k| trusted(k))) {
                return None;
            }
            let (name, machine, seen) = (text(r, "name"), text(r, "machine"), num(r, "seen"));
            Some(Device {
                server: if this {
                    None
                } else {
                    reach(servers, &id, &machine)
                },
                id,
                system: text(r, "system"),
                kind: text(r, "kind"),
                version: text(r, "version"),
                signed_in: num(r, "signed_in"),
                online: this || (seen > 0 && now - seen <= ONLINE_FOR),
                seen,
                this,
                machine,
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.this
            .cmp(&a.this)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// What the master keeps: the last list (None until the first look) and whether a first look was started.
#[derive(Debug, Default)]
pub struct Kept {
    pub list: Option<Vec<Device>>,
    pub asked: bool,
}

/// The server entry kind of one of your devices reached by its device keys (no pairing): `{"target": "account",
/// "account": {"device": <site id>}}`. The master connects it through the relay as it does a pairing
/// (master_servers.rs `transport_for`), so its lines, watch, retry after a relay drop and disconnect are a pairing's.
pub const TARGET: &str = "account";

/// The id of the server entry kept for one of your devices reached by its device keys.
pub fn entry_id(device: &str) -> String {
    format!("account-{device}")
}

/// The server entry that reaches one of your devices by its device keys: connected at start-up and tried again when
/// it drops, like a pairing.
pub fn entry(d: &Device) -> Value {
    let mut e = json!({
        "id": entry_id(&d.id),
        "name": if d.name.is_empty() { "A device" } else { d.name.as_str() },
        "target": TARGET,
        "program": "",
        "identity": "",
        "autoConnect": true,
        "account": {"device": d.id},
    });
    if !d.machine.is_empty() {
        e["machineId"] = json!(d.machine);
    }
    e
}

/// How one of your devices opens: a server entry this machine has already (a pairing with it, or its device-key
/// entry), or a new device-key entry to keep first.
#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    Server(String),
    New(Value),
}

/// How to open one of your devices by its site id, or why it cannot be opened. A device with a pairing keeps using
/// the pairing (PLAN-ACCOUNT-DEVICES 9 moves those over); any other one is reached by its device keys through the
/// relay (PLAN-ACCOUNT-DEVICES 6), through an entry of kind `TARGET`.
pub fn open(list: &[Device], servers: &[Value], id: &str) -> Result<Opened, String> {
    let d = list
        .iter()
        .find(|d| d.id == id)
        .ok_or("That device is not one of yours (or the list is not read yet).")?;
    if d.this {
        return Err("That is this computer.".into());
    }
    Ok(match reach(servers, &d.id, &d.machine) {
        Some(s) => Opened::Server(s),
        None => Opened::New(entry(d)),
    })
}

/// The server entry on this machine that reaches a device already: the entry that reaches it by its device keys (its
/// own, or a pairing moved over), else a pairing with the same machine id (PLAN-ACCOUNT-DEVICES 13: the entry proven by
/// keys goes first, as a machine id told by another computer's hello proves nothing).
fn reach(servers: &[Value], id: &str, machine: &str) -> Option<String> {
    servers
        .iter()
        .find(|s| {
            s["target"].as_str().map(str::trim) == Some(TARGET)
                && (s["account"]["device"].as_str().map(str::trim) == Some(id)
                    || s["id"].as_str() == Some(entry_id(id).as_str()))
        })
        .and_then(|s| s["id"].as_str().map(str::to_string))
        .or_else(|| server_for(servers, machine))
}

/// PLAN-ACCOUNT-DEVICES 9: the pairings on this machine with one of your devices, to move over to a link by the two
/// devices' own keys: a relay entry whose kept machine id is a device on `list` (not this one). A name alone never
/// counts here (two computers may share a name), and a pairing with a machine that is not one of yours stays a pairing.
pub fn pairings_to_move(list: &[Device], servers: &[Value]) -> Vec<(Value, Device)> {
    let text = |s: &Value, k: &str| s[k].as_str().unwrap_or("").trim().to_string();
    servers
        .iter()
        .filter(|s| text(s, "target") == "relay" && !text(&s["relay"], "pairing").is_empty())
        .filter_map(|s| {
            let machine = text(s, "machineId");
            let d = list
                .iter()
                .find(|d| !d.this && !machine.is_empty() && d.machine == machine)?;
            Some((s.clone(), d.clone()))
        })
        .collect()
}

/// PLAN-ACCOUNT-DEVICES 9: a pairing's entry turned into one that reaches the same device by its keys: the same id,
/// name, colour and start-up choice (the window keeps showing the same machine), the pairing gone from it.
pub fn moved_entry(server: &Value, d: &Device) -> Value {
    let mut e = server.clone();
    if let Some(o) = e.as_object_mut() {
        o.remove("relay");
    }
    e["target"] = json!(TARGET);
    e["program"] = json!("");
    e["identity"] = json!("");
    e["account"] = json!({"device": d.id});
    if !d.machine.is_empty() {
        e["machineId"] = json!(d.machine);
    }
    e
}

/// PLAN-ACCOUNT-DEVICES 9 (after 11): the device-key entries whose device is no longer one of yours (signed out, or
/// its approval gone): they can never open again, so they leave the server list at the next look at the account.
pub fn leftovers(list: &[Device], servers: &[Value]) -> Vec<String> {
    servers
        .iter()
        .filter(|s| s["target"].as_str().map(str::trim) == Some(TARGET))
        .filter(|s| {
            let device = s["account"]["device"].as_str().unwrap_or("").trim();
            !list.iter().any(|d| !d.this && d.id == device)
        })
        .filter_map(|s| s["id"].as_str().map(str::to_string))
        .collect()
}

/// The list again with each device's server entry as this machine's server list says now.
pub fn with_servers(list: Vec<Device>, servers: &[Value]) -> Vec<Device> {
    list.into_iter()
        .map(|mut d| {
            if !d.this {
                d.server = reach(servers, &d.id, &d.machine);
            }
            d
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_trust::Known;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000;

    fn trust() -> Trust {
        let mut t = Trust {
            me: "k-me".into(),
            uid: "7".into(),
            ..Default::default()
        };
        for k in ["k-mac", "k-win"] {
            t.keys.insert(k.into(), Known::default());
        }
        t
    }

    fn row(id: &str, name: &str, key: &str, machine: &str, seen: i64, this: bool) -> Value {
        json!({"id": id, "name": name, "system": "Linux", "kind": "desktop", "version": "0.1.117",
            "machine": machine, "seen": seen, "signed_in": 5, "signKey": key, "sealKey": "s", "this": this})
    }

    fn site() -> Value {
        json!([
            row("s-3", "windows-pc", "k-win", "m-win", NOW - 3600, false),
            row("s-1", "Zorin", "k-me", "m-zorin", NOW, true),
            row("s-2", "Mac-mini", "k-mac", "m-mac", NOW - 60, false),
            row("s-4", "Stranger", "k-other", "m-other", NOW, false),
            row("p-5", "phone", "", "m-phone", NOW, false),
        ])
    }

    #[test]
    fn trusted_and_listed_are_yours_this_first_then_by_name() {
        let got = build(&site(), &trust(), &[], NOW);
        let ids: Vec<&str> = got.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["s-1", "s-2", "s-3"]);
        assert!(got[0].this);
        assert_eq!(got[1].name, "Mac-mini");
        assert_eq!(got[1].machine, "m-mac");
        assert_eq!(got[1].signed_in, 5);
    }

    #[test]
    fn listed_but_not_trusted_is_not_yours() {
        let got = build(&site(), &trust(), &[], NOW);
        assert!(got.iter().all(|d| d.id != "s-4" && d.id != "p-5"));
        // A trusted key the site no longer lists is not shown either: the list is the site's AND trust.
        let mut t = trust();
        t.keys.insert("k-gone".into(), Known::default());
        assert_eq!(build(&site(), &t, &[], NOW).len(), 3);
        // Nothing trusted yet (a new device): only itself.
        let t = Trust {
            me: "k-me".into(),
            ..Default::default()
        };
        let got = build(&site(), &t, &[], NOW);
        assert_eq!(got.len(), 1);
        assert!(got[0].this);
    }

    #[test]
    fn online_is_seen_recently() {
        let got = build(&site(), &trust(), &[], NOW);
        let by = |id: &str| got.iter().find(|d| d.id == id).unwrap().clone();
        assert!(by("s-1").online, "this device is online");
        assert!(by("s-2").online, "seen a minute ago");
        assert!(!by("s-3").online, "seen an hour ago");
        let never = build(
            &json!([
                row("s-1", "Zorin", "k-me", "", NOW, true),
                row("s-2", "Mac", "k-mac", "", 0, false)
            ]),
            &trust(),
            &[],
            NOW,
        );
        assert!(!never[1].online, "never seen");
    }

    #[test]
    fn a_paired_machine_is_noted_on_its_device_and_paired_only_stays_out() {
        let servers = vec![
            json!({"id": "srv-mac", "name": "Mac", "machineId": "m-mac", "target": "relay"}),
            json!({"id": "srv-win", "name": "Windows-PC", "target": "relay"}),
            json!({"id": "srv-friend", "name": "Friend", "machineId": "m-friend", "target": "relay"}),
        ];
        let got = build(&site(), &trust(), &servers, NOW);
        let by = |id: &str| got.iter().find(|d| d.id == id).unwrap().clone();
        assert_eq!(
            by("s-2").server.as_deref(),
            Some("srv-mac"),
            "by machine id"
        );
        assert_eq!(
            by("s-3").server,
            None,
            "a pairing that never said its machine id is not taken by its name (step 13)"
        );
        assert_eq!(by("s-1").server, None, "this device has no pairing");
        // The friend's machine is paired only: not one of yours.
        assert!(
            got.iter()
                .all(|d| d.server.as_deref() != Some("srv-friend"))
        );
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn name_match_never_overrides_another_machine_id() {
        let servers = vec![json!({"id": "x", "name": "Mac-mini", "machineId": "m-elsewhere"})];
        assert_eq!(server_for(&servers, "m-mac"), None);
        assert_eq!(server_for(&servers, ""), None);
    }

    /// PLAN-ACCOUNT-DEVICES 13: another person's computer paired here with the same name as one of your devices (and
    /// no machine id, or an old master) is never what opening your device opens; and the entry that reaches your
    /// device by its keys goes before any pairing that only claims its machine id.
    #[test]
    fn opening_your_device_never_opens_a_stranger_with_its_name() {
        let list = build(&site(), &trust(), &[], NOW);
        let win = list.iter().find(|d| d.id == "s-3").unwrap();
        let stranger = json!({"id": "srv-client", "name": win.name, "target": "relay", "relay": {"pairing": "p1"}});
        let Opened::New(e) = open(&list, std::slice::from_ref(&stranger), "s-3").unwrap() else {
            panic!("opened the stranger's pairing by its name");
        };
        assert_eq!(e["target"], TARGET);
        let claims = json!({"id": "srv-claims", "machineId": "m-mac", "target": "relay", "relay": {"pairing": "p2"}});
        let keyed = json!({"id": "account-s-2", "target": TARGET, "account": {"device": "s-2"}});
        assert_eq!(
            open(&list, &[claims, keyed], "s-2").unwrap(),
            Opened::Server("account-s-2".into())
        );
    }

    #[test]
    fn open_uses_a_pairing_or_else_a_device_key_entry() {
        let servers = vec![json!({"id": "srv-mac", "machineId": "m-mac"})];
        // The list was read before the pairing was made: opening looks at the server list as it is now.
        let list = build(&site(), &trust(), &[], NOW);
        assert_eq!(
            open(&list, &servers, "s-2").unwrap(),
            Opened::Server("srv-mac".into())
        );
        // No pairing: a new entry that reaches it by its device keys, connected like a pairing.
        let Opened::New(e) = open(&list, &servers, "s-3").unwrap() else {
            panic!("no new entry");
        };
        assert_eq!(e["id"], "account-s-3");
        assert_eq!(e["target"], TARGET);
        assert_eq!(e["account"]["device"], "s-3");
        assert_eq!(e["machineId"], "m-win");
        assert_eq!(e["name"], "windows-pc");
        assert_eq!(e["autoConnect"], true);
        // Kept, it is the one opened from then on, and the list notes it as the device's server.
        let mut servers = servers;
        servers.push(json!({"id": "account-s-3", "target": TARGET}));
        assert_eq!(
            open(&list, &servers, "s-3").unwrap(),
            Opened::Server("account-s-3".into())
        );
        let again = with_servers(list.clone(), &servers);
        assert_eq!(again[1].server.as_deref(), Some("srv-mac"));
        assert_eq!(again[2].server.as_deref(), Some("account-s-3"));
        assert_eq!(again[0].server, None, "this computer");
        assert!(open(&list, &servers, "s-1").is_err(), "this computer");
        assert!(open(&list, &servers, "s-4").is_err(), "not one of yours");
    }

    #[test]
    fn only_pairings_with_your_devices_move_and_keep_their_name_and_colour() {
        let servers = vec![
            json!({"id": "srv-mac", "name": "Studio Mac", "color": "#f00", "autoConnect": false,
                "machineId": "m-mac", "target": "relay",
                "relay": {"url": "wss://r", "masterId": "x", "pairing": "pr-1"}}),
            // Another person's computer: stays a pairing.
            json!({"id": "srv-friend", "machineId": "m-friend", "target": "relay",
                "relay": {"pairing": "pr-2"}}),
            // Same name as one of yours but no machine id: never moved on a name alone.
            json!({"id": "srv-win", "name": "windows-pc", "target": "relay", "relay": {"pairing": "pr-3"}}),
            // An SSH server of the same machine is not a pairing.
            json!({"id": "ssh-mac", "machineId": "m-mac", "target": "me@mac"}),
            // A pairing with this computer itself (an old loop entry) is not moved.
            json!({"id": "srv-me", "machineId": "m-zorin", "target": "relay", "relay": {"pairing": "pr-4"}}),
        ];
        let list = build(&site(), &trust(), &servers, NOW);
        let moves = pairings_to_move(&list, &servers);
        assert_eq!(moves.len(), 1);
        let (old, d) = &moves[0];
        assert_eq!(old["id"], "srv-mac");
        assert_eq!(d.id, "s-2");
        let e = moved_entry(old, d);
        assert_eq!(
            e["id"], "srv-mac",
            "the same entry, so the window shows the same machine"
        );
        assert_eq!(e["name"], "Studio Mac");
        assert_eq!(e["color"], "#f00");
        assert_eq!(e["autoConnect"], false);
        assert_eq!(e["target"], TARGET);
        assert_eq!(e["account"]["device"], "s-2");
        assert!(e.get("relay").is_none(), "the pairing is gone from it");
        // Moved, it is the device's server and nothing is left to move.
        let after = vec![e, servers[1].clone()];
        assert!(pairings_to_move(&list, &after).is_empty());
        assert_eq!(
            open(&list, &after, "s-2").unwrap(),
            Opened::Server("srv-mac".into())
        );
        // Nobody trusted yet: nothing moves.
        let alone = build(
            &site(),
            &Trust {
                me: "k-me".into(),
                ..Default::default()
            },
            &[],
            NOW,
        );
        assert!(pairings_to_move(&alone, &servers).is_empty());
    }

    #[test]
    fn a_device_key_entry_of_a_device_no_longer_yours_is_a_leftover() {
        let servers = vec![
            json!({"id": "account-s-3", "target": TARGET, "account": {"device": "s-3"}}),
            json!({"id": "srv-mac", "target": TARGET, "account": {"device": "s-2"}}),
            json!({"id": "account-s-4", "target": TARGET, "account": {"device": "s-4"}}),
            json!({"id": "srv-friend", "target": "relay", "relay": {"pairing": "pr-2"}}),
        ];
        let list = build(&site(), &trust(), &servers, NOW);
        // s-4 is listed but not trusted: its entry goes; pairings are never leftovers.
        assert_eq!(leftovers(&list, &servers), ["account-s-4"]);
        // Signed out here (no devices are yours): every device-key entry goes.
        assert_eq!(
            leftovers(&[], &servers),
            ["account-s-3", "srv-mac", "account-s-4"]
        );
    }

    #[test]
    fn the_window_gets_camel_case() {
        let list = build(&site(), &trust(), &[], NOW);
        let v = serde_json::to_value(&list[1]).unwrap();
        assert_eq!(v["signedIn"], 5);
        assert_eq!(v["online"], true);
        assert!(v.get("server").is_none());
    }
}
