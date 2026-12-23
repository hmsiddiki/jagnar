//! PLAN-ACCOUNT-DEVICES 2: each device's own key pair. A signing key (Ed25519) approves new devices of the account
//! and proves who is talking; a sealing key (X25519) opens sealed links between two devices of one account. Both are
//! made once per device. The private halves stay in the system's credential store (a Mac: its user-only secrets file;
//! a server build: `device-key.json` in its data folder, readable by its user only) and never leave this module: only
//! the public halves, signatures and derived link keys come out.
//!
//! A copy of the data folder does not copy the device: the kept key names the computer it was made on (a hash of the
//! system's own machine id: the Mac's platform UUID, Linux's machine-id, Windows' MachineGuid), and a key read on
//! another computer is replaced by a new one, so the copy becomes a new device that must be approved on its own.

use crate::relay::{b64, random_bytes, unb64};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(not(phone_core))]
use std::sync::{Arc, Mutex};
use x25519_dalek::{PublicKey, StaticSecret};

/// The credential store item (and the server build's file entry) holding the key pair.
pub const STORE_KEY: &str = "device-key";
/// The server build's key file in its data folder.
pub const FILE: &str = "device-key.json";
/// The lock file in the data folder that the processes making this device's key take in turn.
#[cfg(not(phone_core))]
const LOCK_FILE: &str = "device-key.lock";

/// What is kept: both private halves and the computer they belong to.
#[derive(Serialize, Deserialize)]
struct Kept {
    v: u32,
    sign: String,
    seal: String,
    /// sha256 of the system's machine id, hex ("" when the system gives none).
    computer: String,
}

/// A device's public halves, as the site and the other devices know them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePublic {
    /// Ed25519 public key, base64.
    pub sign_key: String,
    /// X25519 public key, base64.
    pub seal_key: String,
}

/// This device's key pair. The private halves have no getter, and Debug shows only the public ones.
pub struct DeviceKeys {
    sign: SigningKey,
    seal: StaticSecret,
}

impl std::fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceKeys")
            .field("public", &self.public())
            .finish()
    }
}

impl DeviceKeys {
    fn new() -> Result<Self, String> {
        Ok(Self {
            sign: SigningKey::from_bytes(&random_bytes::<32>()?),
            seal: StaticSecret::from(random_bytes::<32>()?),
        })
    }

    pub fn public(&self) -> DevicePublic {
        DevicePublic {
            sign_key: b64(self.sign.verifying_key().as_bytes()),
            seal_key: b64(PublicKey::from(&self.seal).as_bytes()),
        }
    }

    /// Signs a message with this device's signing key (an approval, a hello).
    pub fn sign(&self, message: &[u8]) -> String {
        b64(&self.sign.sign(message).to_bytes())
    }

    /// A fresh pair for another module's tests.
    #[cfg(test)]
    pub fn for_test() -> Self {
        Self::new().expect("test key")
    }

    /// Tests: this pair's signing key with `other`'s sealing key (a device that got hold of another's sealing key
    /// but not its signing key).
    #[cfg(test)]
    pub fn with_seal_of(&self, other: &DeviceKeys) -> Self {
        Self {
            sign: self.sign.clone(),
            seal: other.seal.clone(),
        }
    }

    /// The key a link between this device and `peer` (its sealing key, base64) is sealed with, for one purpose
    /// (`context`). Both sides get the same key: the two public keys go in sorted.
    pub fn link_key(&self, peer: &str, context: &[u8]) -> Result<[u8; 32], String> {
        let theirs: [u8; 32] = unb64(peer)?
            .try_into()
            .map_err(|_| "That is not a sealing key.".to_string())?;
        let theirs = PublicKey::from(theirs);
        let shared = self.seal.diffie_hellman(&theirs);
        if !shared.was_contributory() {
            return Err("That sealing key cannot be used.".into());
        }
        let mine = PublicKey::from(&self.seal);
        let (a, b) = if mine.as_bytes() <= theirs.as_bytes() {
            (mine.as_bytes(), theirs.as_bytes())
        } else {
            (theirs.as_bytes(), mine.as_bytes())
        };
        let info = [context, a, b].concat();
        let mut out = [0u8; 32];
        Hkdf::<Sha256>::new(Some(b"jagnar device link"), shared.as_bytes())
            .expand(&info, &mut out)
            .map_err(|_| "The link key could not be made.".to_string())?;
        Ok(out)
    }

    fn kept(&self, computer: &str) -> Kept {
        Kept {
            v: 1,
            sign: b64(&self.sign.to_bytes()),
            seal: b64(self.seal.as_bytes()),
            computer: computer.to_string(),
        }
    }

    fn from_kept(k: &Kept) -> Option<Self> {
        let sign: [u8; 32] = unb64(&k.sign).ok()?.try_into().ok()?;
        let seal: [u8; 32] = unb64(&k.seal).ok()?.try_into().ok()?;
        Some(Self {
            sign: SigningKey::from_bytes(&sign),
            seal: StaticSecret::from(seal),
        })
    }
}

/// Whether `signature` (base64) is `sign_key`'s (base64) signature of `message`.
pub fn verify(sign_key: &str, message: &[u8], signature: &str) -> bool {
    let key = unb64(sign_key)
        .ok()
        .and_then(|k| <[u8; 32]>::try_from(k).ok())
        .and_then(|k| VerifyingKey::from_bytes(&k).ok());
    let sig = unb64(signature)
        .ok()
        .and_then(|s| <[u8; 64]>::try_from(s).ok())
        .map(|s| Signature::from_bytes(&s));
    match (key, sig) {
        (Some(k), Some(s)) => k.verify_strict(message, &s).is_ok(),
        _ => false,
    }
}

/// Where the key pair is kept (the credential store, a key file, or a test's memory).
pub trait Keep {
    fn read(&self) -> Option<String>;
    fn write(&self, text: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// The hash a kept key names its computer by ("" when the system gives no machine id).
pub fn computer_tag(machine_id: &str) -> String {
    let id = machine_id.trim();
    if id.is_empty() {
        return String::new();
    }
    Sha256::digest(format!("jagnar device computer:{id}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `load_or_make` under a lock on the file `lock` (made when missing), held across processes: the window and the
/// master start together after an update, and without it both could find no key, both make one, and the one that read
/// its own back before the other wrote kept using a pair the store no longer had (the Mac on 2026-12-23: approved under
/// one key, back with another after a restart). No lock to be had (a folder that cannot be written): unlocked as before.
pub fn load_or_make_locked(
    lock: &std::path::Path,
    keep: &dyn Keep,
    computer: &str,
) -> Result<DeviceKeys, String> {
    if let Some(dir) = lock.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
        .ok()
        .filter(|f| f.lock().is_ok());
    let out = load_or_make(keep, computer);
    drop(file);
    out
}

/// The device's keys from `keep`, made and kept the first time, and made again when the kept ones belong to another
/// computer (a copied data folder) or are damaged. After a write the kept ones are read back; two processes making keys
/// at the same moment agree only under `load_or_make_locked`.
pub fn load_or_make(keep: &dyn Keep, computer: &str) -> Result<DeviceKeys, String> {
    let read = |text: Option<String>| {
        text.and_then(|t| serde_json::from_str::<Kept>(&t).ok())
            .filter(|k| k.computer == computer)
            .and_then(|k| DeviceKeys::from_kept(&k))
    };
    if let Some(k) = read(keep.read()) {
        return Ok(k);
    }
    let made = DeviceKeys::new()?;
    let text = serde_json::to_string(&made.kept(computer)).map_err(|e| e.to_string())?;
    keep.write(&text)
        .map_err(|e| format!("This device's key could not be kept: {e}"))?;
    Ok(read(keep.read()).unwrap_or(made))
}

/// The system's own id for this computer (not in Jagnar's data folder, so a copy of that folder does not carry it).
/// The phone's core (phone_core) keeps its key in the phone's keystore instead, which no copy carries.
#[cfg(not(phone_core))]
pub fn system_machine_id() -> String {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(read_system_machine_id).clone()
}

#[cfg(all(target_os = "macos", not(phone_core)))]
fn read_system_machine_id() -> String {
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    out.lines()
        .find(|l| l.contains("\"IOPlatformUUID\""))
        .and_then(|l| l.rsplit('"').nth(1))
        .unwrap_or("")
        .to_string()
}

#[cfg(all(unix, not(target_os = "macos"), not(phone_core)))]
fn read_system_machine_id() -> String {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.trim().to_string())
        .find(|t| !t.is_empty())
        .unwrap_or_default()
}

#[cfg(all(windows, not(phone_core)))]
fn read_system_machine_id() -> String {
    let mut cmd = std::process::Command::new("reg");
    cmd.args([
        "query",
        r"HKLM\SOFTWARE\Microsoft\Cryptography",
        "/v",
        "MachineGuid",
    ]);
    crate::agent::no_window(&mut cmd);
    let out = cmd
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    out.lines()
        .find(|l| l.contains("MachineGuid"))
        .and_then(|l| l.split_whitespace().last())
        .unwrap_or("")
        .to_string()
}

/// The credential store (desktop) or the data folder's key file (server build).
#[cfg(not(phone_core))]
struct SystemKeep;

#[cfg(not(phone_core))]
impl Keep for SystemKeep {
    fn read(&self) -> Option<String> {
        #[cfg(feature = "desktop")]
        {
            crate::secrets::store::read(STORE_KEY)
        }
        #[cfg(not(feature = "desktop"))]
        {
            crate::pairing_keys::read_file(&file()).remove(STORE_KEY)
        }
    }

    fn write(&self, text: &str) -> Result<(), String> {
        #[cfg(feature = "desktop")]
        {
            crate::secrets::store::write(STORE_KEY, text)
        }
        #[cfg(not(feature = "desktop"))]
        {
            let mut all = crate::pairing_keys::read_file(&file());
            all.insert(STORE_KEY.into(), text.into());
            crate::pairing_keys::write_file(&file(), &all)
        }
    }

    fn delete(&self) -> Result<(), String> {
        #[cfg(feature = "desktop")]
        {
            crate::secrets::store::delete(STORE_KEY)
        }
        #[cfg(not(feature = "desktop"))]
        {
            let _ = std::fs::remove_file(file());
            Ok(())
        }
    }
}

#[cfg(not(any(feature = "desktop", phone_core)))]
fn file() -> std::path::PathBuf {
    crate::paths::data_dir().join(FILE)
}

#[cfg(not(phone_core))]
static THIS: Mutex<Option<Arc<DeviceKeys>>> = Mutex::new(None);

/// This device's keys (made the first time). Tests never touch the real store: they get a pair of their own.
#[cfg(not(phone_core))]
pub fn this_device() -> Result<Arc<DeviceKeys>, String> {
    let mut held = THIS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = held.as_ref() {
        return Ok(k.clone());
    }
    let keys = Arc::new(if cfg!(test) {
        DeviceKeys::new()?
    } else {
        load_or_make_locked(
            &crate::paths::data_dir().join(LOCK_FILE),
            &SystemKeep,
            &computer_tag(&system_machine_id()),
        )?
    });
    *held = Some(keys.clone());
    Ok(keys)
}

/// This device's public halves, None when no key could be had (the store refused): the device then reports without
/// a key and cannot be approved until it has one.
#[cfg(not(phone_core))]
pub fn this_public() -> Option<DevicePublic> {
    this_device().ok().map(|k| k.public())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Memory(RefCell<Option<String>>);

    impl Keep for Memory {
        fn read(&self) -> Option<String> {
            self.0.borrow().clone()
        }
        fn write(&self, text: &str) -> Result<(), String> {
            *self.0.borrow_mut() = Some(text.to_string());
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.0.borrow_mut() = None;
            Ok(())
        }
    }

    /// A store shared by several makers, slow to read so that their reads and writes interleave.
    struct Shared(std::sync::Mutex<Option<String>>);

    impl Keep for Shared {
        fn read(&self) -> Option<String> {
            let v = self.0.lock().unwrap().clone();
            std::thread::sleep(std::time::Duration::from_millis(20));
            v
        }
        fn write(&self, text: &str) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(text.to_string());
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    #[test]
    fn makers_starting_together_under_the_lock_all_get_the_kept_pair() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("device-key.lock");
        let keep = std::sync::Arc::new(Shared(std::sync::Mutex::new(None)));
        let here = computer_tag("mac-uuid-1");
        let got: Vec<DevicePublic> = (0..6)
            .map(|_| {
                let (lock, keep, here) = (lock.clone(), keep.clone(), here.clone());
                std::thread::spawn(move || {
                    load_or_make_locked(&lock, keep.as_ref(), &here)
                        .unwrap()
                        .public()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect();
        // Each maker, and a later start, uses the one pair the store keeps.
        let kept = load_or_make(keep.as_ref(), &here).unwrap().public();
        assert!(got.iter().all(|p| *p == kept), "{got:?} vs {kept:?}");
    }

    #[test]
    fn a_key_is_made_once_and_survives_a_restart() {
        let keep = Memory::default();
        let here = computer_tag("mac-uuid-1");
        let a = load_or_make(&keep, &here).unwrap();
        // Read again (a restart): the same pair.
        let b = load_or_make(&keep, &here).unwrap();
        assert_eq!(a.public(), b.public());
        assert_ne!(a.public().sign_key, a.public().seal_key);
    }

    #[test]
    fn a_copied_data_folder_does_not_copy_the_device() {
        let keep = Memory::default();
        let a = load_or_make(&keep, &computer_tag("computer-a")).unwrap();
        // The same kept item read on another computer: a new pair, kept in place of the copy.
        let b = load_or_make(&keep, &computer_tag("computer-b")).unwrap();
        assert_ne!(a.public(), b.public());
        assert_eq!(
            load_or_make(&keep, &computer_tag("computer-b"))
                .unwrap()
                .public(),
            b.public()
        );
        // A damaged item: a new pair too.
        keep.write("{not json").unwrap();
        assert_ne!(
            load_or_make(&keep, &computer_tag("computer-b"))
                .unwrap()
                .public(),
            b.public()
        );
        assert_eq!(computer_tag("  "), "");
        assert_ne!(computer_tag("x"), computer_tag("y"));
    }

    #[test]
    fn the_private_halves_never_come_out() {
        let keep = Memory::default();
        let k = load_or_make(&keep, "").unwrap();
        let kept: serde_json::Value = serde_json::from_str(&keep.read().unwrap()).unwrap();
        let (sign, seal) = (
            kept["sign"].as_str().unwrap().to_string(),
            kept["seal"].as_str().unwrap().to_string(),
        );
        let shown = format!(
            "{:?} {} {}",
            k,
            serde_json::to_string(&k.public()).unwrap(),
            k.sign(b"x")
        );
        assert!(!shown.contains(&sign) && !shown.contains(&seal), "{shown}");
        // The machine id itself is not kept, only its hash.
        let k2 = Memory::default();
        load_or_make(&k2, &computer_tag("IOPlatformUUID-raw")).unwrap();
        assert!(!k2.read().unwrap().contains("IOPlatformUUID-raw"));
    }

    #[test]
    fn signatures_check_and_link_keys_match_on_both_sides() {
        let (a, b) = (DeviceKeys::new().unwrap(), DeviceKeys::new().unwrap());
        let sig = a.sign(b"approve zorin");
        assert!(verify(&a.public().sign_key, b"approve zorin", &sig));
        assert!(!verify(&a.public().sign_key, b"approve another", &sig));
        assert!(!verify(&b.public().sign_key, b"approve zorin", &sig));
        assert!(!verify("junk", b"approve zorin", &sig));
        assert!(!verify(&a.public().sign_key, b"approve zorin", "junk"));
        let ab = a.link_key(&b.public().seal_key, b"link").unwrap();
        let ba = b.link_key(&a.public().seal_key, b"link").unwrap();
        assert_eq!(ab, ba);
        assert_ne!(ab, a.link_key(&b.public().seal_key, b"other").unwrap());
        let c = DeviceKeys::new().unwrap();
        assert_ne!(ab, c.link_key(&b.public().seal_key, b"link").unwrap());
        // A low-order (all zero) key gives no link.
        assert!(a.link_key(&b64(&[0u8; 32]), b"link").is_err());
        assert!(a.link_key("short", b"link").is_err());
    }

    #[test]
    #[cfg(not(phone_core))]
    fn this_computer_has_a_system_id() {
        // Every system Jagnar runs on gives one; the tag never shows the id itself.
        let id = system_machine_id();
        assert!(!id.is_empty());
        assert!(!computer_tag(&id).contains(&id));
    }
}
