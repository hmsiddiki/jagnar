//! The phone app's core (docs/PLAN-MOBILE.md step 2): the handler end of a Jagnar master, nothing else. The phone
//! pairs with a master by its code, opens a session through the relay (sealed end to end), calls the master's
//! commands, hears their events and moves to a direct link when both are on the same network.
//!
//! The connection code is not written again here: relay.rs, relay_wire.rs, relay_client.rs, direct.rs and account.rs
//! (the jagnar.com sign-in) are compiled from src-tauri/src as they are (build.rs sets `phone_core`, which leaves out
//! their master-only parts), so the desktop and the phone speak one protocol and a fix there is a fix here. The
//! account's devices (PLAN-ACCOUNT-DEVICES 8) come the same way: device_keys.rs (the phone's own keys),
//! device_trust.rs (approvals and what is trusted), account_list.rs (your devices in one list) and home.rs (the
//! direct link between two of them).

#[path = "../../../src-tauri/src/account.rs"]
pub mod account;
#[path = "../../../src-tauri/src/account_list.rs"]
pub mod account_list;
#[path = "../../../src-tauri/src/device_keys.rs"]
pub mod device_keys;
#[path = "../../../src-tauri/src/device_trust.rs"]
pub mod device_trust;
#[path = "../../../src-tauri/src/direct.rs"]
pub mod direct;
#[path = "../../../src-tauri/src/home.rs"]
pub mod home;
#[path = "../../../src-tauri/src/relay.rs"]
pub mod relay;
#[path = "../../../src-tauri/src/relay_client.rs"]
pub mod relay_client;
#[path = "../../../src-tauri/src/relay_wire.rs"]
pub mod relay_wire;

pub mod api;
pub mod devices;
mod frb_generated;
mod kept;
pub mod links;
pub mod master;

pub use master::{Change, Events, Master, pair};
pub use relay_client::Paired;
