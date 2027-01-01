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
/// `kept` is a kept pairing, or one of the account's devices as `account_devices` gives it (PLAN-ACCOUNT-DEVICES 8).
/// An error says why it could not be opened (no network, the relay or the master not there, this phone removed).
/// The error goes on the stream, and only there: the bridge runs a streaming function without awaiting it, so a
/// returned error never reached the app (it stayed on "Connecting…" when this phone was removed) and only showed up
/// as an uncaught error. The id given back is empty then.
pub fn link_open(kept: String, changes: StreamSink<LinkChange>) -> Result<String, String> {
    let id = match links::link_id(&kept) {
        Ok(id) => id,
        Err(e) => return Ok(told(&changes, e)),
    };
    let who = id.clone();
    let sink = changes.clone();
    if let Err(e) = links::open(&kept, move |r| {
        let _ = sink.add(LinkChange {
            id: who.clone(),
            road: shown(r),
        });
    }) {
        return Ok(told(&changes, e));
    }
    Ok(id)
}

/// Puts `why` on `sink` as its error; gives back what a streaming function then returns.
fn told<T: crate::frb_generated::SseEncode, R: Default>(sink: &StreamSink<T>, why: String) -> R {
    let _ = sink.add_error(flutter_rust_bridge::for_generated::anyhow::Error::msg(why));
    R::default()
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

/// Mobile step 11: gives the master `id` this phone's push token, so a new Inbox item there wakes this phone with a
/// push that says nothing of it (empty: no more pushes from it).
pub fn link_push_token(id: String, token: String) -> Result<(), String> {
    links::push_token(&id, &token)
}

/// Calls a streaming command (`plan_run_watch`, …) on the master `id`. On `events` (JSON text): first
/// `{"answer": …}`, then `{"event": …}` for each event, until the link ends or the app stops listening. An error comes
/// on the stream too.
pub fn link_watch(
    id: String,
    cmd: String,
    args: String,
    events: StreamSink<String>,
) -> Result<(), String> {
    let args = if args.trim().is_empty() {
        serde_json::json!({})
    } else {
        match serde_json::from_str(&args) {
            Ok(a) => a,
            Err(e) => return Ok(told(&events, format!("Bad arguments: {e}"))),
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let answer = match links::watch(&id, &cmd, args, move |event| {
        tx.send(serde_json::json!({ "event": event }).to_string())
            .is_ok()
    }) {
        Ok(a) => a,
        Err(e) => return Ok(told(&events, e)),
    };
    if events
        .add(serde_json::json!({ "answer": answer }).to_string())
        .is_err()
    {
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

/// PLAN-MULTI-RELAY 9: the app is in front again: every open link is checked now (one Android let die in the
/// background is found in a few seconds, not at its next ping).
#[flutter_rust_bridge::frb(sync)]
pub fn link_check_all() {
    links::check_all();
}

/// Closes every link.
#[flutter_rust_bridge::frb(sync)]
pub fn link_close_all() {
    links::close_all();
}
