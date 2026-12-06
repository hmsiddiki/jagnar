//! The phone app's core (docs/PLAN-MOBILE.md step 2): the handler end of a Jagnar master, nothing else. The phone
//! pairs with a master by its code, opens a session through the relay (sealed end to end), calls the master's
//! commands, hears their events and moves to a direct link when both are on the same network.
//!
//! The connection code is not written again here: relay.rs, relay_wire.rs, relay_client.rs, direct.rs and account.rs
//! (the jagnar.com sign-in) are compiled from src-tauri/src as they are (build.rs sets `phone_core`, which leaves out
//! their master-only parts), so the desktop and the phone speak one protocol and a fix there is a fix here.

#[path = "../../../src-tauri/src/account.rs"]
pub mod account;
#[path = "../../../src-tauri/src/direct.rs"]
pub mod direct;
#[path = "../../../src-tauri/src/relay.rs"]
pub mod relay;
#[path = "../../../src-tauri/src/relay_client.rs"]
pub mod relay_client;
#[path = "../../../src-tauri/src/relay_wire.rs"]
pub mod relay_wire;

pub mod api;
mod frb_generated;
mod kept;
pub mod links;
pub mod master;

pub use master::{Change, Events, Master, pair};
pub use relay_client::Paired;
