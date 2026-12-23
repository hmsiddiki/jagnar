//! What the Flutter app calls (flutter_rust_bridge reads this module and writes lib/src/rust in the app). Only plain
//! types cross: the rest of the core stays in Rust.

pub mod core;

pub mod account;
pub mod devices;
pub mod machines;
pub mod links;
