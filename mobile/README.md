# Jagnar for phones

The Android app (iPhone later): reach your Jagnar computers, follow and steer their runs, answer what they ask.
The screens are Flutter (`lib/`); the connection to the computers is the Rust core in `rust/`, which compiles
`src-tauri/src/relay.rs`, `relay_wire.rs`, `relay_client.rs`, `direct.rs` and `account.rs` as they are (one protocol
and one sign-in for the desktop and the phone). flutter_rust_bridge joins the two: `rust/src/api` is what the app may call.

## Build and test

Needs Flutter, the Android SDK with its NDK, and the Rust Android targets (`rustup target add aarch64-linux-android
armv7-linux-androideabi x86_64-linux-android`).

    flutter test                                  # the screens
    cd rust && cargo test                         # the core, against a real master through a local relay
    flutter test integration_test -d <device>     # the app with the real core, on a phone or emulator
    flutter build apk --debug                     # builds the core for Android too (cargokit)

Pushes: a build only receives them when it is given the Firebase app settings. `node scripts/flutter-fcm.mjs build apk
--release` (or `run`, `drive`) reads `firebase-google-services.json` from the private publisher folder and passes its
four values as `--dart-define`; without that file the build works with pushes off. The file is never committed. The
relay sends the pushes with the Firebase service account (`jagnar-relay --fcm <file>`).

After changing `rust/src/api`: `flutter_rust_bridge_codegen generate` (writes `lib/src/rust` and
`rust/src/frb_generated.rs`).

Secrets: pairing keys (`machine:<id>`) and the jagnar.com sign-in (`account:<site>`) live only in the Android Keystore
(`lib/src/secrets.dart`, flutter_secure_storage); backups are off. The core holds the sign-in in memory and sends every
change back on a stream for the app to write (`rust/src/api/account.rs`). The browser sign-in uses the address
registered for Jagnar on jagnar.com (the loopback port 47213); the core then sends the tab on to
`dev.jagnar.mobile:/signed-in`, which brings the app back.

Restart check on an emulator: `flutter drive --keep-app-running --driver=test_driver/integration_test.dart
--target=integration_test/keep_test.dart`, then `flutter build apk --debug` (the drive overwrote the APK), `adb install -r`
and start the app: Machines shows "Restart check".

Pairing: on the computer, Settings, Servers, remote access, Pair a device shows a code and its QR code
(`jagnar://pair?code=…[&relay=…]`); the phone's Pair a computer scans it or takes the code (or the whole link) typed.
Links: the app keeps one link per paired computer in the core (`rust/src/links.rs`, `rust/src/api/links.rs`), straight
over the home network when the computer offers it, through the relay elsewhere; `lib/src/links.dart` tries a lost link
again after 5 s, 15 s, 30 s, then every minute while the app is in front, and at once when it comes back to the front.

Runs: `lib/src/runs.dart` lists the picked project's plans (`files_markdown`, found and read like the window's task
lists) and follows its run with `plan_run_watch` (`Links.watch`, the core's `link_watch` stream: the answer, then each
event), watched again whenever the link comes back. Start and Resume send `plan_run_start_kept {projectId, file}`: the
computer starts it with its kept settings (as `jagnar-master plan run` does), so a computer that never ran a plan from a
window refuses it plainly. Pause and Stop send `plan_run_pause` and `plan_run_stop`.

For a live check against a test master on the Mac: run `jagnar-relay --listen 127.0.0.1:47300`, set that relay in the
test build's remote access, and `adb reverse tcp:47300 tcp:47300` (plain `ws://` relays are allowed only on loopback).

Colours, type and spacing: `lib/theme.dart`, from the "Phone" part of the design notes.
