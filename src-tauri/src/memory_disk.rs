//! The memory disk (Milestone 18): the user's memory copied, encrypted, to a place of their choice (a folder, which can
//! be a Google Drive, Dropbox or OneDrive folder, a USB disk or a network share; or a folder on their own server over
//! SSH), so their machines share it.
//!
//! Each machine writes only its own file there (`<device>.qxm`, its account memory with deleted marks), so two machines
//! never write the same file. Only account memory (About me, Tools and models) goes on the disk; This project entries
//! never leave their machine, and any found in a file (from an older Qanuvi) are left out (24z3 D8). Syncing reads every machine's file and keeps the newest version of each entry, deletions
//! included. The last versions of a machine's own file are kept (`<device>-<time>.qxv`) and can be restored.
//!
//! Files are encrypted with a key made from the user's passphrase (Argon2id) using XChaCha20-Poly1305; without the
//! passphrase they cannot be read, and any change to them is detected.

use crate::memory::Entry;
use crate::store::{Db, now};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAGIC: &[u8; 4] = b"QXM1";
const SALT: usize = 16;
const NONCE: usize = 24;
/// Versions of a machine's own file kept on the disk.
pub const KEEP_VERSIONS: usize = 10;

// Encryption ----------------------------------------------------------------------------------------------------------

fn key_from(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|e| format!("Could not make a key from the passphrase: {e}"))?;
    Ok(key)
}

/// Encrypts with a new random salt and nonce: MAGIC, salt, nonce, then the sealed text.
pub fn seal(passphrase: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
    if passphrase.chars().count() < 8 {
        return Err("The passphrase needs at least 8 characters.".into());
    }
    let mut salt = [0u8; SALT];
    let mut nonce = [0u8; NONCE];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key_from(passphrase, &salt)?)
        .map_err(|e| e.to_string())?;
    let sealed = cipher
        .encrypt(&XNonce::from(nonce), plain)
        .map_err(|_| "Encryption failed.".to_string())?;
    let mut out = Vec::with_capacity(4 + SALT + NONCE + sealed.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Decrypts; a wrong passphrase or a changed file both fail.
pub fn open(passphrase: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 4 + SALT + NONCE + 16 || &data[..4] != MAGIC {
        return Err("Not a Qanuvi memory file.".into());
    }
    let salt = &data[4..4 + SALT];
    let mut nonce = [0u8; NONCE];
    nonce.copy_from_slice(&data[4 + SALT..4 + SALT + NONCE]);
    let cipher = XChaCha20Poly1305::new_from_slice(&key_from(passphrase, salt)?)
        .map_err(|e| e.to_string())?;
    cipher
        .decrypt(&XNonce::from(nonce), &data[4 + SALT + NONCE..])
        .map_err(|_| "Wrong passphrase, or the file was changed.".into())
}

// What a machine's file holds -----------------------------------------------------------------------------------------

/// An entry as stored on the disk: everything, including the deleted mark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    #[serde(flatten)]
    pub entry: Entry,
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: u32,
    pub device_id: String,
    pub device_name: String,
    pub written_at: i64,
    pub entries: Vec<Stored>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// This machine's id on memory disks (made once, kept in the data folder).
pub fn device(data_dir: &Path) -> Device {
    let file = data_dir.join("device.json");
    if let Ok(text) = std::fs::read_to_string(&file)
        && let Ok(d) = serde_json::from_str::<Device>(&text)
        && valid_id(&d.id)
    {
        return d;
    }
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "This computer".into());
    let d = Device {
        id: uuid::Uuid::new_v4().simple().to_string(),
        name,
    };
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(&file, serde_json::to_string(&d).unwrap_or_default());
    d
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// The account memory (About me, Tools and models), deleted ones included (they tell other machines about deletions).
/// This project entries are never in it.
pub fn all(db: &Db) -> Result<Vec<Stored>, String> {
    let conn = db.conn();
    let mut st = conn
        .prepare(&format!(
            "SELECT {}, deleted FROM memory ORDER BY created_at",
            crate::memory::COLS
        ))
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok(Stored {
                entry: crate::memory::from_row(r)?,
                deleted: r.get::<_, i64>(12)? != 0,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().filter(|s| s.entry.is_account()).collect())
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Merged {
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
}

/// Takes in entries from another copy: an entry that is new here, or newer there, wins (deletions too). Use counts
/// keep the larger number. Only account memory is taken in: a This project entry belongs to the machine that has the
/// project, so one in a file (written by an older Qanuvi) is left out.
pub fn merge(db: &Db, entries: &[Stored]) -> Result<Merged, String> {
    let conn = db.conn();
    let mut m = Merged::default();
    for s in entries {
        let e = &s.entry;
        if !valid_entry(e) || !e.is_account() {
            continue;
        }
        let part = e.part();
        let local: Option<(i64, i64, i64)> = conn
            .query_row(
                "SELECT updated_at, deleted, uses FROM memory WHERE id = ?1",
                [&e.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match local {
            None => {
                conn.execute(
                    "INSERT INTO memory (id, kind, part, scope, title, body, tags, status, source, created_at,
                     updated_at, deleted, uses) VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        e.id,
                        e.kind,
                        part,
                        e.title,
                        e.body,
                        e.tags,
                        e.status,
                        e.source,
                        e.created_at,
                        e.updated_at,
                        s.deleted as i64,
                        e.uses
                    ],
                )
                .map_err(|e| e.to_string())?;
                if !s.deleted {
                    m.added += 1;
                }
            }
            Some((updated, was_deleted, uses)) if e.updated_at > updated => {
                conn.execute(
                    "UPDATE memory SET kind = ?2, part = ?3, scope = '', title = ?4, body = ?5, tags = ?6,
                     status = ?7, source = ?8, updated_at = ?9, deleted = ?10, uses = ?11 WHERE id = ?1",
                    params![
                        e.id,
                        e.kind,
                        part,
                        e.title,
                        e.body,
                        e.tags,
                        e.status,
                        e.source,
                        e.updated_at,
                        s.deleted as i64,
                        uses.max(e.uses)
                    ],
                )
                .map_err(|e| e.to_string())?;
                if s.deleted && was_deleted == 0 {
                    m.deleted += 1;
                } else if !s.deleted {
                    m.changed += 1;
                }
            }
            Some((_, _, uses)) if e.uses > uses => {
                let _ = conn.execute(
                    "UPDATE memory SET uses = ?2 WHERE id = ?1",
                    params![e.id, e.uses],
                );
            }
            Some(_) => {}
        }
    }
    Ok(m)
}

/// Entries from a file are checked like the user's own (a file could have been made by anything).
fn valid_entry(e: &Entry) -> bool {
    e.id.len() <= 64
        && !e.id.is_empty()
        && crate::memory::KINDS.contains(&e.kind.as_str())
        && !e.title.trim().is_empty()
        && e.title.chars().count() <= 200
        && e.body.chars().count() <= 4000
        && e.scope.len() <= 80
        && crate::memory::PARTS.contains(&e.part())
        && matches!(e.status.as_str(), "active" | "suggested")
        && matches!(e.source.as_str(), "user" | "agent")
}

// Where the disk is ---------------------------------------------------------------------------------------------------

/// A memory disk: a folder here, or a folder on a server over SSH.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Disk {
    Folder {
        path: String,
    },
    Server {
        /// SSH address, as for Servers.
        target: String,
        #[serde(default)]
        identity: Option<String>,
        /// Folder on the server.
        dir: String,
    },
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !name.starts_with('.')
}

fn valid_remote_dir(dir: &str) -> bool {
    !dir.is_empty()
        && dir.len() <= 300
        && !dir.starts_with('-')
        && dir
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-~".contains(c))
}

impl Disk {
    fn check(&self) -> Result<(), String> {
        match self {
            Disk::Folder { path } => {
                if path.trim().is_empty() {
                    return Err("Choose a folder for the memory disk.".into());
                }
                Ok(())
            }
            Disk::Server { target, dir, .. } => {
                crate::memory_disk::check_ssh_target(target)?;
                if !valid_remote_dir(dir) {
                    return Err(format!(
                        "\"{dir}\" is not a folder path on the server (letters, digits and / . _ - ~ only)."
                    ));
                }
                Ok(())
            }
        }
    }

    fn ssh(&self, remote: &str, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let Disk::Server {
            target, identity, ..
        } = self
        else {
            return Err("Not a server disk.".into());
        };
        let mut c = Command::new("ssh");
        if let Some(k) = identity.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            c.arg("-i")
                .arg(expand_home(k))
                .args(["-o", "IdentitiesOnly=yes"]);
        }
        c.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=15",
            target.as_str(),
            remote,
        ])
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let mut child = c.spawn().map_err(|e| format!("SSH could not start: {e}"))?;
        if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin.write_all(bytes).map_err(|e| e.to_string())?;
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                "The server refused the request.".into()
            } else {
                err
            });
        }
        Ok(out.stdout)
    }

    fn remote_dir(&self) -> &str {
        match self {
            Disk::Server { dir, .. } => dir.trim_end_matches('/'),
            Disk::Folder { .. } => "",
        }
    }

    pub fn list(&self) -> Result<Vec<String>, String> {
        self.check()?;
        let names: Vec<String> = match self {
            Disk::Folder { path } => match std::fs::read_dir(expand_home(path)) {
                Ok(rd) => rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect(),
                Err(_) => Vec::new(),
            },
            Disk::Server { .. } => {
                let out = self.ssh(
                    &format!("ls -1 {} 2>/dev/null; true", self.remote_dir()),
                    None,
                )?;
                String::from_utf8_lossy(&out)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .collect()
            }
        };
        let mut names: Vec<String> = names.into_iter().filter(|n| valid_name(n)).collect();
        names.sort();
        Ok(names)
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        if !valid_name(name) {
            return Err("Invalid file name.".into());
        }
        match self {
            Disk::Folder { path } => {
                std::fs::read(expand_home(path).join(name)).map_err(|e| e.to_string())
            }
            Disk::Server { .. } => self.ssh(&format!("cat {}/{name}", self.remote_dir()), None),
        }
    }

    /// Writes a file whole: to a temporary name first, then renamed, so a reader never sees half a file.
    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if !valid_name(name) {
            return Err("Invalid file name.".into());
        }
        match self {
            Disk::Folder { path } => {
                let dir = expand_home(path);
                std::fs::create_dir_all(&dir)
                    .map_err(|e| format!("The folder {} could not be made: {e}", dir.display()))?;
                let tmp = dir.join(format!("{name}.tmp"));
                std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
                std::fs::rename(&tmp, dir.join(name)).map_err(|e| e.to_string())
            }
            Disk::Server { .. } => {
                let d = self.remote_dir();
                self.ssh(
                    &format!(
                        "mkdir -p {d} && cat > {d}/{name}.tmp && mv {d}/{name}.tmp {d}/{name}"
                    ),
                    Some(bytes),
                )
                .map(|_| ())
            }
        }
    }

    pub fn remove(&self, name: &str) -> Result<(), String> {
        if !valid_name(name) {
            return Err("Invalid file name.".into());
        }
        match self {
            Disk::Folder { path } => {
                std::fs::remove_file(expand_home(path).join(name)).map_err(|e| e.to_string())
            }
            Disk::Server { .. } => self
                .ssh(&format!("rm -f {}/{name}", self.remote_dir()), None)
                .map(|_| ()),
        }
    }
}

/// Where sealed memory files are kept: a memory disk, or the Qanuvi account (O1-M, memory_account.rs).
pub trait Place {
    fn list(&self) -> Result<Vec<String>, String>;
    fn read(&self, name: &str) -> Result<Vec<u8>, String>;
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String>;
    fn remove(&self, name: &str) -> Result<(), String>;
}

impl Place for Disk {
    fn list(&self) -> Result<Vec<String>, String> {
        Disk::list(self)
    }
    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        Disk::read(self, name)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Disk::write(self, name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        Disk::remove(self, name)
    }
}

/// What seals the files: the passphrase of a memory disk, or the account's memory key (O1-M).
pub enum Lock<'a> {
    Passphrase(&'a str),
    Key(&'a crate::memory_key::MemKey),
}

impl Lock<'_> {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            Lock::Passphrase(p) => seal(p, plain),
            Lock::Key(k) => k.seal(plain),
        }
    }

    fn open(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            Lock::Passphrase(p) => open(p, data),
            Lock::Key(k) => k.open(data),
        }
    }
}

pub fn check_ssh_target(target: &str) -> Result<(), String> {
    let ok = !target.is_empty()
        && target.len() <= 200
        && !target.starts_with('-')
        && target
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@.-_".contains(c));
    if ok {
        Ok(())
    } else {
        Err(format!("\"{target}\" is not an SSH address."))
    }
}

fn expand_home(p: &str) -> PathBuf {
    let p = p.trim();
    match p.strip_prefix('~') {
        Some(rest) => {
            let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .unwrap_or_default();
            PathBuf::from(home).join(rest.trim_start_matches(['/', '\\']))
        }
        None => PathBuf::from(p),
    }
}

// Syncing -------------------------------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Report {
    /// Other machines whose memory was read.
    pub devices: Vec<String>,
    pub merged: Merged,
    /// Entries in this machine's file now (without deleted ones).
    pub written: usize,
    pub at: i64,
}

fn own_name(d: &Device) -> String {
    format!("{}.qxm", d.id)
}

/// Reads every machine's file, takes in what is newer, then writes this machine's file (keeping the previous one as
/// a version). Nothing is written when a file cannot be opened with the passphrase.
pub fn sync(db: &Db, disk: &Disk, passphrase: &str, me: &Device) -> Result<Report, String> {
    sync_with(db, disk, &Lock::Passphrase(passphrase), me, false)
}

/// Syncs with any place. `only_changed`: this machine's file is written only when its entries changed (the account,
/// where every write is seen by the other devices; a disk keeps a version at each sync).
pub fn sync_with(
    db: &Db,
    disk: &dyn Place,
    lock: &Lock,
    me: &Device,
    only_changed: bool,
) -> Result<Report, String> {
    let names = disk.list()?;
    let mut report = Report {
        at: now(),
        ..Report::default()
    };
    let mut unreadable = Vec::new();
    let mut own_before: Option<Vec<Stored>> = None;
    for name in names.iter().filter(|n| n.ends_with(".qxm")) {
        let snapshot = disk
            .read(name)
            .and_then(|bytes| lock.open(&bytes))
            .and_then(|plain| {
                serde_json::from_slice::<Snapshot>(&plain).map_err(|e| e.to_string())
            });
        match snapshot {
            Ok(s) => {
                if *name == own_name(me) {
                    own_before = Some(s.entries.clone());
                }
                let m = merge(db, &s.entries)?;
                report.merged.added += m.added;
                report.merged.changed += m.changed;
                report.merged.deleted += m.deleted;
                if s.device_id != me.id {
                    report.devices.push(s.device_name);
                }
            }
            Err(_) => unreadable.push(name.clone()),
        }
    }
    if !unreadable.is_empty() {
        return Err(match lock {
            Lock::Passphrase(_) => format!(
                "{} file(s) on the memory disk could not be opened with this passphrase ({}). Nothing was written; use the same passphrase on every machine.",
                unreadable.len(),
                unreadable.join(", ")
            ),
            Lock::Key(_) => format!(
                "{} file(s) of your account's synced memory could not be opened with this device's memory key ({}). Nothing was written.",
                unreadable.len(),
                unreadable.join(", ")
            ),
        });
    }
    let entries = all(db)?;
    report.written = entries.iter().filter(|e| !e.deleted).count();
    if only_changed && own_before.as_ref() == Some(&entries) {
        return Ok(report);
    }
    let snapshot = Snapshot {
        format: 2,
        device_id: me.id.clone(),
        device_name: me.name.clone(),
        written_at: report.at,
        entries,
    };
    let plain = serde_json::to_vec(&snapshot).map_err(|e| e.to_string())?;
    let sealed = lock.seal(&plain)?;
    let own = own_name(me);
    // The previous file becomes a version.
    if names.contains(&own)
        && let Ok(previous) = disk.read(&own)
    {
        disk.write(&format!("{}-{}.qxv", me.id, report.at), &previous)?;
    }
    disk.write(&own, &sealed)?;
    prune_versions(disk, me)?;
    Ok(report)
}

fn prune_versions(disk: &dyn Place, me: &Device) -> Result<(), String> {
    let mut mine: Vec<String> = disk
        .list()?
        .into_iter()
        .filter(|n| n.starts_with(&format!("{}-", me.id)) && n.ends_with(".qxv"))
        .collect();
    mine.sort();
    while mine.len() > KEEP_VERSIONS {
        disk.remove(&mine.remove(0))?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Version {
    pub name: String,
    pub at: i64,
}

/// This machine's kept versions, newest first.
pub fn versions(disk: &dyn Place, me: &Device) -> Result<Vec<Version>, String> {
    let prefix = format!("{}-", me.id);
    let mut out: Vec<Version> = disk
        .list()?
        .into_iter()
        .filter_map(|n| {
            let at = n
                .strip_prefix(&prefix)?
                .strip_suffix(".qxv")?
                .parse::<i64>()
                .ok()?;
            Some(Version { name: n, at })
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v.at));
    Ok(out)
}

/// Makes the memory what it was in a version: its entries come back as they were, entries made since are deleted
/// (with deleted marks, so the other machines follow at the next sync).
pub fn restore(db: &Db, disk: &Disk, passphrase: &str, name: &str) -> Result<usize, String> {
    restore_with(db, disk, &Lock::Passphrase(passphrase), name)
}

pub fn restore_with(db: &Db, disk: &dyn Place, lock: &Lock, name: &str) -> Result<usize, String> {
    if !name.ends_with(".qxv") {
        return Err("Choose a version.".into());
    }
    let plain = lock.open(&disk.read(name)?)?;
    let snapshot: Snapshot = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
    let current_entries = all(db)?;
    // A merge takes only strictly newer stamps (whole seconds): the restore must stamp past every change already
    // here, or a change made in the same second (or stamped by a clock ahead of this one) silently keeps its place.
    let t = current_entries
        .iter()
        .map(|s| s.entry.updated_at + 1)
        .fold(now(), i64::max);
    let kept: std::collections::HashSet<&str> = snapshot
        .entries
        .iter()
        .filter(|s| !s.deleted && s.entry.is_account())
        .map(|s| s.entry.id.as_str())
        .collect();
    let mut restored: Vec<Stored> = snapshot.entries.clone();
    for s in &mut restored {
        s.entry.updated_at = t;
    }
    for current in current_entries {
        if !current.deleted && !kept.contains(current.entry.id.as_str()) {
            let mut gone = current.clone();
            gone.deleted = true;
            gone.entry.updated_at = t;
            restored.push(gone);
        }
    }
    merge(db, &restored)?;
    Ok(kept.len())
}

// Per machine (24z3 D6) -------------------------------------------------------------------------------------------
//
// Each machine (This PC or a master) keeps its own passphrase, reads its own disk from its own settings and syncs on its
// own, shown or not. The window only starts a sync now and reads how the last one went.

/// Where a server build (no credential store) reads the passphrase.
pub const PASS_ENV: &str = "QANUVI_MEMORY_DISK_PASSPHRASE";

/// The settings key a machine keeps its last sync's result under (written by the machine, read by the window).
pub const LAST_KEY: &str = "memoryDiskLast";

/// How often a machine syncs on its own.
pub const SYNC_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The passphrase's name in the credential store: a master on a desktop never shares This PC's.
fn pass_entry() -> &'static str {
    if crate::model_keys::is_master() {
        "master-memory-disk"
    } else {
        "memory-disk"
    }
}

fn env_only() -> String {
    format!(
        "This server reads the memory disk's passphrase from its environment. Set (or remove) {PASS_ENV} where qanuvi-master starts, for example in its systemd unit, then restart it."
    )
}

/// This machine's passphrase: its credential store, or the environment variable.
pub fn passphrase() -> Result<String, String> {
    crate::secrets::store::read(pass_entry())
        .or_else(|| std::env::var(PASS_ENV).ok())
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            if crate::secrets::kind() == "environment" {
                env_only()
            } else {
                "Set the memory disk's passphrase first.".to_string()
            }
        })
}

pub fn passphrase_set(passphrase: &str) -> Result<(), String> {
    if passphrase.chars().count() < 8 {
        return Err("The passphrase needs at least 8 characters.".into());
    }
    if crate::secrets::kind() == "environment" {
        return Err(env_only());
    }
    crate::secrets::store::write(pass_entry(), passphrase)
        .map_err(|e| format!("The passphrase could not be saved: {e}"))
}

pub fn passphrase_forget() -> Result<(), String> {
    if crate::secrets::kind() == "environment" {
        return Err(env_only());
    }
    crate::secrets::store::delete(pass_entry())
}

/// The disk a machine's settings describe (`memoryDisk`), or None (memory kept on the machine only). A server disk
/// carries its SSH address and key, written there by the window that chose it.
pub fn disk_from_settings(settings: &serde_json::Map<String, serde_json::Value>) -> Option<Disk> {
    let d = settings.get("memoryDisk")?;
    let text = |k: &str| d[k].as_str().unwrap_or("").trim().to_string();
    match d["mode"].as_str()? {
        "folder" if !text("folder").is_empty() => Some(Disk::Folder {
            path: text("folder"),
        }),
        "server" if !text("target").is_empty() && !text("serverDir").is_empty() => {
            Some(Disk::Server {
                target: text("target"),
                identity: Some(text("identity")).filter(|i| !i.is_empty()),
                dir: text("serverDir"),
            })
        }
        _ => None,
    }
}

/// Whether the machine's settings ask for syncing on its own (on unless turned off).
pub(crate) fn auto_on(settings: &serde_json::Map<String, serde_json::Value>) -> bool {
    settings
        .get("memoryDisk")
        .is_none_or(|d| d["auto"].as_bool() != Some(false))
}

/// One sync at a time on a machine (its own timer and a window's Sync now).
pub(crate) static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How the machine's memory disk is: its last sync (or problem), whether one runs now, whether a passphrase is kept.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub busy: bool,
    pub passphrase_saved: bool,
    /// The last good sync (a `Report`), kept in the machine's settings.
    pub last: Option<serde_json::Value>,
    /// The last sync's problem, empty when it went well.
    pub error: String,
}

pub fn status(db: &Db) -> Status {
    let kept = crate::settings::get_all(db).unwrap_or_default();
    let last = kept.get(LAST_KEY);
    Status {
        busy: matches!(BUSY.try_lock(), Err(std::sync::TryLockError::WouldBlock)),
        passphrase_saved: passphrase().is_ok(),
        last: last
            .and_then(|l| l.get("report"))
            .filter(|r| !r.is_null())
            .cloned(),
        error: last
            .and_then(|l| l["error"].as_str())
            .unwrap_or("")
            .to_string(),
    }
}

pub(crate) fn keep_last(db: &Db, report: Option<&Report>, error: &str) {
    let before = crate::settings::get_all(db)
        .unwrap_or_default()
        .get(LAST_KEY)
        .and_then(|l| l.get("report").cloned())
        .unwrap_or(serde_json::Value::Null);
    let report = report
        .and_then(|r| serde_json::to_value(r).ok())
        .unwrap_or(before);
    let mut v = serde_json::Map::new();
    v.insert(
        LAST_KEY.into(),
        serde_json::json!({"report": report, "error": error}),
    );
    let _ = crate::settings::set_many(db, &v);
}

/// This machine as its disk file names it (24z3 D7): This PC is "This PC" (the hostname looked like a master on the
/// same computer); a master keeps its own name. The file itself goes by the lasting id, so the name may change.
pub(crate) fn writer(data_dir: &Path) -> Device {
    let me = device(data_dir);
    named_for(me, crate::model_keys::is_master())
}

fn named_for(me: Device, master: bool) -> Device {
    if master {
        me
    } else {
        Device {
            name: "This PC".into(),
            ..me
        }
    }
}

/// Syncs this machine's memory with the disk its settings name. The result (or the problem) is kept for the window.
pub fn sync_here(db: &Db, data_dir: &Path) -> Result<Report, String> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let settings = crate::settings::get_all(db)?;
    let result = disk_from_settings(&settings)
        .ok_or_else(|| "Choose where the memory disk is first.".to_string())
        .and_then(|disk| sync(db, &disk, &passphrase()?, &writer(data_dir)));
    match &result {
        Ok(r) => keep_last(db, Some(r), ""),
        Err(e) => keep_last(db, None, e),
    }
    result
}

/// The machine's own timer: syncs when a disk and a passphrase are set and syncing is automatic. Quiet otherwise.
pub fn sync_due(db: &Db, data_dir: &Path) {
    let settings = crate::settings::get_all(db).unwrap_or_default();
    if auto_on(&settings)
        && disk_from_settings(&settings).is_some()
        && passphrase().is_ok()
        && let Err(e) = sync_here(db, data_dir)
    {
        eprintln!("Memory disk sync failed: {e}");
    }
}

/// This machine's kept versions on the disk its settings name.
pub fn versions_here(db: &Db, data_dir: &Path) -> Result<Vec<Version>, String> {
    let settings = crate::settings::get_all(db)?;
    match disk_from_settings(&settings) {
        Some(disk) => versions(&disk, &device(data_dir)),
        None => Ok(Vec::new()),
    }
}

/// Restores a version from the disk its settings name, then syncs so the other machines hear of it.
pub fn restore_here(db: &Db, data_dir: &Path, name: &str) -> Result<usize, String> {
    let settings = crate::settings::get_all(db)?;
    let disk = disk_from_settings(&settings)
        .ok_or_else(|| "Choose where the memory disk is first.".to_string())?;
    let n = {
        let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        restore(db, &disk, &passphrase()?, name)?
    };
    let _ = sync_here(db, data_dir);
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory;

    fn entry(title: &str) -> Entry {
        Entry {
            id: String::new(),
            kind: "fact".into(),
            part: String::new(),
            scope: String::new(),
            title: title.into(),
            body: String::new(),
            tags: String::new(),
            status: "active".into(),
            source: "user".into(),
            created_at: 0,
            updated_at: 0,
            uses: 0,
        }
    }

    #[test]
    fn this_pc_names_its_file_this_pc_and_a_master_keeps_its_name() {
        let me = Device {
            id: "abc".into(),
            name: "DESKTOP-1".into(),
        };
        let pc = named_for(me.clone(), false);
        assert_eq!((pc.id.as_str(), pc.name.as_str()), ("abc", "This PC"));
        assert_eq!(named_for(me.clone(), true), me);
    }

    fn titles(db: &Db) -> Vec<String> {
        let mut t: Vec<String> = memory::list(db, None, true)
            .unwrap()
            .into_iter()
            .map(|e| e.title)
            .collect();
        t.sort();
        t
    }

    #[test]
    fn sealed_files_open_only_with_the_passphrase_and_unchanged() {
        let sealed = seal("correct horse", b"secret memory").unwrap();
        assert_ne!(&sealed[4..], b"secret memory".as_slice());
        assert_eq!(open("correct horse", &sealed).unwrap(), b"secret memory");
        assert!(open("wrong passphrase", &sealed).is_err());
        let mut changed = sealed.clone();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        assert!(open("correct horse", &changed).is_err());
        assert!(seal("short", b"x").is_err());
        // Each sealing uses a new salt and nonce.
        assert_ne!(
            seal("correct horse", b"x").unwrap(),
            seal("correct horse", b"x").unwrap()
        );
    }

    #[test]
    fn two_machines_merge_through_a_folder_with_deletions_and_newest_wins() {
        let disk_dir = tempfile::tempdir().unwrap();
        let disk = Disk::Folder {
            path: disk_dir.path().to_string_lossy().to_string(),
        };
        let pc = Db::open_in_memory().unwrap();
        let laptop = Db::open_in_memory().unwrap();
        let pc_dev = Device {
            id: "pc1".into(),
            name: "PC".into(),
        };
        let laptop_dev = Device {
            id: "lap1".into(),
            name: "Laptop".into(),
        };
        let pass = "a long passphrase";

        let shared = memory::save(&pc, &entry("Shared rule")).unwrap();
        let doomed = memory::save(&pc, &entry("To delete")).unwrap();
        sync(&pc, &disk, pass, &pc_dev).unwrap();
        let r = sync(&laptop, &disk, pass, &laptop_dev).unwrap();
        assert_eq!(r.devices, vec!["PC"]);
        assert_eq!(r.merged.added, 2);
        assert_eq!(titles(&laptop), vec!["Shared rule", "To delete"]);

        // The laptop changes one entry and adds one; the PC deletes another, later.
        let mut changed = memory::get(&laptop, &shared.id).unwrap();
        changed.body = "Changed on the laptop".into();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        memory::save(&laptop, &changed).unwrap();
        memory::save(&laptop, &entry("From the laptop")).unwrap();
        sync(&laptop, &disk, pass, &laptop_dev).unwrap();
        memory::delete(&pc, &doomed.id).unwrap();
        let r = sync(&pc, &disk, pass, &pc_dev).unwrap();
        assert_eq!((r.merged.added, r.merged.changed), (1, 1));
        assert_eq!(titles(&pc), vec!["From the laptop", "Shared rule"]);
        assert_eq!(
            memory::get(&pc, &shared.id).unwrap().body,
            "Changed on the laptop"
        );
        let r = sync(&laptop, &disk, pass, &laptop_dev).unwrap();
        assert_eq!(r.merged.deleted, 1, "the deletion reaches the laptop");
        assert_eq!(titles(&laptop), vec!["From the laptop", "Shared rule"]);

        // Only encrypted files on the disk; versions kept.
        let names = disk.list().unwrap();
        assert!(names.contains(&"pc1.qxm".to_string()) && names.contains(&"lap1.qxm".to_string()));
        let raw = std::fs::read(disk_dir.path().join("pc1.qxm")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Shared rule"));
        assert!(!versions(&disk, &pc_dev).unwrap().is_empty());

        // A wrong passphrase writes nothing.
        let before = std::fs::read(disk_dir.path().join("lap1.qxm")).unwrap();
        assert!(sync(&laptop, &disk, "another passphrase", &laptop_dev).is_err());
        assert_eq!(
            std::fs::read(disk_dir.path().join("lap1.qxm")).unwrap(),
            before
        );
    }

    fn in_part(title: &str, part: &str, scope: &str) -> Entry {
        let mut e = entry(title);
        e.part = part.into();
        e.scope = scope.into();
        e
    }

    #[test]
    fn only_account_memory_goes_on_the_disk_and_this_project_stays_home() {
        let disk_dir = tempfile::tempdir().unwrap();
        let disk = Disk::Folder {
            path: disk_dir.path().to_string_lossy().to_string(),
        };
        let pc = Db::open_in_memory().unwrap();
        let laptop = Db::open_in_memory().unwrap();
        let pc_dev = Device {
            id: "pc1".into(),
            name: "PC".into(),
        };
        let laptop_dev = Device {
            id: "lap1".into(),
            name: "Laptop".into(),
        };
        let pass = "a long passphrase";
        memory::save(&pc, &in_part("Answer in English", "me", "")).unwrap();
        memory::save(&pc, &in_part("Ollama on the GPU", "tools", "")).unwrap();
        let shop = memory::save(&pc, &in_part("Shop uses bKash", "project", "p1")).unwrap();
        let r = sync(&pc, &disk, pass, &pc_dev).unwrap();
        assert_eq!(r.written, 2, "the project entry is not on the disk");
        let file = open(
            pass,
            &std::fs::read(disk_dir.path().join("pc1.qxm")).unwrap(),
        )
        .unwrap();
        assert!(!String::from_utf8_lossy(&file).contains("bKash"));
        sync(&laptop, &disk, pass, &laptop_dev).unwrap();
        assert_eq!(
            titles(&laptop),
            vec!["Answer in English", "Ollama on the GPU"]
        );
        let tools = memory::list(&laptop, None, false)
            .unwrap()
            .into_iter()
            .find(|e| e.title == "Ollama on the GPU")
            .unwrap();
        assert_eq!(tools.part, "tools", "the part travels with the entry");

        // A file of an older Qanuvi (format 1, no parts, project entries in it): only the every-project ones come in.
        let mut old_project = in_part("Old project fact", "", "p9");
        old_project.id = "old1".into();
        old_project.created_at = 1;
        old_project.updated_at = 1;
        let mut old_me = in_part("Old every-project fact", "", "");
        old_me.id = "old2".into();
        old_me.created_at = 1;
        old_me.updated_at = 1;
        let old = Snapshot {
            format: 1,
            device_id: "old".into(),
            device_name: "Old".into(),
            written_at: 1,
            entries: vec![
                Stored {
                    entry: old_project,
                    deleted: false,
                },
                Stored {
                    entry: old_me,
                    deleted: false,
                },
            ],
        };
        disk.write(
            "old.qxm",
            &seal(pass, &serde_json::to_vec(&old).unwrap()).unwrap(),
        )
        .unwrap();
        sync(&laptop, &disk, pass, &laptop_dev).unwrap();
        let got = memory::get(&laptop, "old2").unwrap();
        assert_eq!((got.part.as_str(), got.scope.as_str()), ("me", ""));
        assert!(
            memory::get(&laptop, "old1").is_err(),
            "another machine's project entry stays out"
        );

        // Moving an account entry into a project: the other machine drops its copy; the project copy stays here.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let english = memory::list(&pc, None, false)
            .unwrap()
            .into_iter()
            .find(|e| e.title == "Answer in English")
            .unwrap();
        let mut moved = english.clone();
        moved.part = "project".into();
        moved.scope = "p1".into();
        memory::save(&pc, &moved).unwrap();
        sync(&pc, &disk, pass, &pc_dev).unwrap();
        let r = sync(&laptop, &disk, pass, &laptop_dev).unwrap();
        assert_eq!(r.merged.deleted, 1);
        assert!(!titles(&laptop).contains(&"Answer in English".to_string()));

        // Restoring a version never touches This project entries.
        let v = versions(&disk, &pc_dev).unwrap();
        restore(&pc, &disk, pass, &v.last().unwrap().name).unwrap();
        assert!(memory::get(&pc, &shop.id).is_ok());
    }

    #[test]
    fn restoring_a_version_brings_back_its_entries_and_removes_newer_ones() {
        let disk_dir = tempfile::tempdir().unwrap();
        let disk = Disk::Folder {
            path: disk_dir.path().to_string_lossy().to_string(),
        };
        let db = Db::open_in_memory().unwrap();
        let me = Device {
            id: "pc1".into(),
            name: "PC".into(),
        };
        let pass = "a long passphrase";
        let a = memory::save(&db, &entry("Kept")).unwrap();
        sync(&db, &disk, pass, &me).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        memory::delete(&db, &a.id).unwrap();
        memory::save(&db, &entry("Added later")).unwrap();
        sync(&db, &disk, pass, &me).unwrap();
        let v = versions(&disk, &me).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(restore(&db, &disk, pass, &v[0].name).unwrap(), 1);
        assert_eq!(titles(&db), vec!["Kept"]);
    }

    #[test]
    fn a_restore_wins_over_changes_made_in_the_same_second_or_stamped_ahead() {
        let disk_dir = tempfile::tempdir().unwrap();
        let disk = Disk::Folder {
            path: disk_dir.path().to_string_lossy().to_string(),
        };
        let db = Db::open_in_memory().unwrap();
        let me = Device {
            id: "pc1".into(),
            name: "PC".into(),
        };
        let pass = "a long passphrase";
        let a = memory::save(&db, &entry("Kept")).unwrap();
        sync(&db, &disk, pass, &me).unwrap();
        memory::delete(&db, &a.id).unwrap();
        memory::save(&db, &entry("Added later")).unwrap();
        // The newer changes carry a stamp ahead of this clock (same second, or another machine's clock ahead).
        db.conn()
            .execute(
                "UPDATE memory SET updated_at = ?1",
                [crate::store::now() + 30],
            )
            .unwrap();
        sync(&db, &disk, pass, &me).unwrap();
        let v = versions(&disk, &me).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(restore(&db, &disk, pass, &v[0].name).unwrap(), 1);
        assert_eq!(titles(&db), vec!["Kept"]);
    }

    #[test]
    fn keeps_only_the_last_versions_and_refuses_odd_names() {
        let disk_dir = tempfile::tempdir().unwrap();
        let disk = Disk::Folder {
            path: disk_dir.path().to_string_lossy().to_string(),
        };
        let me = Device {
            id: "pc1".into(),
            name: "PC".into(),
        };
        for i in 0..(KEEP_VERSIONS + 3) {
            disk.write(&format!("pc1-{}.qxv", 1000 + i), b"x").unwrap();
        }
        prune_versions(&disk, &me).unwrap();
        let v = versions(&disk, &me).unwrap();
        assert_eq!(v.len(), KEEP_VERSIONS);
        assert_eq!(v[0].at, 1000 + KEEP_VERSIONS as i64 + 2);
        assert!(disk.write("../escape", b"x").is_err());
        assert!(disk.read(".hidden").is_err());
        let bad = Disk::Server {
            target: "host".into(),
            identity: None,
            dir: "dir; rm -rf ~".into(),
        };
        assert!(bad.list().is_err());
    }

    /// Syncs two machines through a folder on a real server over SSH. Runs only when QANUVI_TEST_SSH (user@host) is
    /// set, with QANUVI_TEST_SSH_KEY for a key file and QANUVI_TEST_SSH_DIR for the folder.
    #[test]
    fn two_machines_merge_through_a_server_over_ssh() {
        let Ok(target) = std::env::var("QANUVI_TEST_SSH") else {
            return;
        };
        let dir = std::env::var("QANUVI_TEST_SSH_DIR")
            .unwrap_or_else(|_| "qanuvi-test/memory-disk".into());
        let disk = Disk::Server {
            target,
            identity: std::env::var("QANUVI_TEST_SSH_KEY").ok(),
            dir: dir.clone(),
        };
        // A clean folder for the test.
        for n in disk.list().unwrap() {
            disk.remove(&n).unwrap();
        }
        let pass = "a long test passphrase";
        let a = Db::open_in_memory().unwrap();
        let b = Db::open_in_memory().unwrap();
        let da = Device {
            id: "testa".into(),
            name: "Machine A".into(),
        };
        let db_ = Device {
            id: "testb".into(),
            name: "Machine B".into(),
        };
        let one = memory::save(&a, &entry("Written on A")).unwrap();
        let started = std::time::Instant::now();
        sync(&a, &disk, pass, &da).unwrap();
        let r = sync(&b, &disk, pass, &db_).unwrap();
        assert_eq!(
            (r.devices.clone(), r.merged.added),
            (vec!["Machine A".to_string()], 1)
        );
        std::thread::sleep(std::time::Duration::from_millis(1100));
        memory::delete(&b, &one.id).unwrap();
        memory::save(&b, &entry("Written on B")).unwrap();
        sync(&b, &disk, pass, &db_).unwrap();
        let r = sync(&a, &disk, pass, &da).unwrap();
        assert_eq!((r.merged.added, r.merged.deleted), (1, 1));
        assert_eq!(titles(&a), vec!["Written on B"]);
        eprintln!(
            "server sync: 4 syncs in {:.1} s; files on the server: {:?}",
            started.elapsed().as_secs_f64(),
            disk.list().unwrap()
        );
    }

    /// Acts as a second computer on a real folder: writes its own file with one entry. Runs only when
    /// QANUVI_TEST_FOLDER and QANUVI_TEST_PASS are set (for trying the app's sync by hand).
    #[test]
    fn a_second_computer_writes_to_a_folder() {
        let (Ok(path), Ok(pass)) = (
            std::env::var("QANUVI_TEST_FOLDER"),
            std::env::var("QANUVI_TEST_PASS"),
        ) else {
            return;
        };
        let disk = Disk::Folder { path };
        let db = Db::open_in_memory().unwrap();
        let laptop = Device {
            id: "testlaptop".into(),
            name: "Test laptop".into(),
        };
        let r = sync(&db, &disk, &pass, &laptop).unwrap();
        eprintln!(
            "second computer read {:?}, took in {} entries",
            r.devices, r.merged.added
        );
        memory::save(&db, &entry("Written on the test laptop")).unwrap();
        sync(&db, &disk, &pass, &laptop).unwrap();
    }

    fn settings_with(disk: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        m.insert("memoryDisk".into(), disk);
        m
    }

    #[test]
    fn a_machine_reads_its_disk_from_its_own_settings() {
        // None kept, off, or a folder or server not filled in: no disk.
        assert_eq!(disk_from_settings(&serde_json::Map::new()), None);
        for d in [
            serde_json::json!({"mode": "off", "folder": "D:/m"}),
            serde_json::json!({"mode": "folder", "folder": "  "}),
            serde_json::json!({"mode": "server", "server": "vps", "serverDir": "~/m"}),
        ] {
            assert_eq!(disk_from_settings(&settings_with(d.clone())), None, "{d}");
        }
        assert_eq!(
            disk_from_settings(&settings_with(
                serde_json::json!({"mode": "folder", "folder": " D:/memory "})
            )),
            Some(Disk::Folder {
                path: "D:/memory".into()
            })
        );
        // A server disk carries the address and key the window wrote with it.
        assert_eq!(
            disk_from_settings(&settings_with(serde_json::json!({
                "mode": "server", "server": "vps", "serverDir": "~/.qanuvi-memory",
                "target": "me@vps", "identity": ""
            }))),
            Some(Disk::Server {
                target: "me@vps".into(),
                identity: None,
                dir: "~/.qanuvi-memory".into()
            })
        );
        assert!(auto_on(&serde_json::Map::new()));
        assert!(!auto_on(&settings_with(serde_json::json!({"auto": false}))));
    }

    #[test]
    fn a_machine_keeps_its_last_sync_and_problem_for_the_window() {
        let db = Db::open_in_memory().unwrap();
        let data = tempfile::tempdir().unwrap();
        assert_eq!(status(&db).last, None);
        assert_eq!(status(&db).error, "");
        // No disk named: the problem is kept, and said again by the status.
        let e = sync_here(&db, data.path()).unwrap_err();
        assert!(e.contains("Choose where"), "{e}");
        assert_eq!(status(&db).error, e);
        // A good sync is kept; a later problem keeps the good one and adds the problem.
        let report = Report {
            devices: vec!["laptop".into()],
            written: 3,
            at: 42,
            ..Report::default()
        };
        keep_last(&db, Some(&report), "");
        let s = status(&db);
        assert_eq!(s.last.as_ref().unwrap()["written"], 3);
        assert_eq!(s.error, "");
        keep_last(&db, None, "The folder is gone.");
        let s = status(&db);
        assert_eq!(s.last.as_ref().unwrap()["at"], 42);
        assert_eq!(s.error, "The folder is gone.");
        // Versions with no disk: none, never an error.
        assert!(versions_here(&db, data.path()).unwrap().is_empty());
    }
}
