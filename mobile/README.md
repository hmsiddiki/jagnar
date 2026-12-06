# Jagnar for phones

The Android app (iPhone later): reach your Jagnar computers, follow and steer their runs, answer what they ask.
The screens are Flutter (`lib/`); the connection to the computers is the Rust core in `rust/`, which compiles
`src-tauri/src/relay.rs`, `relay_wire.rs`, `relay_client.rs` and `direct.rs` as they are (one protocol for the
desktop and the phone). flutter_rust_bridge joins the two: `rust/src/api` is what the app may call.

## Build and test

Needs Flutter, the Android SDK with its NDK, and the Rust Android targets (`rustup target add aarch64-linux-android
armv7-linux-androideabi x86_64-linux-android`).

    flutter test                                  # the screens
    cd rust && cargo test                         # the core, against a real master through a local relay
    flutter test integration_test -d <device>     # the app with the real core, on a phone or emulator
    flutter build apk --debug                     # builds the core for Android too (cargokit)

After changing `rust/src/api`: `flutter_rust_bridge_codegen generate` (writes `lib/src/rust` and
`rust/src/frb_generated.rs`).

Colours, type and spacing: `lib/theme.dart`, from the "Phone" part of the design notes.
