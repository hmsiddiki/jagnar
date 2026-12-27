// A master's own server list and its connections to them (migration M3b). Every machine keeps the servers it connects
// to in its own database (servers.rs) and their pairing keys in its own store (pairing_keys.rs); a master answers the
// same servers_* and remote_* commands as the desktop app, so a window shows and changes the list of whichever machine
// it shows. The master connects to its servers itself: the ones marked to connect at start-up when it starts, and
// again every minute while they are away. A connection that wants to know when one of them comes or goes calls
// `remote_watch` with a stream and gets `{"closed": id, "error": …}` or `{"connected": id, "info": …}` on it.

use super::{Master, Streams, b, opt, s, to};
use crate::remote::{OnEnd, Transport};
use serde_json::{Value, json};
use std::sync::Arc;

/// How long a master waits before it tries its away servers again.
pub const RECONNECT_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// nb3: the waits before the first quick tries after a connection ended by itself; then a try every
/// `RETRY_THEN` until `RETRY_FOR` has passed, and after that the minute's round alone.
const RETRY_SOON: [std::time::Duration; 4] = [
    std::time::Duration::from_secs(2),
    std::time::Duration::from_secs(3),
    std::time::Duration::from_secs(5),
    std::time::Duration::from_secs(5),
];
const RETRY_THEN: std::time::Duration = std::time::Duration::from_secs(10);
/// A Wi-Fi drop of a minute or more (the drive's was 36 s, at the edge of the first series) still comes back within
/// seconds of the network.
const RETRY_FOR: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Why "local" (a desktop's test master next to the app) and "self" (the desktop itself) are not servers of a master.
fn app_only(target: &str) -> String {
    format!(
        "A master reaches other machines over SSH or through the relay; \"{target}\" works only in the app."
    )
}

/// Commands whose answer is the id of something that ends with the connection that opened it.
const OPENS: [&str; 3] = ["term_spawn", "pipe_start", "port_open"];

/// How a terminal, pipe or port opened on another machine through this one is noted with the asking connection's
/// own (M5c part 2): the machine's path and its id there.
fn forwarded_entry(key: &str, id: &str) -> String {
    format!("forwarded\t{key}\t{id}")
}

/// The machine's path and the id there of an entry noted by `note_forwarded`; none for this machine's own.
pub(super) fn forwarded(entry: &str) -> Option<(&str, &str)> {
    let rest = entry.strip_prefix("forwarded\t")?;
    rest.split_once('\t')
}

/// A server the window reaches itself, not this master: "local" or "self" (kept in This PC's list, M5c part 2).
fn app_held(server: &Value) -> bool {
    matches!(
        server["target"].as_str().unwrap_or("").trim(),
        "local" | "self"
    )
}

/// What a server entry or a remote_connect call says about how to reach it. `relay` is this master's own relay link,
/// which opens the sessions to the account's other devices.
fn transport_for(
    server: &Value,
    relay: &Arc<crate::relay_client::RelayMaster>,
) -> Result<Transport, String> {
    let target = server["target"].as_str().unwrap_or("").trim();
    match target {
        // PLAN-ACCOUNT-DEVICES 5/6: one of your devices with no pairing (account_list.rs `entry`), reached through the
        // relay by its device keys; each connect (and each retry after the relay dropped) opens a new sealed session.
        crate::account_list::TARGET => {
            let device = server["account"]["device"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string();
            if device.is_empty() {
                return Err("This device entry does not say which of your devices it is.".into());
            }
            let relay = relay.clone();
            Ok(Transport::Account(Arc::new(move || {
                relay.open_account_device(&device)
            })))
        }
        "relay" => {
            let r = &server["relay"];
            let pairing = r["pairing"].as_str().unwrap_or("");
            let key = crate::pairing_keys::get(pairing)?;
            Ok(Transport::Relay(crate::relay_client::Paired {
                relay: r["url"].as_str().unwrap_or("").to_string(),
                master_id: r["masterId"].as_str().unwrap_or("").to_string(),
                master_name: String::new(),
                pairing: pairing.to_string(),
                key,
            }))
        }
        // "local" is a desktop's test master next to the app; "self" is the desktop itself. Neither is a machine a
        // master can reach onward.
        "local" | "self" => Err(app_only(target)),
        t => {
            let program = server["program"].as_str().unwrap_or("").trim();
            let identity = server["identity"].as_str();
            Ok(Transport::Process(crate::remote::command_for(
                t,
                if program.is_empty() {
                    "jagnar-master"
                } else {
                    program
                },
                identity,
                // Never used: "local" is refused above.
                &crate::paths::data_dir().join("local-master"),
            )?))
        }
    }
}

/// PLAN-ACCOUNT-DEVICES 9: forgets this machine's key of a pairing that moved over (tests note it instead, so they
/// never touch the credential store).
fn drop_pairing_key(pairing: &str) {
    #[cfg(test)]
    {
        tests::DROPPED_KEYS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(pairing.to_string());
    }
    #[cfg(not(test))]
    if let Err(e) = crate::pairing_keys::delete(pairing) {
        eprintln!("A moved pairing's key could not be forgotten: {e}");
    }
}

impl Master {
    /// PLAN-ACCOUNT-DEVICES 9: turns the pairings with your devices into links by the two devices' own keys, each once
    /// such a link has worked: tried on the side (a quiet connection that must answer as the same machine), then the
    /// entry keeps its id, name and colour but reaches the device by its keys; a connection that was up moves to the
    /// new road (and back to the pairing, with nothing changed, if that fails); the other device is asked to forget
    /// the pairing, and this machine forgets its key. A device the account link cannot reach yet keeps its pairing,
    /// tried again at the next look. Gives the ids of the entries moved.
    pub(super) fn move_pairings_over(&self) -> Vec<String> {
        let Ok(_one) = self.moving.try_lock() else {
            return Vec::new();
        };
        let list = self
            .account_list
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .list
            .clone()
            .unwrap_or_default();
        let Ok(servers) = crate::servers::list(&self.db) else {
            return Vec::new();
        };
        let mut moved = Vec::new();
        for (old, device) in crate::account_list::pairings_to_move(&list, &servers) {
            let id = old["id"].as_str().unwrap_or("").to_string();
            match self.move_pairing(&old, &device) {
                Ok(()) => moved.push(id),
                Err(e) => eprintln!(
                    "The pairing {id} stays for now (the account link did not work yet): {e}"
                ),
            }
        }
        if !moved.is_empty() {
            let servers = crate::servers::list(&self.db).unwrap_or_default();
            self.keep_account_list(crate::account_list::with_servers(list, &servers));
        }
        moved
    }

    /// One pairing moved over (see `move_pairings_over`).
    fn move_pairing(
        &self,
        old: &Value,
        device: &crate::account_list::Device,
    ) -> Result<(), String> {
        let id = old["id"].as_str().unwrap_or("").to_string();
        let pairing = old["relay"]["pairing"].as_str().unwrap_or("").to_string();
        let entry = crate::account_list::moved_entry(old, device);
        // The new road works once, on the side, before anything changes.
        let trial = format!("moving-{id}");
        let quiet: OnEnd = Arc::new(|_: &str| {});
        let info = self
            .remotes
            .connect(quiet, &trial, transport_for(&entry, &self.relay)?)?;
        if info["machineId"].as_str() != Some(device.machine.as_str()) {
            self.remotes.disconnect(&trial);
            return Err("The device answered as another machine.".into());
        }
        if let Err(e) = crate::servers::save(&self.db, &entry) {
            self.remotes.disconnect(&trial);
            return Err(e);
        }
        // Windows read the list again: the entry is the same machine, reached another way.
        self.servers_changed(json!({"changed": id}));
        if self.remotes.connected().iter().any(|c| c == &id) {
            self.remotes.disconnect(&id);
            if let Err(e) = self.connect_server(&entry) {
                // Back to the pairing as it was: nothing is lost.
                let _ = crate::servers::save(&self.db, old);
                self.servers_changed(json!({"changed": id}));
                let _ = self.connect_server(old);
                self.remotes.disconnect(&trial);
                return Err(e);
            }
        }
        // The other device forgets its pairing with this one (it is one of yours now); this one forgets its key.
        let told = self
            .remotes
            .route(&trial, vec![self.machine_id.clone()])
            .and_then(|r| {
                crate::pipes::Link::call(
                    &r,
                    super::FORGET_PAIRING,
                    json!({"pairing": pairing}),
                    None,
                )
            });
        self.remotes.disconnect(&trial);
        if let Err(e) = told {
            eprintln!("The other device did not forget its pairing with this one: {e}");
        }
        drop_pairing_key(&pairing);
        Ok(())
    }

    /// PLAN-ACCOUNT-DEVICES 9 (after 11): the device-key entries whose device is not on `list` (your devices as just
    /// read) leave the server list: such a device was signed out or lost its approval, and can never open again.
    pub(super) fn drop_leftover_account_entries(&self, list: &[crate::account_list::Device]) {
        let Ok(servers) = crate::servers::list(&self.db) else {
            return;
        };
        for id in crate::account_list::leftovers(list, &servers) {
            if crate::servers::remove(&self.db, &id).unwrap_or(false) {
                self.hold_off(&id, false);
                self.remotes.disconnect(&id);
                self.note_error(&id, None);
                self.servers_changed(json!({"closed": id, "removed": true}));
            }
        }
    }

    /// PLAN-ACCOUNT-DEVICES 9: one of your devices, on a session sealed by the account's device keys, asks this
    /// machine to forget the relay pairing it had with it. Refused from anyone else (a paired computer, a window).
    pub(super) fn forget_pairing_for(
        &self,
        peer: &super::Peer,
        args: &Value,
    ) -> Result<Value, String> {
        let super::Peer::Account(key) = peer else {
            return Err(
                "Only one of your own devices, linked through your Jagnar account, can ask this."
                    .into(),
            );
        };
        if crate::device_trust::Trust::read(&self.dir)
            .peer(key)
            .is_none()
        {
            return Err("That device is no longer one of your approved devices.".into());
        }
        Ok(json!(self.relay.forget_pairing(&s(args, "pairing"))))
    }

    /// Tells the connections following this master's servers.
    fn servers_changed(&self, v: Value) {
        self.remote_watchers.send(&v);
    }

    /// Each server in the list with how it stands now: on (with its hello), error (with why) or off.
    fn remote_states(&self) -> Result<Value, String> {
        let infos: std::collections::HashMap<String, Value> =
            self.remotes.infos().into_iter().collect();
        let errors = self.remote_errors.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = serde_json::Map::new();
        for server in crate::servers::list(&self.db)? {
            let id = server["id"].as_str().unwrap_or("").to_string();
            let state = match (infos.get(&id), errors.get(&id)) {
                // Its hello is not in yet (finding n3): it is still connecting, not on with nothing known of it.
                (Some(info), _) if info.is_null() => json!({"state": "connecting"}),
                (Some(info), _) => {
                    // PLAN-MULTI-RELAY 5: and where the relay it goes through stands.
                    json!({"state": "on", "info": info, "direct": self.remotes.is_direct(&id),
                        "relay": self.remotes.relay_place(&id)})
                }
                (None, Some(e)) => json!({"state": "error", "error": e}),
                (None, None) => json!({"state": "off"}),
            };
            out.insert(id, state);
        }
        Ok(Value::Object(out))
    }

    /// PLAN-SELF 1: the "About this Jagnar" text from the live state: this machine's name, the account's devices (as
    /// last seen) and the paired machines not among them, with their state. Names only (self_brief.rs cleans them).
    pub(super) fn self_brief(&self) -> String {
        let (this_name, machines) = self.linked_machines();
        let program = crate::data_location::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        crate::self_brief::brief_text(&this_name, &machines, &program)
    }

    /// PLAN-SELF 2: the chats' `machines_list` (`machines_linked`): this machine's name and the linked machines, as
    /// the brief names them, with their ids for the other machine tools. Names only, no addresses.
    pub(super) fn machines_linked(&self) -> Value {
        let (this_name, machines) = self.linked_machines();
        let list: Vec<Value> = machines
            .iter()
            .map(|m| {
                json!({"name": m.name, "kind": m.kind, "system": m.system, "id": m.id,
                "state": match m.state {
                    crate::self_brief::State::Online => "online",
                    crate::self_brief::State::Offline => "offline",
                    crate::self_brief::State::Unknown => "unknown",
                }})
            })
            .collect();
        json!({"this": crate::self_brief::clean_name(&this_name), "machines": list})
    }

    /// This machine's name and the other linked machines: the account's devices (as last seen) and the paired
    /// machines not among them, with their state.
    fn linked_machines(&self) -> (String, Vec<crate::self_brief::Machine>) {
        use crate::self_brief::{Machine, State};
        let devices = self.account_list();
        let servers = crate::servers::list(&self.db).unwrap_or_default();
        let states = self.remote_states().unwrap_or_default();
        let on = |id: &str| states[id]["state"] == "on";
        let this_name = devices
            .iter()
            .find(|d| d.this)
            .map(|d| d.name.clone())
            .unwrap_or_else(super::hostname);
        let mut machines: Vec<Machine> = devices
            .iter()
            .filter(|d| !d.this)
            .map(|d| Machine {
                name: d.name.clone(),
                kind: d.kind.clone(),
                system: d.system.clone(),
                state: if d.online || d.server.as_deref().is_some_and(on) {
                    State::Online
                } else {
                    State::Offline
                },
                id: d.id.clone(),
            })
            .collect();
        for server in &servers {
            let id = server["id"].as_str().unwrap_or("");
            let machine = server["machineId"].as_str().unwrap_or("");
            let known = devices.iter().any(|d| {
                d.server.as_deref() == Some(id) || (!machine.is_empty() && d.machine == machine)
            });
            // "local" and "self" are this computer itself, not another machine.
            let target = server["target"].as_str().unwrap_or("");
            if known || id.is_empty() || matches!(target, "local" | "self") {
                continue;
            }
            let state = match states[id]["state"].as_str() {
                Some("on") => State::Online,
                Some("off") | Some("error") => State::Offline,
                _ => State::Unknown,
            };
            machines.push(Machine {
                name: server["name"].as_str().unwrap_or("").to_string(),
                kind: "server".into(),
                system: String::new(),
                state,
                id: id.to_string(),
            });
        }
        (this_name, machines)
    }

    /// Holds a server off the minute's retry (disconnected on purpose), or lets it be tried again.
    fn hold_off(&self, id: &str, on: bool) {
        let mut held = self.held_off.lock().unwrap_or_else(|e| e.into_inner());
        if on {
            held.insert(id.to_string());
        } else {
            held.remove(id);
        }
    }

    fn is_held_off(&self, id: &str) -> bool {
        let held = self.held_off.lock().unwrap_or_else(|e| e.into_inner());
        held.contains(id)
    }

    fn note_error(&self, id: &str, error: Option<&str>) {
        let mut errors = self.remote_errors.lock().unwrap_or_else(|e| e.into_inner());
        match error {
            Some(e) => {
                errors.insert(id.to_string(), e.to_string());
            }
            None => {
                errors.remove(id);
            }
        }
    }

    /// One of its connections ended by itself: it is let go, and the followers are told why.
    fn remote_ended(&self, id: &str) {
        self.remotes.disconnect(id);
        let said = "The connection ended. Work there goes on; it is tried again in a moment.";
        self.note_error(id, Some(said));
        self.servers_changed(json!({"closed": id, "error": said}));
        self.retry_soon(id);
    }

    /// ST1 flow 24 nb3: a connection that ended by itself is tried again after a few seconds, then every 10 s for
    /// five minutes, before the minute's round takes over. It waited for that round alone, so a Wi-Fi drop, a move to a hotspot or
    /// a try while the network was still coming up (no name lookup yet) left the machine away for up to a minute.
    fn retry_soon(&self, id: &str) {
        let Some(me) = self.me.get().cloned() else {
            return;
        };
        if !self
            .retrying
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string())
        {
            return;
        }
        let id = id.to_string();
        std::thread::spawn(move || {
            let since = std::time::Instant::now();
            let later = std::iter::repeat(RETRY_THEN);
            for wait in RETRY_SOON.into_iter().chain(later) {
                if since.elapsed() >= RETRY_FOR {
                    break;
                }
                std::thread::sleep(wait);
                let Some(m) = me.upgrade() else { return };
                if m.try_again(&id) {
                    break;
                }
            }
            if let Some(m) = me.upgrade() {
                m.retrying
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
            }
        });
    }

    /// One quick try for `retry_soon`; true when there is nothing more to try (connected, held off or gone).
    fn try_again(&self, id: &str) -> bool {
        if self.remotes.connected().iter().any(|c| c == id) || self.is_held_off(id) {
            return true;
        }
        let Ok(list) = crate::servers::list(&self.db) else {
            return true;
        };
        let Some(server) = list.into_iter().find(|s| s["id"] == id) else {
            return true;
        };
        if server["autoConnect"] != true || (self.app_data && app_held(&server)) {
            return true;
        }
        self.connect_server(&server).is_ok()
    }

    /// Connects to one of its servers (or answers the connection it has) and answers that machine's hello.
    pub(super) fn connect_server(&self, server: &Value) -> Result<Value, String> {
        let id = server["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            return Err("A server needs an id.".into());
        }
        // S3: the window hears when a connection moves to a direct link at home and back to the relay.
        // PLAN-MULTI-RELAY 5: also when it moves to another relay (named by its place).
        let watcher = self.me.get().cloned().unwrap_or_default();
        self.remotes
            .set_on_road(Arc::new(move |id: &str, direct: bool| {
                if let Some(m) = watcher.upgrade() {
                    let relay = m.remotes.relay_place(id);
                    m.servers_changed(json!({"road": id, "direct": direct, "relay": relay}));
                }
            }));
        let result = transport_for(server, &self.relay).and_then(|transport| {
            let me = self.me.get().cloned().unwrap_or_default();
            let on_end: OnEnd = Arc::new(move |id: &str| {
                if let Some(m) = me.upgrade() {
                    m.remote_ended(id);
                }
            });
            self.remotes.connect(on_end, &id, transport)
        });
        let result = result.and_then(|info| {
            // This machine itself, reached by another address: refused (a loop).
            if info["machineId"].as_str() == Some(self.machine_id.as_str()) {
                self.remotes.disconnect(&id);
                Err("That is this machine itself, so it is not connected to.".to_string())
            } else {
                Ok(info)
            }
        });
        match &result {
            Ok(info) => {
                self.note_error(&id, None);
                self.servers_changed(json!({"connected": id, "info": info}));
            }
            Err(e) => {
                self.note_error(&id, Some(e));
                self.servers_changed(json!({"closed": id, "error": e}));
            }
        }
        result
    }

    /// Connects the servers marked to connect at start-up that are not connected now (at start, then every minute).
    pub(super) fn connect_away_servers(&self) {
        let Ok(list) = crate::servers::list(&self.db) else {
            return;
        };
        let on = self.remotes.connected();
        for server in list {
            let id = server["id"].as_str().unwrap_or("");
            // This PC's test master and remote access stay the window's (M5c part 2): never tried here.
            if self.app_data && app_held(&server) {
                continue;
            }
            if server["autoConnect"] == true && !on.iter().any(|c| c == id) && !self.is_held_off(id)
            {
                let _ = self.connect_server(&server);
            }
        }
    }

    /// Where a `remote_call` goes (migration M3c): to `master`, one of this machine's servers, and from there along
    /// `via`. `seen` holds the lasting ids of the machines the call came through (the window's first); a call that
    /// already passed this machine is a loop, and one whose path would hold more than three machines below the
    /// window is refused, both before anything is sent on.
    fn route_for(&self, args: &Value) -> Result<crate::remote::Routed, String> {
        let list = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut seen = list(&args["seen"]);
        if seen.iter().any(|id| id == &self.machine_id) {
            return Err(crate::remote::a_loop());
        }
        seen.push(self.machine_id.clone());
        let via = list(&args["via"]);
        // Below the window: the masters passed (this one included), the next one, and the rest of the path.
        if seen.len() + via.len() > crate::remote::MAX_DEPTH {
            return Err(crate::remote::too_deep());
        }
        let first = s(args, "master");
        if first.contains('/') || via.iter().any(|v| v.contains('/')) {
            return Err("A machine's path holds server ids, not paths.".into());
        }
        let key = std::iter::once(first)
            .chain(via)
            .collect::<Vec<_>>()
            .join("/");
        self.remotes.route(&key, seen)
    }

    /// A call passed on that opened a terminal, pipe or port there (M5c part 2): it belongs to the connection here
    /// that asked, not to this machine's own lasting connection there, so it is noted with that one and closed when
    /// it ends (a window's terminals and language servers on This PC's servers end when the window goes).
    pub(super) fn note_forwarded(
        &self,
        args: &Value,
        out: &Value,
        opened: &std::sync::Mutex<std::collections::HashSet<String>>,
    ) {
        let (Some(id), true) = (out.as_str(), OPENS.contains(&s(args, "cmd").as_str())) else {
            return;
        };
        let via: Vec<String> = args["via"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let key = std::iter::once(s(args, "master"))
            .chain(via)
            .collect::<Vec<_>>()
            .join("/");
        opened
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(forwarded_entry(&key, id));
    }

    /// Closes a terminal, pipe or port opened along `key` for a connection that ended (one already gone is no harm).
    pub(super) fn close_forwarded(&self, key: &str, id: &str) {
        let Ok(route) = self.remotes.route(key, vec![self.machine_id.clone()]) else {
            return;
        };
        let cmd = if crate::pipes::is_pipe(id) {
            "pipe_stop"
        } else {
            "term_kill"
        };
        crate::pipes::Link::tell(&route, cmd, json!({"id": id}));
    }

    /// The `servers_*` and `remote_*` commands.
    pub(super) fn servers(
        &self,
        cmd: &str,
        args: &Value,
        stream: Streams,
    ) -> Result<Value, String> {
        let db = &self.db;
        match cmd {
            "servers_list" => Ok(json!({
                "imported": crate::servers::imported(db)?,
                "servers": crate::servers::list(db)?,
            })),
            "servers_import" => {
                let old = args["servers"].as_array().cloned().unwrap_or_default();
                to(crate::servers::import(db, &old))
            }
            "servers_save" => {
                // Refused before it is kept (finding s1): kept, it would be tried again every minute. This PC's own
                // list keeps them for the window, which reaches them itself (M5c part 2); they are never tried here.
                let target = args["server"]["target"].as_str().unwrap_or("").trim();
                if !self.app_data && app_held(&args["server"]) {
                    return Err(app_only(target));
                }
                to(crate::servers::save(db, &args["server"]))
            }
            "servers_remove" => {
                // Unpaired at once: its connection closes now, and whoever follows this master is told.
                let id = s(args, "id");
                let gone = crate::servers::remove(db, &id)?;
                self.hold_off(&id, false);
                self.remotes.disconnect(&id);
                self.note_error(&id, None);
                self.servers_changed(json!({"closed": id, "removed": true}));
                to(Ok(gone))
            }
            "remote_connect" => {
                // Connected on purpose: a disconnect on purpose before it no longer holds it off.
                self.hold_off(&s(args, "id"), false);
                // PLAN-ACCOUNT-DEVICES 18: the code the window's code box took for a guarded machine.
                if let Some(code) = opt(args, "guardCode").filter(|c| !c.trim().is_empty()) {
                    self.remotes.give_guard_code(&s(args, "id"), &code);
                }
                self.connect_server(args)
            }
            "remote_call" => {
                let route = self.route_for(args)?;
                let events = if b(args, "streams") {
                    opt(args, "onEvent")
                        .filter(|n| !n.is_empty())
                        .map(|n| stream(&n))
                } else {
                    None
                };
                crate::pipes::Link::call(&route, &s(args, "cmd"), args["args"].clone(), events)
            }
            "remote_list" => to(Ok(self.remotes.connected())),
            "remote_states" => self.remote_states(),
            "remote_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.remote_watchers.add(stream(&name));
                }
                self.remote_states()
            }
            "remote_disconnect" => {
                let id = s(args, "id");
                // On purpose (the window's Disconnect, finding z2): it stays off until connected again. A restart's
                // or a twin's disconnect leaves it to the minute's retry.
                if b(args, "held") {
                    self.hold_off(&id, true);
                }
                self.remotes.disconnect(&id);
                self.note_error(&id, None);
                self.servers_changed(json!({"closed": id}));
                Ok(Value::Null)
            }
            "remote_pair" => {
                let name = opt(args, "name")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(super::hostname);
                let p = crate::relay_client::pair(&s(args, "relay"), &s(args, "code"), &name, "")?;
                crate::pairing_keys::set(&p.pairing, &p.key)?;
                Ok(
                    json!({"relay": p.relay, "masterId": p.master_id, "masterName": p.master_name, "pairing": p.pairing}),
                )
            }
            "remote_unpair" => to(crate::pairing_keys::delete(&s(args, "pairing"))),
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_keys::DeviceKeys;
    use crate::device_trust::{By, Row, Trust, look, sign_approval};
    use crate::sink::Sink;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// The pairing keys `drop_pairing_key` was asked to forget (tests never touch the credential store).
    pub(super) static DROPPED_KEYS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn call(m: &Master, cmd: &str, args: Value) -> Result<Value, String> {
        let streams = |_: &str| Sink::new(|_: Value| true);
        m.dispatch(cmd, &args, &streams, &Mutex::new(HashSet::new()))
    }

    /// Two devices of one account on a local relay: "Test Zorin" answers (remote access on, one project), "Test Mac"
    /// connects. Both trust Zorin's key; Zorin trusts the Mac's only when `zorin_trusts_mac`. The Mac's list of your
    /// devices holds Zorin.
    struct Pair {
        relay: String,
        _server: Arc<crate::relay_server::Relay>,
        z: Arc<Master>,
        m: Arc<Master>,
        _dirs: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
    }

    fn two_devices(zorin_trusts_mac: bool) -> Pair {
        let (relay, server) = crate::relay_server::start_local_relay(
            crate::relay_wire::PING_EVERY,
            crate::relay_wire::SILENT,
        )
        .unwrap();
        let uid = "7";
        let zorin = Arc::new(DeviceKeys::for_test());
        let mac = Arc::new(DeviceKeys::for_test());
        let row = |id: &str, name: &str, k: &DeviceKeys| {
            let p = k.public();
            let mut r = Row {
                id: id.into(),
                name: name.into(),
                sign_key: p.sign_key,
                seal_key: p.seal_key,
                approved_by: None,
                approved_at: 100,
                this: false,
                two_step: false,
            };
            r.approved_by = Some(By {
                device: String::new(),
                key: zorin.public().sign_key,
                signature: sign_approval(&zorin, uid, &r, 100),
            });
            r
        };
        let all = [
            row("s-1", "Test Zorin", &zorin),
            row("s-2", "Test Mac", &mac),
        ];
        let trust_of = |dir: &Path, k: &DeviceKeys, rows: &[Row]| {
            let me = k.public().sign_key;
            let rows: Vec<Row> = rows
                .iter()
                .cloned()
                .map(|mut r| {
                    r.this = r.sign_key == me;
                    r
                })
                .collect();
            let mut t = Trust {
                me,
                uid: uid.into(),
                // PLAN-ACCOUNT-DEVICES 13: the owner said on this device that its approver was them.
                confirmed: rows
                    .iter()
                    .find(|r| r.this)
                    .and_then(|r| r.approved_by.as_ref())
                    .map(|b| b.key.clone())
                    .unwrap_or_default(),
                ..Default::default()
            };
            look(&mut t, &rows);
            t.write(dir).unwrap();
            t
        };
        let zorin_dir = tempfile::tempdir().unwrap();
        let mac_dir = tempfile::tempdir().unwrap();
        trust_of(
            zorin_dir.path(),
            &zorin,
            if zorin_trusts_mac { &all } else { &all[..1] },
        );
        let mac_trust = trust_of(mac_dir.path(), &mac, &all);
        let z = Master::open(zorin_dir.path()).unwrap().shared();
        z.relay.use_device_keys(zorin.clone());
        z.relay
            .configure(&relay, "Test Zorin", true, z.clone())
            .unwrap();
        let project = tempfile::Builder::new()
            .prefix("plainmarker")
            .tempdir()
            .unwrap();
        crate::projects::add(&z.db, &project.path().to_string_lossy()).unwrap();
        let m = Master::open(mac_dir.path()).unwrap().shared();
        m.relay.use_device_keys(mac.clone());
        m.relay
            .configure(&relay, "Test Mac", false, m.clone())
            .unwrap();
        let site = json!([
            {"id": "s-1", "name": "Test Zorin", "machine": z.machine_id, "signKey": zorin.public().sign_key,
             "seen": crate::store::now()},
            {"id": "s-2", "name": "Test Mac", "machine": m.machine_id, "signKey": mac.public().sign_key, "this": true},
        ]);
        m.keep_account_list(crate::account_list::build(
            &site,
            &mac_trust,
            &[],
            crate::store::now(),
        ));
        Pair {
            relay,
            _server: server,
            z,
            m,
            _dirs: (zorin_dir, mac_dir, project),
        }
    }

    impl Pair {
        /// The Mac pairs with Zorin through the relay, keeps the pairing as a server entry and connects it (its key
        /// handed over directly: tests never use the credential store). Gives the pairing id.
        fn paired(&self) -> String {
            self.paired_with().pairing
        }

        /// The same, giving the whole pairing (to connect with it again).
        fn paired_with(&self) -> crate::relay_client::Paired {
            let code = self.z.relay.pair_start().unwrap();
            std::thread::sleep(Duration::from_millis(200));
            let paired = crate::relay_client::pair(&self.relay, &code, "Test Mac", "").unwrap();
            let pairing = paired.pairing.clone();
            crate::servers::save(
                &self.m.db,
                &json!({"id": "srv-zorin", "name": "Studio Zorin", "color": "#2ea043", "autoConnect": true,
                    "target": "relay", "machineId": self.z.machine_id,
                    "relay": {"url": self.relay, "masterId": paired.master_id, "pairing": pairing}}),
            )
            .unwrap();
            self.connect(&paired);
            paired
        }

        fn connect(&self, paired: &crate::relay_client::Paired) {
            let on_end: OnEnd = Arc::new(|_: &str| {});
            self.m
                .remotes
                .connect(on_end, "srv-zorin", Transport::Relay(paired.clone()))
                .unwrap();
        }

        fn entry(&self, id: &str) -> Option<Value> {
            crate::servers::list(&self.m.db)
                .unwrap()
                .into_iter()
                .find(|s| s["id"] == id)
        }

        fn zorin_pairings(&self) -> Vec<String> {
            self.z
                .relay
                .status()
                .devices
                .into_iter()
                .map(|d| d.0)
                .collect()
        }

        fn end(&self) {
            self.m.remotes.disconnect_all();
            self.z
                .relay
                .configure(&self.relay, "Test Zorin", false, self.z.clone())
                .unwrap();
        }
    }

    /// PLAN-ACCOUNT-DEVICES 9: a pairing with one of your devices turns into a link by the devices' keys once that link
    /// has worked: the same entry (id, name, colour) reaches it by its keys, the connection is up on the new road and
    /// answers, Zorin forgot the pairing and the Mac its key. A pairing with a machine not on the account stays.
    #[test]
    fn a_pairing_with_one_of_your_devices_moves_over_after_one_good_link() {
        let p = two_devices(true);
        let pairing = p.paired();
        assert_eq!(p.zorin_pairings(), std::slice::from_ref(&pairing));
        crate::servers::save(
            &p.m.db,
            &json!({"id": "srv-friend", "target": "relay", "machineId": "m-friend",
                "relay": {"url": p.relay, "masterId": "x", "pairing": "pr-friend"}}),
        )
        .unwrap();
        // Zorin's key reaches the relay just after its welcome: tried until the link works.
        let deadline = Instant::now() + Duration::from_secs(10);
        let moved = loop {
            let moved = p.m.move_pairings_over();
            if !moved.is_empty() || Instant::now() > deadline {
                break moved;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        assert_eq!(moved, ["srv-zorin"]);
        let e = p.entry("srv-zorin").unwrap();
        assert_eq!(e["target"], "account");
        assert_eq!(e["account"]["device"], "s-1");
        assert_eq!(e["name"], "Studio Zorin");
        assert_eq!(e["color"], "#2ea043");
        assert!(e.get("relay").is_none());
        // Up on the new road, and it answers; the quiet trial connection is gone.
        let states = call(&p.m, "remote_states", json!({})).unwrap();
        assert_eq!(states["srv-zorin"]["state"], "on", "{states}");
        assert!(
            p.m.remotes
                .connected()
                .iter()
                .all(|c| !c.starts_with("moving-"))
        );
        let got = call(
            &p.m,
            "remote_call",
            json!({"master": "srv-zorin", "cmd": "projects_list", "args": {}}),
        )
        .unwrap();
        assert!(got.to_string().contains("plainmarker"), "{got}");
        // Zorin forgot the pairing; the Mac forgot its key.
        assert!(p.zorin_pairings().is_empty());
        assert!(DROPPED_KEYS.lock().unwrap().contains(&pairing));
        // The friend's machine stays a pairing, and the device's server is the moved entry.
        assert_eq!(p.entry("srv-friend").unwrap()["target"], "relay");
        assert_eq!(
            call(&p.m, "account_list", json!({})).unwrap()[1]["server"],
            "srv-zorin"
        );
        // Nothing more to move at the next look.
        assert!(p.m.move_pairings_over().is_empty());
        p.end();
    }

    /// PLAN-ACCOUNT-DEVICES 9: while the link by device keys does not work (here Zorin does not trust the Mac yet), the
    /// pairing stays as it was and keeps working; nothing is forgotten on either side.
    #[test]
    fn a_pairing_stays_while_the_account_link_fails() {
        let p = two_devices(false);
        let pairing = p.paired();
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            assert!(p.m.move_pairings_over().is_empty());
            std::thread::sleep(Duration::from_millis(200));
        }
        let e = p.entry("srv-zorin").unwrap();
        assert_eq!(e["target"], "relay");
        assert_eq!(e["relay"]["pairing"], pairing.as_str());
        assert_eq!(p.zorin_pairings(), std::slice::from_ref(&pairing));
        assert!(!DROPPED_KEYS.lock().unwrap().contains(&pairing));
        assert!(
            p.m.remotes
                .connected()
                .iter()
                .all(|c| !c.starts_with("moving-"))
        );
        let got = crate::pipes::Link::call(
            &p.m.remotes.route("srv-zorin", vec![]).unwrap(),
            "projects_list",
            json!({}),
            None,
        )
        .unwrap();
        assert!(got.to_string().contains("plainmarker"), "{got}");
        p.end();
    }

    /// PLAN-ACCOUNT-DEVICES 9: only one of your devices on an account session may ask a machine to forget a pairing;
    /// a paired computer or a window is refused, and the pairing stays.
    #[test]
    fn only_one_of_your_devices_can_ask_to_forget_a_pairing() {
        let p = two_devices(true);
        let pairing = p.paired();
        let args = json!({"pairing": pairing});
        let paired = super::super::Peer::Paired(pairing.clone(), Arc::downgrade(&p.z.relay));
        for peer in [super::super::Peer::Own, paired] {
            assert!(p.z.forget_pairing_for(&peer, &args).is_err());
        }
        let stranger = DeviceKeys::for_test().public().sign_key;
        assert!(
            p.z.forget_pairing_for(&super::super::Peer::Account(stranger), &args)
                .is_err()
        );
        assert_eq!(p.zorin_pairings(), std::slice::from_ref(&pairing));
        p.end();
    }

    /// PLAN-ACCOUNT-DEVICES 10: a paired computer reaches every project until it is limited; limited, it sees and
    /// works on the chosen projects only (the others hidden and refused, and so is anything beyond a project), its open
    /// session ended at once; a session of one of your account's devices is never limited.
    #[test]
    fn a_paired_computer_limited_to_a_project_sees_and_reaches_only_that_one() {
        let p = two_devices(true);
        let other = tempfile::Builder::new()
            .prefix("othermarker")
            .tempdir()
            .unwrap();
        crate::projects::add(&p.z.db, &other.path().to_string_lossy()).unwrap();
        let ids: Vec<(String, String)> = crate::projects::list(&p.z.db)
            .unwrap()
            .into_iter()
            .map(|x| (x.id, x.path))
            .collect();
        let id_of = |marker: &str| {
            ids.iter()
                .find(|(_, path)| path.contains(marker))
                .unwrap()
                .0
                .clone()
        };
        let (shared, hidden) = (id_of("plainmarker"), id_of("othermarker"));
        let paired = p.paired_with();
        let pairing = paired.pairing.clone();
        let ask = |cmd: &str, args: Value| {
            crate::pipes::Link::call(
                &p.m.remotes.route("srv-zorin", vec![]).unwrap(),
                cmd,
                args,
                None,
            )
        };
        // Not limited (every pairing made before limits): every project.
        let all = ask("projects_list", json!({})).unwrap().to_string();
        assert!(
            all.contains("plainmarker") && all.contains("othermarker"),
            "{all}"
        );

        call(
            &p.z,
            "relay_device_limit",
            json!({"pairing": pairing, "projects": [shared]}),
        )
        .unwrap();
        assert_eq!(
            p.z.relay.status().limits.get(&pairing),
            Some(&vec![shared.clone()])
        );
        // The open session ended with its new limit; the computer connects again, as its window does by itself.
        let deadline = Instant::now() + Duration::from_secs(10);
        while ask("projects_list", json!({})).is_ok() {
            assert!(Instant::now() < deadline, "the session outlived its limit");
            std::thread::sleep(Duration::from_millis(20));
        }
        p.m.remotes.disconnect("srv-zorin");
        p.connect(&paired);
        let list = ask("projects_list", json!({})).unwrap().to_string();
        assert!(
            list.contains("plainmarker") && !list.contains("othermarker"),
            "{list}"
        );
        assert!(ask("files_list_dir", json!({"projectId": shared, "path": ""})).is_ok());
        let e = ask("files_list_dir", json!({"projectId": hidden, "path": ""})).unwrap_err();
        assert!(e.contains("shares only some"), "{e}");
        assert!(ask("settings_get", json!({"projectId": shared})).is_err());
        assert!(ask("servers_list", json!({})).is_err());

        // One of your devices on an account session: not limited.
        let account =
            json!({"id": "account-s-1", "target": "account", "account": {"device": "s-1"}});
        let deadline = Instant::now() + Duration::from_secs(10);
        while call(&p.m, "remote_connect", account.clone()).is_err() {
            assert!(Instant::now() < deadline, "no account link");
            std::thread::sleep(Duration::from_millis(100));
        }
        let mine = call(
            &p.m,
            "remote_call",
            json!({"master": "account-s-1", "cmd": "projects_list", "args": {}}),
        )
        .unwrap()
        .to_string();
        assert!(mine.contains("othermarker"), "{mine}");

        // Every project again.
        call(
            &p.z,
            "relay_device_limit",
            json!({"pairing": pairing, "projects": null}),
        )
        .unwrap();
        assert!(p.z.relay.status().limits.is_empty());
        assert!(ask("files_list_dir", json!({"projectId": hidden, "path": ""})).is_ok());
        p.end();
    }

    /// A pretend jagnar.com for the guard: one code, taken once.
    struct OneCode(Mutex<bool>);

    impl crate::guard::Checker for OneCode {
        fn two_step_on(&self) -> Result<bool, String> {
            Ok(true)
        }

        fn verify(&self, code: &str) -> Result<(), String> {
            let mut used = self.0.lock().unwrap();
            if code != "246810" || *used {
                return Err("The code is not right (or was used already).".into());
            }
            *used = true;
            Ok(())
        }
    }

    /// PLAN-ACCOUNT-DEVICES 18: the window connects to a guarded device of the account: with no code it gets the
    /// "code needed" answer (its code box), with a wrong code the same, with the right code (`guardCode`, sent ahead of
    /// hello) it connects and its calls answer; "hours" lets the next connect in with no code.
    #[test]
    fn a_window_connects_to_a_guarded_device_with_the_code() {
        use crate::guard::{NEEDED, Who};
        let p = two_devices(true);
        let site = Arc::new(OneCode(Mutex::new(false)));
        p.z.guard.use_site(site.clone());
        p.z.guard
            .set(Who::Here, &json!({"on": true, "mode": "hours"}), &*site)
            .unwrap();
        let account =
            json!({"id": "account-s-1", "target": "account", "account": {"device": "s-1"}});
        let deadline = Instant::now() + Duration::from_secs(10);
        let e = loop {
            let e = call(&p.m, "remote_connect", account.clone()).unwrap_err();
            if e.starts_with(NEEDED) {
                break e;
            }
            assert!(Instant::now() < deadline, "no account link: {e}");
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(e.contains("authenticator"), "{e}");
        assert!(p.m.remotes.connected().is_empty());
        let mut wrong = account.clone();
        wrong["guardCode"] = json!("111111");
        let e = call(&p.m, "remote_connect", wrong).unwrap_err();
        assert!(e.starts_with(NEEDED) && e.contains("not right"), "{e}");
        let mut right = account.clone();
        right["guardCode"] = json!("246810");
        call(&p.m, "remote_connect", right).unwrap();
        let list = call(
            &p.m,
            "remote_call",
            json!({"master": "account-s-1", "cmd": "projects_list", "args": {}}),
        );
        assert!(list.is_ok(), "{list:?}");
        // Hours: connected again with no code.
        call(&p.m, "remote_disconnect", json!({"id": "account-s-1"})).unwrap();
        call(&p.m, "remote_connect", account).unwrap();
        p.end();
    }

    /// PLAN-ACCOUNT-DEVICES 9 (after 11): a device-key entry whose device is no longer yours leaves the list at the
    /// next look; the entries of your devices and the pairings stay.
    #[test]
    fn a_device_key_entry_of_a_device_no_longer_yours_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let m = Master::open(dir.path()).unwrap().shared();
        for e in [
            json!({"id": "account-s-1", "target": "account", "account": {"device": "s-1"}}),
            json!({"id": "account-s-9", "target": "account", "account": {"device": "s-9"}}),
            json!({"id": "srv-friend", "target": "relay", "relay": {"pairing": "pr-friend"}}),
        ] {
            crate::servers::save(&m.db, &e).unwrap();
        }
        let device = crate::account_list::Device {
            id: "s-1".into(),
            name: "Test Zorin".into(),
            system: String::new(),
            kind: "desktop".into(),
            version: String::new(),
            machine: "m-zorin".into(),
            seen: 0,
            signed_in: 0,
            online: false,
            this: false,
            server: None,
        };
        m.drop_leftover_account_entries(&[device]);
        let ids: Vec<String> = crate::servers::list(&m.db)
            .unwrap()
            .into_iter()
            .map(|s| s["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["account-s-1", "srv-friend"]);
        m.drop_leftover_account_entries(&[]);
        let ids: Vec<Value> = crate::servers::list(&m.db)
            .unwrap()
            .into_iter()
            .map(|s| s["id"].clone())
            .collect();
        assert_eq!(ids, [json!("srv-friend")]);
    }

    /// PLAN-ACCOUNT-DEVICES 5/6: picking one of your devices that has no pairing keeps an entry of kind "account" and
    /// connects it like a pairing, over a relay session sealed by the two devices' keys: the hello and a real command
    /// answer, and a disconnect lets it go. Cut off by a sign-out, it ends and is not opened again. A paired machine still
    /// connects by its pairing key beside it.
    #[test]
    fn one_of_your_devices_opens_by_its_keys_and_a_pairing_still_opens_by_its_key() {
        let (relay, _server) = crate::relay_server::start_local_relay(
            crate::relay_wire::PING_EVERY,
            crate::relay_wire::SILENT,
        )
        .unwrap();
        let uid = "7";
        let zorin = Arc::new(DeviceKeys::for_test());
        let mac = Arc::new(DeviceKeys::for_test());
        let row = |id: &str, name: &str, k: &DeviceKeys| {
            let p = k.public();
            let mut r = Row {
                id: id.into(),
                name: name.into(),
                sign_key: p.sign_key,
                seal_key: p.seal_key,
                approved_by: None,
                approved_at: 100,
                this: false,
                two_step: false,
            };
            r.approved_by = Some(By {
                device: String::new(),
                key: zorin.public().sign_key,
                signature: sign_approval(&zorin, uid, &r, 100),
            });
            r
        };
        let rows = [
            row("s-1", "Test Zorin", &zorin),
            row("s-2", "Test Mac", &mac),
        ];
        let trust_of = |dir: &Path, k: &DeviceKeys| {
            let me = k.public().sign_key;
            let rows: Vec<Row> = rows
                .iter()
                .cloned()
                .map(|mut r| {
                    r.this = r.sign_key == me;
                    r
                })
                .collect();
            let mut t = Trust {
                me,
                uid: uid.into(),
                // PLAN-ACCOUNT-DEVICES 13: the owner said on this device that its approver was them.
                confirmed: rows
                    .iter()
                    .find(|r| r.this)
                    .and_then(|r| r.approved_by.as_ref())
                    .map(|b| b.key.clone())
                    .unwrap_or_default(),
                ..Default::default()
            };
            look(&mut t, &rows);
            t.write(dir).unwrap();
            t
        };
        let zorin_dir = tempfile::tempdir().unwrap();
        let mac_dir = tempfile::tempdir().unwrap();
        trust_of(zorin_dir.path(), &zorin);
        let mac_trust = trust_of(mac_dir.path(), &mac);

        // Zorin answers on the relay with remote access on; the Mac only knows the relay's address.
        let z = Master::open(zorin_dir.path()).unwrap().shared();
        z.relay.use_device_keys(zorin.clone());
        z.relay
            .configure(&relay, "Test Zorin", true, z.clone())
            .unwrap();
        let project = tempfile::Builder::new()
            .prefix("plainmarker")
            .tempdir()
            .unwrap();
        crate::projects::add(&z.db, &project.path().to_string_lossy()).unwrap();
        let m = Master::open(mac_dir.path()).unwrap().shared();
        m.relay.use_device_keys(mac.clone());
        m.relay
            .configure(&relay, "Test Mac", false, m.clone())
            .unwrap();
        let site = json!([
            {"id": "s-1", "name": "Test Zorin", "machine": z.machine_id, "signKey": zorin.public().sign_key,
             "seen": crate::store::now()},
            {"id": "s-2", "name": "Test Mac", "machine": m.machine_id, "signKey": mac.public().sign_key, "this": true},
        ]);
        m.keep_account_list(crate::account_list::build(
            &site,
            &mac_trust,
            &[],
            crate::store::now(),
        ));

        // Picked in the list: no pairing, so an "account" entry is kept and named as the device's server.
        let opened = call(&m, "account_device_open", json!({"id": "s-1"})).unwrap();
        assert_eq!(opened, json!({"server": "account-s-1"}));
        let entry = crate::servers::list(&m.db)
            .unwrap()
            .into_iter()
            .find(|s| s["id"] == "account-s-1")
            .unwrap();
        assert_eq!(entry["target"], "account");
        assert_eq!(
            call(&m, "account_list", json!({})).unwrap()[1]["server"],
            "account-s-1"
        );
        // Picked again: the same entry.
        assert_eq!(
            call(&m, "account_device_open", json!({"id": "s-1"})).unwrap(),
            opened
        );

        // The window connects it as any server (Zorin's key reaches the relay just after its welcome).
        let deadline = Instant::now() + Duration::from_secs(10);
        let info = loop {
            match call(&m, "remote_connect", entry.clone()) {
                Ok(info) => break info,
                Err(e) => {
                    assert!(Instant::now() < deadline, "no account link: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        assert_eq!(info["machineId"], z.machine_id.as_str());
        let states = call(&m, "remote_states", json!({})).unwrap();
        assert_eq!(states["account-s-1"]["state"], "on");
        let got = call(
            &m,
            "remote_call",
            json!({"master": "account-s-1", "cmd": "projects_list", "args": {}}),
        )
        .unwrap();
        assert!(got.to_string().contains("plainmarker"), "{got}");
        call(&m, "remote_disconnect", json!({"id": "account-s-1"})).unwrap();
        assert!(!m.remotes.connected().contains(&"account-s-1".to_string()));

        // Connected again, then Zorin is signed out (PLAN-ACCOUNT-DEVICES 11): the Mac forgets its key and cuts the
        // links with it. The connection ends, and every reopen goes through the device-key check, which refuses it.
        call(&m, "remote_connect", entry.clone()).unwrap();
        Trust {
            me: mac.public().sign_key,
            uid: uid.into(),
            ..Default::default()
        }
        .write(mac_dir.path())
        .unwrap();
        assert!(!m.relay.cut_account_links(&|_| false).is_empty());
        let deadline = Instant::now() + Duration::from_secs(10);
        while m.remotes.connected().contains(&"account-s-1".to_string()) {
            assert!(Instant::now() < deadline, "a cut link stayed connected");
            std::thread::sleep(Duration::from_millis(50));
        }
        let e = call(&m, "remote_connect", entry.clone()).unwrap_err();
        assert!(e.contains("not one of your approved devices"), "{e}");
        // The quick retries after the end are refused the same way.
        std::thread::sleep(Duration::from_secs(3));
        assert!(!m.remotes.connected().contains(&"account-s-1".to_string()));
        assert!(!m.relay.has_account_links());

        // A paired machine connects by its pairing key, as before.
        let code = z.relay.pair_start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let paired = crate::relay_client::pair(&relay, &code, "Test Client", "").unwrap();
        let on_end: OnEnd = Arc::new(|_: &str| {});
        let info = m
            .remotes
            .connect(on_end, "p-zorin", Transport::Relay(paired))
            .unwrap();
        assert_eq!(info["machineId"], z.machine_id.as_str());
        let got = crate::pipes::Link::call(
            &m.remotes.route("p-zorin", vec![]).unwrap(),
            "projects_list",
            json!({}),
            None,
        )
        .unwrap();
        assert!(got.to_string().contains("plainmarker"), "{got}");
        m.remotes.disconnect_all();
        z.relay
            .configure(&relay, "Test Zorin", false, z.clone())
            .unwrap();
    }
}
