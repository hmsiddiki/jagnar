//! The core's own answers: its version and checks of what the owner types, so the app can tell at once whether an
//! address or a code can work (pairing and sessions come with the screens that use them).

/// Sets up the core when the app starts (panics and logs go to the app's log).
#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// The core's version (shown in the app's About, and the app's first check that the core answers).
#[flutter_rust_bridge::frb(sync)]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The relay address as it will be used: empty means Jagnar's own relay; an error says what is wrong.
#[flutter_rust_bridge::frb(sync)]
pub fn check_relay_address(address: String) -> Result<String, String> {
    crate::relay_client::check_relay_url(&address)
}

/// A typed pairing code as the master shows it (`K7QF-29MX-T4HD`); an error says what is wrong.
#[flutter_rust_bridge::frb(sync)]
pub fn read_pairing_code(typed: String) -> Result<String, String> {
    crate::relay::Code::parse(&typed).map(|c| c.shown())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_the_app_without_any_network() {
        assert!(!core_version().is_empty());
        assert_eq!(
            check_relay_address(String::new()).unwrap(),
            crate::relay_client::DEFAULT_RELAY
        );
        assert!(check_relay_address("http://example.com".into()).is_err());
        assert_eq!(
            read_pairing_code("k7qf 29mx t4hd".into()).unwrap(),
            "K7QF-29MX-T4HD"
        );
        assert!(read_pairing_code("K7QF".into()).is_err());
    }
}

#[cfg(test)]
mod version_tests {
    /// The version the phone reports to jagnar.com is the core's: it must be the app's own (pubspec `version:`
    /// without the build number), or the device list shows a version that was never released.
    #[test]
    fn the_core_version_is_the_apps_version() {
        let pubspec =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../pubspec.yaml"))
                .unwrap();
        let app = pubspec
            .lines()
            .find_map(|l| l.strip_prefix("version:"))
            .map(|v| v.trim().split('+').next().unwrap_or("").to_string())
            .unwrap();
        assert_eq!(super::core_version(), app);
    }
}
