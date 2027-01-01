// The shared files from src-tauri/src are compiled here with `phone_core` set: their master-only parts are left out.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(phone_core)");
    println!("cargo::rustc-cfg=phone_core");
    for f in [
        "relay.rs",
        "relay_wire.rs",
        "relay_client.rs",
        "direct.rs",
        "account.rs",
        "device_keys.rs",
        "device_trust.rs",
        "account_list.rs",
        "home.rs",
        "relay_links.rs",
        "relay_list.rs",
        "relay_quality.rs",
    ] {
        println!("cargo::rerun-if-changed=../../src-tauri/src/{f}");
    }
}
