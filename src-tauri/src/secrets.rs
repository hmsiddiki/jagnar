//! Project secrets: logins, passwords and keys a project's work needs (a test database login, for example). The values
//! live in the system's credential store, one entry per project, and never go back to the window, into plans, chats,
//! memory or Jagnar's database. Every agent session and the project's test command get them as environment variables,
//! so every step and every model has them without anyone seeing or typing them again. A server build (no credential
//! store, 24z3 A3) reads them from its own environment instead: `JAGNAR_SECRET_DB_PASSWORD` gives `DB_PASSWORD` to
//! every project's work there; the window cannot add or remove them, and says where to set them.

use std::collections::BTreeMap;

/// The credential store under the three calls every secret of Jagnar goes through. The desktop build uses the system's
/// store (keyring) on Windows and Linux; on a Mac (mk1) a file only the user can read (see `file_store`), since the
/// Keychain asks for the password after every update of an app without an Apple team id. A server build without the
/// desktop feature has none: nothing is read, saving says so, deleting is a no-op.
#[cfg(feature = "desktop")]
pub(crate) mod store {
    /// The system's credential store under Jagnar's name (a Mac reads its old items in `mac::Keychain`).
    #[cfg(not(target_os = "macos"))]
    pub(crate) mod system {
        fn entry(key: &str) -> Result<keyring::Entry, String> {
            keyring::Entry::new("Jagnar", key).map_err(|e| e.to_string())
        }

        /// The item, None when there is none, Err when the store would not give it.
        pub fn read(key: &str) -> Result<Option<String>, String> {
            match entry(key)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }

        pub fn write(key: &str, text: &str) -> Result<(), String> {
            entry(key)?.set_password(text).map_err(|e| e.to_string())
        }

        pub fn delete(key: &str) -> Result<(), String> {
            match entry(key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }

    /// Tests keep their secrets in a folder of this run. On the real store a test master found this computer's Jagnar
    /// sign-in and reported its made-up device key to the account, and the other devices then refused this one.
    fn test_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("jagnar-test-store-{}", std::process::id()))
    }

    pub fn read(key: &str) -> Option<String> {
        if cfg!(test) {
            return super::file_store::read(&test_dir(), key, None);
        }
        real::read(key)
    }

    pub fn write(key: &str, text: &str) -> Result<(), String> {
        if cfg!(test) {
            return super::file_store::write(&test_dir(), key, text);
        }
        real::write(key, text)
    }

    pub fn delete(key: &str) -> Result<(), String> {
        if cfg!(test) {
            return super::file_store::delete(&test_dir(), key, None);
        }
        real::delete(key)
    }

    #[cfg(target_os = "macos")]
    use super::mac as real;

    // Windows and Linux: the system's store, or (start at boot on, see `boot`) the file of the user's that a Mac uses.
    #[cfg(not(target_os = "macos"))]
    mod real {
        use super::super::{boot, file_store};
        use super::system;

        pub fn read(key: &str) -> Option<String> {
            match boot::file_dir() {
                Some(dir) => file_store::read(&dir, key, Some(&boot::System)),
                None => system::read(key).ok().flatten(),
            }
        }

        pub fn write(key: &str, text: &str) -> Result<(), String> {
            match boot::file_dir() {
                Some(dir) => file_store::write(&dir, key, text),
                None => system::write(key, text),
            }
        }

        pub fn delete(key: &str) -> Result<(), String> {
            match boot::file_dir() {
                Some(dir) => file_store::delete(&dir, key, Some(&boot::System)),
                None => system::delete(key),
            }
        }
    }
}

/// T4 (start at boot, Windows and Linux): the system's store opens only when the user signs in to the computer, so a
/// master started at boot could not read the Jagnar sign-in or a project's secrets. With start at boot on, they live in
/// the file of the user's a Mac always uses (mk1), in the app's own data folder; turned off, they go back. The file's
/// being there is the switch, so every process on the machine (the window and each master) agrees.
#[cfg(all(feature = "desktop", not(target_os = "macos")))]
pub(crate) mod boot {
    use super::file_store::{self, Old};
    use super::store::system;
    use std::path::PathBuf;

    /// The installed app's data folder (the same for the window and every master on this machine).
    pub fn dir() -> PathBuf {
        // The installed app's folder, as on a Mac: every Jagnar on the machine shares the store under "Jagnar", so a
        // test build beside it must find the secrets where the installed one keeps them.
        crate::data_location::Defaults::installed().base
    }

    /// The folder of the file, when the secrets are kept there.
    pub fn file_dir() -> Option<PathBuf> {
        let d = dir();
        d.join(file_store::FILE).is_file().then_some(d)
    }

    /// The system's store under Jagnar's name, as the store the items move from.
    pub struct System;

    impl Old for System {
        fn names(&self) -> Result<Vec<String>, String> {
            names()
        }
        fn read(&self, key: &str) -> Result<Option<String>, String> {
            system::read(key)
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            system::delete(key)
        }
    }

    #[cfg(windows)]
    fn names() -> Result<Vec<String>, String> {
        use windows_sys::Win32::Security::Credentials::{CREDENTIALW, CredEnumerateW, CredFree};
        let filter: Vec<u16> = "*.Jagnar\0".encode_utf16().collect();
        let mut count = 0u32;
        let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: the filter is NUL-ended; the list is freed with CredFree below.
        if unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut list) } == 0 {
            // ERROR_NOT_FOUND: none kept.
            return Ok(Vec::new());
        }
        let mut keys = Vec::new();
        for i in 0..count as usize {
            // SAFETY: CredEnumerateW gave `count` valid pointers, each target NUL-ended.
            let target = unsafe {
                let p = (**list.add(i)).TargetName;
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
            };
            if let Some(k) = target.strip_suffix(".Jagnar") {
                keys.push(k.to_string());
            }
        }
        // SAFETY: the list came from CredEnumerateW.
        unsafe { CredFree(list as *const _) };
        Ok(keys)
    }

    #[cfg(not(windows))]
    fn names() -> Result<Vec<String>, String> {
        use dbus_secret_service::{EncryptionType, SecretService};
        let ss = SecretService::connect(EncryptionType::Dh)
            .map_err(|e| format!("the Secret Service: {e}"))?;
        let found = ss
            .search_items(std::collections::HashMap::from([("service", "Jagnar")]))
            .map_err(|e| e.to_string())?;
        let mut keys: Vec<String> = found
            .unlocked
            .iter()
            .chain(found.locked.iter())
            .filter_map(|i| i.get_attributes().ok()?.get("username").cloned())
            .collect();
        keys.sort();
        keys.dedup();
        Ok(keys)
    }

    /// Start at boot turned on: every secret moves into the file (each kept there first, then deleted in the store).
    pub fn to_file() -> Result<(), String> {
        file_store::move_old(&dir(), &System)?;
        if file_dir().is_none() {
            return Err("The secrets file could not be made.".into());
        }
        Ok(())
    }

    /// Start at boot turned off: every secret goes back into the system's store, then the file goes. One the store
    /// would not take keeps the file (and the secrets in it) as it was.
    pub fn to_store() -> Result<(), String> {
        file_store::drain(&dir(), &|k, v| system::write(k, v))
    }
}

/// Where the secrets are kept now: "file" (a Mac, or start at boot on) or "store".
pub fn kept_in_file() -> bool {
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    {
        true
    }
    #[cfg(all(feature = "desktop", not(target_os = "macos")))]
    {
        boot::file_dir().is_some()
    }
    #[cfg(not(feature = "desktop"))]
    {
        false
    }
}

/// mk1: the Mac's secrets in one file of the user's, `~/Library/Application Support/dev.jagnar.desktop/` (the app's
/// own data folder), whichever data folder a process uses: the window, This PC's master and other masters on the Mac
/// share it, as they shared the Keychain. The Keychain items kept before are moved in once, then deleted there.
#[cfg(all(feature = "desktop", target_os = "macos"))]
mod mac {
    use super::file_store::{self, Old};
    use std::path::PathBuf;

    pub fn dir() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join("Library/Application Support/dev.jagnar.desktop")
    }

    /// The Keychain's items of one service: "Jagnar" (a test uses its own name).
    pub(super) struct Keychain(pub &'static str);

    impl Keychain {
        fn entry(&self, key: &str) -> Result<keyring::Entry, String> {
            keyring::Entry::new(self.0, key).map_err(|e| e.to_string())
        }
    }

    impl Old for Keychain {
        fn names(&self) -> Result<Vec<String>, String> {
            use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
            let mut o = ItemSearchOptions::new();
            o.class(ItemClass::generic_password())
                .service(self.0)
                .load_attributes(true)
                .limit(Limit::All);
            match o.search() {
                Ok(found) => Ok(found
                    .iter()
                    .filter_map(|r| r.simplify_dict()?.get("acct").cloned())
                    .collect()),
                // errSecItemNotFound: nothing kept there.
                Err(e) if e.code() == -25300 => Ok(vec![]),
                Err(e) => Err(e.to_string()),
            }
        }

        fn read(&self, key: &str) -> Result<Option<String>, String> {
            match self.entry(key)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            match self.entry(key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }

    /// The Keychain items move once a process first needs a secret (one last password box per item, never again).
    fn moved() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Err(e) = file_store::move_old(&dir(), &Keychain("Jagnar")) {
                eprintln!("jagnar: the Keychain items could not all be moved: {e}");
            }
        });
    }

    pub fn read(key: &str) -> Option<String> {
        moved();
        file_store::read(&dir(), key, Some(&Keychain("Jagnar")))
    }

    pub fn write(key: &str, text: &str) -> Result<(), String> {
        moved();
        file_store::write(&dir(), key, text)
    }

    pub fn delete(key: &str) -> Result<(), String> {
        moved();
        file_store::delete(&dir(), key, Some(&Keychain("Jagnar")))
    }

    /// FileVault: the file is only as safe as the disk when the Mac is off. Asked once per process.
    pub fn file_vault_off() -> bool {
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *OFF.get_or_init(|| {
            std::process::Command::new("fdesetup")
                .arg("status")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains("FileVault is Off"))
                .unwrap_or(false)
        })
    }
}

/// A file of secrets readable by its user only (mk1, the Mac's store): `{"moved": .., "items": {name: text}}`. Every
/// change is made under a lock (the window and the masters share it), written to a new private file first and moved
/// into place; on a Mac that new file is also left out of Time Machine before it takes the place. An unreadable file is
/// never written over. Jagnar's backups leave it out by name, and the agents are refused any call that names it.
#[cfg_attr(not(all(feature = "desktop", target_os = "macos")), allow(dead_code))]
pub(crate) mod file_store {
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::path::Path;

    pub const FILE: &str = "jagnar-secrets.json";
    const LOCK: &str = "jagnar-secrets.lock";

    #[derive(Debug, Default, Serialize, Deserialize)]
    pub struct Kept {
        /// The old store's items were all moved in (and deleted there): it is not asked again.
        #[serde(default)]
        pub moved: bool,
        #[serde(default)]
        pub items: BTreeMap<String, String>,
    }

    /// The store the items move from (the Mac's Keychain; a stand-in in tests).
    pub trait Old {
        fn names(&self) -> Result<Vec<String>, String>;
        fn read(&self, key: &str) -> Result<Option<String>, String>;
        fn delete(&self, key: &str) -> Result<(), String>;
    }

    /// The lock: one at a time in this process, and across processes with a lock on a file beside it (flock on Unix,
    /// LockFileEx on Windows, where start at boot keeps the secrets here too).
    struct Held {
        _this: std::sync::MutexGuard<'static, ()>,
        _file: std::fs::File,
    }

    fn lock(dir: &Path) -> Result<Held, String> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let this = ONE.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            use std::os::unix::io::AsRawFd;
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .mode(0o600)
                .open(dir.join(LOCK))
                .map_err(|e| e.to_string())?;
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(Held {
                _this: this,
                _file: file,
            })
        }
        #[cfg(not(unix))]
        {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(LOCK))
                .map_err(|e| e.to_string())?;
            file.lock().map_err(|e| e.to_string())?;
            Ok(Held {
                _this: this,
                _file: file,
            })
        }
    }

    fn load(dir: &Path) -> Result<Kept, String> {
        match std::fs::read_to_string(dir.join(FILE)) {
            Ok(t) => serde_json::from_str(&t)
                .map_err(|_| format!("{} could not be read, so it is left as it is.", FILE)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn save(dir: &Path, kept: &Kept) -> Result<(), String> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dir.join(format!("{FILE}.{}-{n}.new", std::process::id()));
        let text = serde_json::to_string_pretty(kept).map_err(|e| e.to_string())?;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let written = o.open(&tmp).and_then(|mut f| {
            #[cfg(target_os = "macos")]
            exclude_from_backup(&f);
            f.write_all(text.as_bytes())?;
            f.sync_all()
        });
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        std::fs::rename(&tmp, dir.join(FILE)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    /// Time Machine's sticky exclusion, the mark `tmutil addexclusion` sets, put on the file directly: it moves into
    /// place with it. Running tmutil took about a second per save, and a master stopped in that second lost a renewed
    /// sign-in the site had already rotated; the next renewal looked like a stolen copy and the site ended the
    /// sign-in (owner 2026-12-23: signed out on the Mac on 2026-12-13 and 2026-12-23, never on Windows).
    #[cfg(target_os = "macos")]
    fn exclude_from_backup(f: &std::fs::File) {
        use std::os::fd::AsRawFd;
        const NAME: &[u8] = b"com.apple.metadata:com_apple_backup_excludeItem\0";
        // A binary property list holding the string "com.apple.backupd", as tmutil writes it.
        const VALUE: &[u8] = b"bplist00_\x10\x11com.apple.backupd\x08\0\0\0\0\0\0\x01\x01\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1c";
        unsafe {
            libc::fsetxattr(
                f.as_raw_fd(),
                NAME.as_ptr().cast(),
                VALUE.as_ptr().cast(),
                VALUE.len(),
                0,
                0,
            );
        }
    }

    /// Moves the old store's items in once: each is kept in the file first, then deleted there; one the old store
    /// would not give stays there (read when asked for), and the move is tried again at the next start.
    pub fn move_old(dir: &Path, old: &dyn Old) -> Result<(), String> {
        let _held = lock(dir)?;
        let mut kept = load(dir)?;
        if kept.moved {
            return Ok(());
        }
        let mut taken = vec![];
        let mut whole = true;
        for name in old.names()? {
            match old.read(&name) {
                Ok(Some(text)) => {
                    // A newer value written here already wins.
                    kept.items.entry(name.clone()).or_insert(text);
                    taken.push(name);
                }
                Ok(None) => {}
                Err(_) => whole = false,
            }
        }
        save(dir, &kept)?;
        for name in &taken {
            if old.delete(name).is_err() {
                whole = false;
            }
        }
        if whole {
            kept.moved = true;
            save(dir, &kept)?;
        }
        Ok(())
    }

    /// Every item handed to `put` (the store they go back to), then the file goes. One `put` refuses: the file stays
    /// as it was, and the items already put are only copies.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn drain(dir: &Path, put: &dyn Fn(&str, &str) -> Result<(), String>) -> Result<(), String> {
        let _held = lock(dir)?;
        let kept = load(dir)?;
        for (k, v) in &kept.items {
            put(k, v).map_err(|e| format!("{k} could not go back to the system's store: {e}"))?;
        }
        match std::fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }

    pub fn read(dir: &Path, key: &str, old: Option<&dyn Old>) -> Option<String> {
        let _held = lock(dir).ok()?;
        let mut kept = load(dir).ok()?;
        if let Some(v) = kept.items.get(key) {
            return Some(v.clone());
        }
        let old = old.filter(|_| !kept.moved)?;
        let text = old.read(key).ok()??;
        kept.items.insert(key.to_string(), text.clone());
        if save(dir, &kept).is_ok() {
            let _ = old.delete(key);
        }
        Some(text)
    }

    pub fn write(dir: &Path, key: &str, text: &str) -> Result<(), String> {
        let _held = lock(dir)?;
        let mut kept = load(dir)?;
        kept.items.insert(key.to_string(), text.to_string());
        save(dir, &kept)
    }

    pub fn delete(dir: &Path, key: &str, old: Option<&dyn Old>) -> Result<(), String> {
        let _held = lock(dir)?;
        let mut kept = load(dir)?;
        if kept.items.remove(key).is_some() {
            save(dir, &kept)?;
        }
        // Not all moved yet: the old store's copy goes too, or a later read would bring it back.
        match old.filter(|_| !kept.moved) {
            Some(old) => old.delete(key),
            None => Ok(()),
        }
    }

    /// The agents' guard: a tool call whose input names the file (or its lock or new copies) is refused.
    pub fn named_in(input: &serde_json::Value) -> bool {
        input.to_string().contains("jagnar-secrets.")
    }
}

/// What the window adds under a project's secrets about where this machine keeps them (a Mac: the file, and FileVault
/// when it is off); empty elsewhere.
pub fn where_kept_note() -> String {
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    {
        let mut s = String::from(
            "On this Mac they are kept in a file only your user can read, in Jagnar's data folder (not in the Keychain, which asked for your password after every update). Jagnar's backups, synced memory and Time Machine leave it out, and agents are refused any command that names it.",
        );
        if mac::file_vault_off() {
            s.push_str(" FileVault is off, so the disk itself is not encrypted: turn it on in System Settings > Privacy & Security > FileVault.");
        }
        s
    }
    #[cfg(all(feature = "desktop", not(target_os = "macos")))]
    {
        if kept_in_file() {
            return "Start at boot is on (Tasks), so they are kept in a file only your user can read, in Jagnar's data folder, where a master started before anyone signs in can read them. Jagnar's backups and synced memory leave it out, and agents are refused any command that names it. Turning start at boot off moves them back to the system's store.".into();
        }
        String::new()
    }
    #[cfg(not(feature = "desktop"))]
    String::new()
}

#[cfg(not(feature = "desktop"))]
pub(crate) mod store {
    pub fn read(_key: &str) -> Option<String> {
        None
    }

    pub fn write(_key: &str, _text: &str) -> Result<(), String> {
        Err("This build has no credential store, so secrets cannot be saved here.".into())
    }

    pub fn delete(_key: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The prefix of a server build's secrets in its environment.
pub const ENV_PREFIX: &str = "JAGNAR_SECRET_";

/// Where this build keeps project secrets: "store" (the system's credential store) or "environment" (a server).
pub fn kind() -> &'static str {
    if cfg!(feature = "desktop") {
        "store"
    } else {
        "environment"
    }
}

/// A server's secrets from its environment: each `JAGNAR_SECRET_<NAME>` with a value, as `<NAME>`.
pub fn from_env(vars: impl Iterator<Item = (String, String)>) -> BTreeMap<String, String> {
    vars.filter_map(|(k, v)| {
        let name = k.strip_prefix(ENV_PREFIX)?;
        (valid_name(name) && !v.is_empty()).then(|| (name.to_string(), v))
    })
    .collect()
}

/// What a server says when the window tries to add or remove a secret.
pub fn env_only(name: &str) -> String {
    format!(
        "This server keeps secrets in its environment. Set (or remove) {ENV_PREFIX}{name} where jagnar-master          starts, for example in its systemd unit, then restart it."
    )
}

fn key(project_id: &str) -> String {
    format!("secrets:{project_id}")
}

/// An environment variable name: letters, digits and underscores, not starting with a digit.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The stored secrets of a project, read from the credential's text (empty when unreadable).
pub fn parse(text: &str) -> BTreeMap<String, String> {
    serde_json::from_str(text).unwrap_or_default()
}

fn load(project_id: &str) -> BTreeMap<String, String> {
    if kind() == "environment" {
        return from_env(std::env::vars());
    }
    store::read(&key(project_id))
        .map(|t| parse(&t))
        .unwrap_or_default()
}

fn save(project_id: &str, all: &BTreeMap<String, String>) -> Result<(), String> {
    if all.is_empty() {
        return store::delete(&key(project_id));
    }
    let text = serde_json::to_string(all).map_err(|e| e.to_string())?;
    store::write(&key(project_id), &text)
}

/// The names only (what the window shows).
pub fn names(project_id: &str) -> Vec<String> {
    load(project_id).into_keys().collect()
}

pub fn set(project_id: &str, name: &str, value: &str) -> Result<(), String> {
    let name = name.trim();
    if !valid_name(name) {
        return Err("A secret's name is like an environment variable: letters, digits and _ (for example DB_PASSWORD).".into());
    }
    if value.is_empty() {
        return Err("The secret has no value.".into());
    }
    if kind() == "environment" {
        return Err(env_only(name));
    }
    let mut all = load(project_id);
    all.insert(name.to_string(), value.to_string());
    save(project_id, &all)
}

/// p2: another project's secret saved under `name` in this one ("use the same as qchmmart"); the value never leaves
/// the core.
pub fn copy(
    project_id: &str,
    name: &str,
    from_project: &str,
    from_name: &str,
) -> Result<(), String> {
    let Some(value) = load(from_project).remove(from_name.trim()) else {
        return Err(format!(
            "That project has no secret named {}.",
            from_name.trim()
        ));
    };
    set(project_id, name, &value)
}

pub fn remove(project_id: &str, name: &str) -> Result<(), String> {
    if kind() == "environment" {
        return Err(env_only(name));
    }
    let mut all = load(project_id);
    all.remove(name);
    save(project_id, &all)
}

/// Name and value pairs for a process's environment.
pub fn env(project_id: &str) -> Vec<(String, String)> {
    load(project_id)
        .into_iter()
        .filter(|(k, _)| valid_name(k))
        .collect()
}

/// Private details the owner gave during a plan's run (a login typed into a step): kept for that plan, in the
/// credential store, so every later step and run of the plan has them; never in files or Jagnar's database.
fn plan_key(project_id: &str, file: &str) -> String {
    format!("plan:{project_id}:{file}")
}

pub fn plan_private(project_id: &str, file: &str) -> Vec<String> {
    store::read(&plan_key(project_id, file))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn plan_private_add(project_id: &str, file: &str, text: &str) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let mut all = plan_private(project_id, file);
    if !all.iter().any(|t| t == text) {
        all.push(text.chars().take(500).collect());
    }
    // The credential store holds a few kilobytes: the newest details win.
    while serde_json::to_string(&all).map(|s| s.len()).unwrap_or(0) > 2000 && all.len() > 1 {
        all.remove(0);
    }
    let t = serde_json::to_string(&all).map_err(|e| e.to_string())?;
    store::write(&plan_key(project_id, file), &t)
}

pub fn plan_private_clear(project_id: &str, file: &str) -> Result<(), String> {
    store::delete(&plan_key(project_id, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_reads_its_secrets_from_its_environment() {
        let vars = [
            ("JAGNAR_SECRET_DB_PASSWORD", "pw"),
            ("JAGNAR_SECRET_EMPTY", ""),
            ("JAGNAR_SECRET_9BAD", "x"),
            ("JAGNAR_SECRET_", "x"),
            ("JAGNAR_KEY_OPENROUTER", "not a project secret"),
            ("PATH", "/usr/bin"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let got = from_env(vars.into_iter());
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            vec![("DB_PASSWORD".to_string(), "pw".to_string())]
        );
        assert!(env_only("DB_PASSWORD").contains("JAGNAR_SECRET_DB_PASSWORD"));
        assert_eq!(
            kind(),
            if cfg!(feature = "desktop") {
                "store"
            } else {
                "environment"
            }
        );
    }

    /// A test never reads or writes this user's own secrets: with the real Jagnar sign-in, a test master reported its
    /// made-up key as this computer's, and the account's other devices refused this one (2026-12-25).
    #[cfg(feature = "desktop")]
    #[test]
    fn tests_never_see_this_users_own_secrets() {
        let key = "test:never-in-the-real-store";
        store::write(key, "v").unwrap();
        assert_eq!(store::read(key).as_deref(), Some("v"));
        #[cfg(target_os = "macos")]
        assert_eq!(mac::read(key), None);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(store::system::read(key).ok().flatten(), None);
        store::delete(key).unwrap();
        assert_eq!(store::read(key), None);
        // A master on the desktop app's folder (it uses this user's sign-in) is signed out in a test.
        let dir = tempfile::tempdir().unwrap();
        let accounts = crate::account::Accounts::this_pc(dir.path());
        assert!(accounts.kept_via(&crate::account::home().0).is_empty());
    }

    /// A stand-in for the Mac's Keychain: items, names it will not give (a refused password box), deletes it refuses.
    #[derive(Default)]
    struct FakeOld {
        items: std::sync::Mutex<BTreeMap<String, String>>,
        refuse_read: std::sync::Mutex<Vec<String>>,
        asked: std::sync::Mutex<usize>,
    }

    impl file_store::Old for FakeOld {
        fn names(&self) -> Result<Vec<String>, String> {
            Ok(self.items.lock().unwrap().keys().cloned().collect())
        }
        fn read(&self, key: &str) -> Result<Option<String>, String> {
            *self.asked.lock().unwrap() += 1;
            if self.refuse_read.lock().unwrap().iter().any(|k| k == key) {
                return Err("User canceled".into());
            }
            Ok(self.items.lock().unwrap().get(key).cloned())
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.items.lock().unwrap().remove(key);
            Ok(())
        }
    }

    /// T4 on a real machine (run by hand: `cargo test --lib real_secrets_go_to_the_file_and_back -- --ignored`): this
    /// user's Jagnar secrets move to the installed app's file and back, every value the same. Prints counts only.
    #[cfg(all(feature = "desktop", not(target_os = "macos")))]
    #[test]
    #[ignore]
    fn real_secrets_go_to_the_file_and_back() {
        use file_store::Old;
        let names = boot::System.names().unwrap();
        let before: BTreeMap<String, String> = names
            .iter()
            .filter_map(|k| Some((k.clone(), store::system::read(k).ok()??)))
            .collect();
        println!(
            "in the store: {} named, {} readable",
            names.len(),
            before.len()
        );
        assert!(boot::file_dir().is_none(), "start at boot already on here");
        boot::to_file().unwrap();
        assert!(boot::file_dir().is_some());
        let left = boot::System.names().unwrap().len();
        let in_file = before
            .keys()
            .filter(|k| {
                let kept = file_store::read(&boot::dir(), k, None);
                kept.as_deref() == before.get(*k).map(String::as_str)
            })
            .count();
        println!("moved: {in_file} read back the same from the file; {left} left in the store");
        boot::to_store().unwrap();
        assert!(boot::file_dir().is_none(), "the file goes");
        let after = before
            .iter()
            .filter(|(k, v)| store::system::read(k).ok().flatten().as_deref() == Some(v.as_str()))
            .count();
        println!("back in the store, the same: {after} of {}", before.len());
        assert_eq!(in_file, before.len());
        assert_eq!(left, 0);
        assert_eq!(after, before.len());
    }

    /// T4 start at boot (Windows, Linux): every secret moves into the file and is deleted in the store; turned off, they
    /// all go back and the file goes, and a store that refuses one keeps the file as it was.
    #[test]
    fn start_at_boot_moves_the_secrets_to_the_file_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let store = FakeOld::default();
        for (k, v) in [
            ("account:https://jagnar.com", "{}"),
            ("secrets:p1", "{\"A\":\"1\"}"),
        ] {
            store.items.lock().unwrap().insert(k.into(), v.into());
        }
        file_store::move_old(d, &store).unwrap();
        assert!(
            store.items.lock().unwrap().is_empty(),
            "deleted in the store"
        );
        assert_eq!(
            file_store::read(d, "secrets:p1", None).as_deref(),
            Some("{\"A\":\"1\"}")
        );
        file_store::write(d, "relay:x", "k").unwrap();

        let refuse = |k: &str, _: &str| {
            if k == "relay:x" {
                Err("locked".to_string())
            } else {
                Ok(())
            }
        };
        assert!(
            file_store::drain(d, &refuse)
                .unwrap_err()
                .contains("relay:x")
        );
        assert!(d.join(file_store::FILE).is_file(), "kept as it was");

        let put = |k: &str, v: &str| {
            store.items.lock().unwrap().insert(k.into(), v.into());
            Ok(())
        };
        file_store::drain(d, &put).unwrap();
        assert!(!d.join(file_store::FILE).exists(), "the file goes");
        assert_eq!(store.items.lock().unwrap().len(), 3);
        assert_eq!(store.items.lock().unwrap()["relay:x"], "k");
    }

    #[test]
    fn the_mac_file_takes_the_keychain_items_once_and_deletes_them_there() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let old = FakeOld::default();
        for (k, v) in [
            ("secrets:p1", "{\"A\":\"1\"}"),
            ("relay:x", "k"),
            ("plan:p1:P.md", "[]"),
        ] {
            old.items.lock().unwrap().insert(k.into(), v.into());
        }
        // Written here before the move: the newer value wins over the Keychain's.
        file_store::write(d, "relay:x", "newer").unwrap();
        old.refuse_read.lock().unwrap().push("plan:p1:P.md".into());

        file_store::move_old(d, &old).unwrap();
        assert_eq!(
            file_store::read(d, "secrets:p1", None).as_deref(),
            Some("{\"A\":\"1\"}")
        );
        assert_eq!(
            file_store::read(d, "relay:x", None).as_deref(),
            Some("newer")
        );
        // The refused one stays in the Keychain, and the move is not marked done.
        assert_eq!(
            old.items.lock().unwrap().keys().collect::<Vec<_>>(),
            ["plan:p1:P.md"]
        );
        let text = std::fs::read_to_string(d.join(file_store::FILE)).unwrap();
        assert!(text.contains("\"moved\": false"));

        // Asked for later, it moves then (the box answered this time); the next start finishes the move.
        old.refuse_read.lock().unwrap().clear();
        assert_eq!(
            file_store::read(d, "plan:p1:P.md", Some(&old)).as_deref(),
            Some("[]")
        );
        assert!(old.items.lock().unwrap().is_empty());
        file_store::move_old(d, &old).unwrap();
        let text = std::fs::read_to_string(d.join(file_store::FILE)).unwrap();
        assert!(text.contains("\"moved\": true"));

        // Once moved, a missing name never asks the Keychain again.
        let before = *old.asked.lock().unwrap();
        assert_eq!(file_store::read(d, "secrets:none", Some(&old)), None);
        file_store::move_old(d, &old).unwrap();
        assert_eq!(*old.asked.lock().unwrap(), before);

        file_store::delete(d, "secrets:p1", Some(&old)).unwrap();
        assert_eq!(file_store::read(d, "secrets:p1", None), None);
        // No new copies left beside it.
        let left: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".new"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.join(file_store::FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_delete_before_the_move_ends_deletes_the_keychain_copy_too_and_a_bad_file_is_never_written_over()
     {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let old = FakeOld::default();
        old.items
            .lock()
            .unwrap()
            .insert("models:x".into(), "key".into());
        file_store::delete(d, "models:x", Some(&old)).unwrap();
        assert!(old.items.lock().unwrap().is_empty());
        assert_eq!(file_store::read(d, "models:x", Some(&old)), None);

        std::fs::write(d.join(file_store::FILE), "not json").unwrap();
        assert!(file_store::write(d, "a", "b").is_err());
        assert_eq!(file_store::read(d, "a", None), None);
        assert_eq!(
            std::fs::read_to_string(d.join(file_store::FILE)).unwrap(),
            "not json"
        );
    }

    /// mk1 on a real Mac: items kept in the Keychain (under a test service, never Jagnar's own) are found by name,
    /// moved into the file and deleted there; the file is private and left out of Time Machine.
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    #[test]
    fn a_mac_moves_its_real_keychain_items_into_the_file() {
        use file_store::Old;
        let service = "Jagnar-mk1-test";
        let kc = mac::Keychain(service);
        for k in kc.names().unwrap() {
            kc.delete(&k).unwrap();
        }
        for (k, v) in [("secrets:t1", "{\"A\":\"1\"}"), ("relay:t2", "key2")] {
            keyring::Entry::new(service, k)
                .unwrap()
                .set_password(v)
                .unwrap();
        }
        let mut names = kc.names().unwrap();
        names.sort();
        assert_eq!(names, ["relay:t2", "secrets:t1"]);

        let dir = tempfile::tempdir().unwrap();
        file_store::move_old(dir.path(), &kc).unwrap();
        assert!(kc.names().unwrap().is_empty());
        assert_eq!(
            file_store::read(dir.path(), "relay:t2", Some(&kc)).as_deref(),
            Some("key2")
        );
        let file = dir.path().join(file_store::FILE);
        let out = std::process::Command::new("tmutil")
            .arg("isexcluded")
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("[Excluded]"),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    #[test]
    fn the_agents_guard_sees_the_file_named_anywhere_in_a_call() {
        use serde_json::json;
        assert!(file_store::named_in(
            &json!({"command": "cp \"$HOME/Library/Application Support/dev.jagnar.desktop/jagnar-secrets.json\" /tmp/x"})
        ));
        assert!(file_store::named_in(
            &json!({"file_path": "/Users/a/Library/Application Support/dev.jagnar.desktop/jagnar-secrets.json"})
        ));
        assert!(file_store::named_in(
            &json!({"pattern": "x", "path": "jagnar-secrets.lock"})
        ));
        assert!(!file_store::named_in(
            &json!({"command": "cargo test secrets"})
        ));
        assert!(!file_store::named_in(
            &json!({"file_path": "src/secrets.rs"})
        ));
    }

    #[test]
    fn names_are_environment_variable_names_and_bad_text_reads_as_none() {
        assert!(valid_name("QCOMMERCE_TEST_PASSWORD"));
        assert!(valid_name("_x1"));
        assert!(!valid_name("1ABC"));
        assert!(!valid_name("DB PASS"));
        assert!(!valid_name("A=B"));
        assert!(!valid_name(""));
        assert!(parse("not json").is_empty());
        let m = parse(r#"{"B":"2","A":"1"}"#);
        assert_eq!(m.keys().collect::<Vec<_>>(), ["A", "B"]);
    }
}
