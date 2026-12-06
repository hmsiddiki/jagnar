//! Links to paired masters for the app (docs/PLAN-MOBILE.md step 6): open one with a kept pairing, call its commands
//! by the master's id (arguments and answers as JSON text), and hear its road on a stream. The links live in the
//! core (crate::links); only plain text crosses.

use crate::frb_generated::StreamSink;
use crate::links::{self, Road};

/// A link's road, told on the stream `link_open` gets: "direct", "relay" or "closed" (ended by itself).
#[derive(Debug, Clone, PartialEq)]
pub struct LinkChange {
    pub id: String,
    pub road: String,
}

fn shown(r: Road) -> String {
    match r {
        Road::Direct => "direct",
        Road::Relay => "relay",
        Road::Closed => "closed",
    }
    .to_string()
}

/// Opens the link to the master in `kept` (an open one is closed first); its road comes on `changes`, first at once.
/// An error says why it could not be opened (no network, the relay or the master not there, this phone removed).
pub fn link_open(kept: String, changes: StreamSink<LinkChange>) -> Result<String, String> {
    let id = links::paired(&kept)?.master_id;
    let who = id.clone();
    links::open(&kept, move |r| {
        let _ = changes.add(LinkChange { id: who.clone(), road: shown(r) });
    })?;
    Ok(id)
}

/// The road of the link to `id`: "direct", "relay" or "closed".
#[flutter_rust_bridge::frb(sync)]
pub fn link_road(id: String) -> String {
    shown(links::road(&id))
}

/// Calls `cmd` on the master `id`; `args` and the answer are JSON text.
pub fn link_call(id: String, cmd: String, args: String) -> Result<String, String> {
    let args = if args.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&args).map_err(|e| format!("Bad arguments: {e}"))?
    };
    links::call(&id, &cmd, args).map(|v| v.to_string())
}

/// Calls a streaming command (`plan_run_watch`, …) on the master `id`. On `events` (JSON text): first
/// `{"answer": …}`, then `{"event": …}` for each event, until the link ends or the app stops listening. An error comes
/// on the stream too.
pub fn link_watch(id: String, cmd: String, args: String, events: StreamSink<String>) -> Result<(), String> {
    let args = if args.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&args).map_err(|e| format!("Bad arguments: {e}"))?
    };
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let answer = links::watch(&id, &cmd, args, move |event| tx.send(serde_json::json!({ "event": event }).to_string()).is_ok())?;
    if events.add(serde_json::json!({ "answer": answer }).to_string()).is_err() {
        return Ok(());
    }
    // The events, in order after the answer.
    std::thread::spawn(move || {
        while let Ok(line) = rx.recv() {
            if events.add(line).is_err() {
                break;
            }
        }
    });
    Ok(())
}

/// Closes the link to `id`.
#[flutter_rust_bridge::frb(sync)]
pub fn link_close(id: String) {
    links::close(&id);
}

/// Closes every link.
#[flutter_rust_bridge::frb(sync)]
pub fn link_close_all() {
    links::close_all();
}
