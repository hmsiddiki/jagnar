//! Jagnar's data folder (database, MCP configs, browser state), set once at start-up.

use std::path::PathBuf;
use std::sync::OnceLock;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_data_dir(dir: PathBuf) {
    // Tests run side by side: the first master opened would move every other test's data folder mid-test, so tests
    // keep the one in the temp directory.
    if cfg!(test) {
        return;
    }
    let _ = DATA_DIR.set(dir);
}

/// The data folder; before it is set (in tests), a folder in the temp directory.
pub fn data_dir() -> PathBuf {
    DATA_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("jagnar-data"))
}

/// The default data folder of a master without a window: `$XDG_DATA_HOME/jagnar` or `~/.local/share/jagnar` (on
/// Windows, `%APPDATA%\\jagnar-master`).
pub fn default_master_dir() -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
            .join("jagnar-master");
    }
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("jagnar");
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/jagnar")
}
