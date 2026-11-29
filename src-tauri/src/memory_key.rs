//! The account's memory key (O1-M): what seals the synced memory (About me, Tools and models) that the Qanuvi account
//! keeps, so the site keeps bytes it cannot open. Nothing to type: the first device makes the key, a new device gets it
//! from one that has it after a Yes there, or from the recovery code.
//!
//! - Files are sealed with XChaCha20-Poly1305 under the key: "QXK1", the key id (8 bytes), the nonce, the sealed text.
//!   The key id is public (the site refuses a file sealed with another key, so a device with an old key finds out).
//! - Hand-over: the new device makes an X25519 key pair and sends the public half. A device with the key makes a pair
//!   of its own for this answer, derives a key from the two (HKDF-SHA256) and seals the memory key with it; only the
//!   new device can open it. Both show a code made from the public half, so the owner can see they are the same.
//! - The key is kept like the other secrets of the machine: the desktop's credential store, or on a server a file in
//!   its data folder readable by its user only.

use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The first bytes of a memory file sealed with the account's key.
pub const MAGIC: &[u8; 4] = b"QXK1";
const ID: usize = 8;
const NONCE: usize = 24;
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}

/// The account's memory key.
#[derive(Clone, PartialEq, Eq)]
pub struct MemKey([u8; 32]);

impl std::fmt::Debug for MemKey {
    // Never the key itself in a log or a test failure.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MemKey({})", self.id())
    }
}

impl MemKey {
    pub fn new() -> Result<Self, String> {
        Ok(Self(random::<32>()?))
    }

    fn id_bytes(&self) -> [u8; ID] {
        let h = Sha256::new()
            .chain_update(b"qanuvi memory key id")
            .chain_update(self.0)
            .finalize();
        let mut id = [0u8; ID];
        id.copy_from_slice(&h[..ID]);
        id
    }

    /// The key's public id: 16 hex characters.
    pub fn id(&self) -> String {
        hex(&self.id_bytes())
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&self.0.into())
    }

    /// Seals a memory file: MAGIC, key id, nonce, sealed text (the first two are checked as part of it).
    pub fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        let nonce = random::<NONCE>()?;
        let mut head = Vec::with_capacity(4 + ID);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&self.id_bytes());
        let sealed = self
            .cipher()
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: &head,
                },
            )
            .map_err(|_| "Encryption failed.".to_string())?;
        let mut out = head;
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Opens a memory file; one sealed with another key, or changed, fails.
    pub fn open(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        if data.len() < 4 + ID + NONCE + 16 || &data[..4] != MAGIC {
            return Err("Not a Qanuvi memory file.".into());
        }
        if data[4..4 + ID] != self.id_bytes() {
            return Err("This memory file was sealed with another memory key.".into());
        }
        let mut nonce = [0u8; NONCE];
        nonce.copy_from_slice(&data[4 + ID..4 + ID + NONCE]);
        self.cipher()
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &data[4 + ID + NONCE..],
                    aad: &data[..4 + ID],
                },
            )
            .map_err(|_| "The memory file was changed and cannot be opened.".into())
    }

    /// The recovery code: the key in 52 letters and digits plus 4 to check them, in groups of four.
    pub fn recovery_code(&self) -> String {
        let mut text = base32(&self.0);
        text.push_str(&base32(&Sha256::digest(self.0))[..4]);
        text.as_bytes()
            .chunks(4)
            .map(|c| String::from_utf8_lossy(c).to_string())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// The key from a recovery code (spaces, dashes and case do not matter; O reads as 0, I and L as 1).
    pub fn from_recovery_code(code: &str) -> Result<Self, String> {
        let wrong = || "That is not a recovery code (check it letter by letter).".to_string();
        let text: String = code
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            })
            .collect();
        if text.len() != 56 {
            return Err(wrong());
        }
        let bytes = unbase32(&text[..52]).ok_or_else(wrong)?;
        let key: [u8; 32] = bytes
            .get(..32)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(wrong)?;
        if base32(&Sha256::digest(key))[..4] != text[52..] {
            return Err(wrong());
        }
        Ok(Self(key))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Crockford's letters: no I, L, O or U, so the code is read back without mistakes.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn unbase32(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = ALPHABET.iter().position(|&a| a == c)? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

// Hand-over -----------------------------------------------------------------------------------------------------------

/// A new device's request: its secret half (kept on it until the answer comes) and the public half (sent).
pub struct Request {
    pub secret: String,
    pub public: String,
}

pub fn new_request() -> Result<Request, String> {
    let secret = x25519_dalek::StaticSecret::from(random::<32>()?);
    let public = x25519_dalek::PublicKey::from(&secret);
    Ok(Request {
        secret: B64.encode(secret.to_bytes()),
        public: B64.encode(public.as_bytes()),
    })
}

fn bytes32(b64: &str, what: &str) -> Result<[u8; 32], String> {
    B64.decode(b64.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| format!("That is not a {what}."))
}

/// The code both devices show for a request (6 digits from its public half), "482 193".
pub fn match_code(public: &str) -> String {
    let h = Sha256::new()
        .chain_update(b"qanuvi memory key code")
        .chain_update(public.trim().as_bytes())
        .finalize();
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

fn hand_over_key(
    shared: &[u8],
    sender: &[u8; 32],
    receiver: &[u8; 32],
) -> Result<[u8; 32], String> {
    let mut info = b"memory key hand-over".to_vec();
    info.extend_from_slice(sender);
    info.extend_from_slice(receiver);
    let mut k = [0u8; 32];
    Hkdf::<Sha256>::new(Some(b"qanuvi memory key"), shared)
        .expand(&info, &mut k)
        .map_err(|e| e.to_string())?;
    Ok(k)
}

/// The key sealed for the device that sent `public`: this answer's public half, nonce, sealed key (base64).
pub fn seal_for(key: &MemKey, public: &str) -> Result<String, String> {
    let receiver = bytes32(public, "public key")?;
    let mine = x25519_dalek::StaticSecret::from(random::<32>()?);
    let sender = *x25519_dalek::PublicKey::from(&mine).as_bytes();
    let shared = mine.diffie_hellman(&x25519_dalek::PublicKey::from(receiver));
    let k = hand_over_key(shared.as_bytes(), &sender, &receiver)?;
    let nonce = random::<NONCE>()?;
    let sealed = XChaCha20Poly1305::new(&k.into())
        .encrypt(&XNonce::from(nonce), key.0.as_slice())
        .map_err(|_| "Encryption failed.".to_string())?;
    let mut out = sender.to_vec();
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(B64.encode(out))
}

/// Opens an answer with the request's secret half.
pub fn open_answer(secret: &str, sealed: &str) -> Result<MemKey, String> {
    let wrong = || "The key from the other device could not be opened.".to_string();
    let mine = x25519_dalek::StaticSecret::from(bytes32(secret, "request")?);
    let receiver = *x25519_dalek::PublicKey::from(&mine).as_bytes();
    let data = B64.decode(sealed.trim()).map_err(|_| wrong())?;
    if data.len() != 32 + NONCE + 32 + 16 {
        return Err(wrong());
    }
    let sender: [u8; 32] = data[..32].try_into().map_err(|_| wrong())?;
    let shared = mine.diffie_hellman(&x25519_dalek::PublicKey::from(sender));
    let k = hand_over_key(shared.as_bytes(), &sender, &receiver)?;
    let mut nonce = [0u8; NONCE];
    nonce.copy_from_slice(&data[32..32 + NONCE]);
    let key = XChaCha20Poly1305::new(&k.into())
        .decrypt(&XNonce::from(nonce), &data[32 + NONCE..])
        .map_err(|_| wrong())?;
    Ok(MemKey(key.try_into().map_err(|_| wrong())?))
}

// Where it is kept ----------------------------------------------------------------------------------------------------

/// Where a machine keeps its memory key and an open request's secret half.
#[derive(Debug, Clone)]
pub enum KeyStore {
    /// A file in the data folder, readable by its user only (a server; tests).
    File(PathBuf),
    /// The desktop's credential store, under this name.
    Cred(String),
}

impl KeyStore {
    /// This machine's: This PC and each master on a desktop have their own entry; a server keeps a file.
    pub fn here(dir: &Path, machine_id: &str, this_pc: bool) -> Self {
        if cfg!(feature = "desktop") {
            KeyStore::Cred(if this_pc {
                "account-memory-key".into()
            } else {
                format!("account-memory-key:{machine_id}")
            })
        } else {
            KeyStore::File(dir.join("memory-key.json"))
        }
    }

    fn read(&self) -> BTreeMap<String, String> {
        match self {
            KeyStore::File(f) => crate::pairing_keys::read_file(f),
            KeyStore::Cred(name) => crate::secrets::store::read(name)
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default(),
        }
    }

    fn write(&self, all: &BTreeMap<String, String>) -> Result<(), String> {
        match self {
            KeyStore::File(f) if all.is_empty() => match std::fs::remove_file(f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
            KeyStore::File(f) => crate::pairing_keys::write_file(f, all),
            KeyStore::Cred(name) if all.is_empty() => crate::secrets::store::delete(name),
            KeyStore::Cred(name) => {
                let text = serde_json::to_string(all).map_err(|e| e.to_string())?;
                crate::secrets::store::write(name, &text)
            }
        }
        .map_err(|e| format!("The memory key could not be kept: {e}"))
    }

    fn set(&self, field: &str, value: Option<String>) -> Result<(), String> {
        let mut all = self.read();
        match value {
            Some(v) => all.insert(field.into(), v),
            None => all.remove(field),
        };
        self.write(&all)
    }

    pub fn key(&self) -> Option<MemKey> {
        let b = unhex(self.read().get("key")?)?;
        Some(MemKey(b.try_into().ok()?))
    }

    pub fn set_key(&self, key: Option<&MemKey>) -> Result<(), String> {
        self.set("key", key.map(|k| hex(&k.0)))
    }

    /// The secret half of this machine's open request.
    pub fn asking(&self) -> Option<String> {
        self.read().get("asking").cloned()
    }

    pub fn set_asking(&self, secret: Option<String>) -> Result<(), String> {
        self.set("asking", secret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_open_only_with_their_key_and_unchanged() {
        let k = MemKey::new().unwrap();
        let other = MemKey::new().unwrap();
        let f = k.seal(b"About me").unwrap();
        assert_eq!(&f[..4], MAGIC);
        assert_eq!(
            hex(&f[4..12]),
            k.id(),
            "the key id is in the file, for the site"
        );
        assert_eq!(k.open(&f).unwrap(), b"About me");
        assert!(other.open(&f).unwrap_err().contains("another memory key"));
        let mut changed = f.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(k.open(&changed).is_err());
        let mut id_changed = f.clone();
        id_changed[4] ^= 1;
        assert!(k.open(&id_changed).is_err());
        assert_ne!(k.seal(b"About me").unwrap(), f, "a new nonce each time");
        assert_eq!(k.id().len(), 16);
        assert!(
            !format!("{k:?}").contains(&hex(&k.0)),
            "the key never shows in Debug"
        );
    }

    #[test]
    fn the_recovery_code_gives_the_key_back_and_catches_mistakes() {
        let k = MemKey::new().unwrap();
        let code = k.recovery_code();
        assert_eq!(code.len(), 56 + 13, "{code}");
        assert_eq!(MemKey::from_recovery_code(&code).unwrap(), k);
        let typed = code.to_lowercase().replace('-', " ").replace('0', "o");
        assert_eq!(
            MemKey::from_recovery_code(&typed).unwrap(),
            k,
            "case, spaces, O for 0"
        );
        let mut wrong: Vec<char> = code.chars().collect();
        wrong[5] = if wrong[5] == 'A' { 'B' } else { 'A' };
        assert!(MemKey::from_recovery_code(&wrong.into_iter().collect::<String>()).is_err());
        assert!(MemKey::from_recovery_code("ABCD").is_err());
    }

    #[test]
    fn the_key_goes_to_the_asking_device_only() {
        let k = MemKey::new().unwrap();
        let ask = new_request().unwrap();
        let sealed = seal_for(&k, &ask.public).unwrap();
        assert_eq!(open_answer(&ask.secret, &sealed).unwrap(), k);
        let someone = new_request().unwrap();
        assert!(
            open_answer(&someone.secret, &sealed).is_err(),
            "another device cannot open it"
        );
        assert!(seal_for(&k, "c2hvcnQ=").is_err());
        let code = match_code(&ask.public);
        assert_eq!(code.len(), 7);
        assert_eq!(code, match_code(&ask.public));
        assert_ne!(code, match_code(&someone.public));
    }

    #[test]
    fn a_key_file_keeps_the_key_and_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let store = KeyStore::File(dir.path().join("memory-key.json"));
        assert!(store.key().is_none());
        let k = MemKey::new().unwrap();
        store.set_key(Some(&k)).unwrap();
        store.set_asking(Some("secret".into())).unwrap();
        assert_eq!(store.key().unwrap(), k);
        assert_eq!(store.asking().as_deref(), Some("secret"));
        store.set_asking(None).unwrap();
        assert_eq!(store.key().unwrap(), k);
        store.set_key(None).unwrap();
        assert!(
            !dir.path().join("memory-key.json").exists(),
            "nothing left: no file"
        );
    }
}
