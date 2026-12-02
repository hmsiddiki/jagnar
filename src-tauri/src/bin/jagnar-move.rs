//! One-off move from Qanuvi to Jagnar on the owner's own machines (docs/PLAN-RENAME.md R3). Not part of the app and
//! deleted after R3. Without --go it only says what it would do. It never deletes: the old data folder, the old
//! secrets and the old project folders stay until the owner removes Qanuvi.
//!
//!   jagnar-move            what would move (nothing changes)
//!   jagnar-move --go       move
//!   --from DIR --to DIR    another data folder (a test copy, a dev build's ".source" folder)
//!   --master               a master without a window (VPS): ~/.local/share/qanuvi -> ~/.local/share/jagnar
//!   --force                go on although a Qanuvi program seems to be running
//!   --no-secrets, --no-projects   leave the credential store / the projects' folders alone (tests on a copy)
//!   --drop-old             after the copy, delete each Qanuvi secret whose Jagnar copy reads back the same
//!
//! What moves: the data folder (copied, then files named qanuvi... renamed and the addresses in its settings files
//! and database rewritten to jagnar.com); on Windows the window's own storage; each project's .qanuvi folder (renamed
//! .jagnar); ~/.qanuvi-memory (renamed); the secrets in the system's credential store (service "Qanuvi" copied to
//! "Jagnar"; a Mac keeps them in the data folder's file, which moves with it).

use std::path::{Path, PathBuf};

const OLD: &str = "qanuvi";
const NEW: &str = "jagnar";
/// Text in settings files and the database that names the old places.
const REWRITE: &[(&str, &str)] = &[
    ("qanuvi.com", "jagnar.com"),
    ("dev.qanuvi.desktop", "dev.jagnar.desktop"),
    (".qanuvi-memory", ".jagnar-memory"),
];

struct Run {
    go: bool,
    steps: usize,
}

impl Run {
    fn step(&mut self, what: String, act: impl FnOnce() -> Result<(), String>) {
        self.steps += 1;
        if !self.go {
            println!("would: {what}");
            return;
        }
        match act() {
            Ok(()) => println!("done:  {what}"),
            Err(e) => println!("FAILED: {what}: {e}"),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let val = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from)
    };
    let mut run = Run {
        go: has("--go"),
        steps: 0,
    };

    if !has("--force") {
        let running = running_old();
        if !running.is_empty() {
            eprintln!(
                "Qanuvi is still running ({}). Quit it (tray, Quit) first, or pass --force.",
                running.join(", ")
            );
            std::process::exit(2);
        }
    }

    let home = PathBuf::from(
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default(),
    );
    let (from, to, webview) = match (val("--from"), val("--to")) {
        (Some(f), Some(t)) => (f, t, None),
        _ if has("--master") => master_dirs(&home),
        _ => app_dirs(&home),
    };
    println!("data: {} -> {}", from.display(), to.display());
    if !from.is_dir() {
        println!("nothing at {} (no Qanuvi data here)", from.display());
    } else {
        move_data(&mut run, &from, &to, !has("--no-projects"));
    }
    if let Some((wf, wt)) = webview.filter(|(wf, _)| wf.is_dir()) {
        let what = format!(
            "copy the window's storage {} -> {}",
            wf.display(),
            wt.display()
        );
        if wt.exists() {
            println!("skip: {} exists already", wt.display());
        } else {
            run.step(what, || copy_dir(&wf, &wt));
        }
    }
    let mem = home.join(format!(".{OLD}-memory"));
    if mem.is_dir() {
        let to_mem = home.join(format!(".{NEW}-memory"));
        if to_mem.exists() {
            println!("skip: {} exists already", to_mem.display());
        } else {
            run.step(
                format!("rename {} -> {}", mem.display(), to_mem.display()),
                || std::fs::rename(&mem, &to_mem).map_err(|e| e.to_string()),
            );
        }
    }
    if !has("--no-secrets") {
        secrets(&mut run, has("--drop-old"));
    }
    println!(
        "{} step(s){}",
        run.steps,
        if run.go {
            "."
        } else {
            ". Nothing changed; run again with --go to move."
        }
    );
}

/// The window app's folders: (data, its copy, the window's storage old -> new on Windows).
#[allow(clippy::type_complexity)]
fn app_dirs(home: &Path) -> (PathBuf, PathBuf, Option<(PathBuf, PathBuf)>) {
    let id = |n: &str| format!("dev.{n}.desktop");
    if cfg!(windows) {
        let roaming = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
        (
            roaming.join(id(OLD)),
            roaming.join(id(NEW)),
            Some((local.join(id(OLD)), local.join(id(NEW)))),
        )
    } else if cfg!(target_os = "macos") {
        let base = home.join("Library/Application Support");
        let kit = home.join("Library/WebKit");
        (
            base.join(id(OLD)),
            base.join(id(NEW)),
            Some((kit.join(id(OLD)), kit.join(id(NEW)))),
        )
    } else {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        (base.join(id(OLD)), base.join(id(NEW)), None)
    }
}

/// A master without a window: `%APPDATA%\qanuvi-master` or `~/.local/share/qanuvi`.
#[allow(clippy::type_complexity)]
fn master_dirs(home: &Path) -> (PathBuf, PathBuf, Option<(PathBuf, PathBuf)>) {
    if cfg!(windows) {
        let roaming = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
        (
            roaming.join(format!("{OLD}-master")),
            roaming.join(format!("{NEW}-master")),
            None,
        )
    } else {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        (base.join(OLD), base.join(NEW), None)
    }
}

fn move_data(run: &mut Run, from: &Path, to: &Path, projects: bool) {
    if to.exists()
        && std::fs::read_dir(to)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        println!(
            "skip the copy: {} has data already (a Jagnar that ran before?)",
            to.display()
        );
    } else {
        run.step(
            format!("copy {} -> {}", from.display(), to.display()),
            || copy_dir(from, to),
        );
    }
    // A data folder moved elsewhere (data-location.json): its files are named and rewritten there too.
    let mut places = vec![to.to_path_buf()];
    if let Some(dir) = std::fs::read_to_string(from.join("data-location.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("dir").and_then(|d| d.as_str()).map(PathBuf::from))
    {
        println!("the data lives in {} (data-location.json)", dir.display());
        places.push(dir);
    }
    let names = if run.go {
        places.clone()
    } else {
        vec![from.to_path_buf()]
    };
    for (i, place) in places.iter().enumerate() {
        // In a dry run the copy does not exist yet: the names are read from the old folder.
        let look = names.get(i).cloned().unwrap_or_else(|| place.clone());
        for entry in std::fs::read_dir(&look).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.to_lowercase().contains(OLD) {
                let new_name = name.replace(OLD, NEW).replace("Qanuvi", "Jagnar");
                let (a, b) = (place.join(&name), place.join(&new_name));
                run.step(format!("rename {} -> {new_name}", a.display()), || {
                    std::fs::rename(&a, &b).map_err(|e| e.to_string())
                });
            }
        }
        for entry in std::fs::read_dir(&look).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            if name.ends_with(".json") && REWRITE.iter().any(|(o, _)| text.contains(o)) {
                let file = place.join(name.replace(OLD, NEW));
                run.step(
                    format!("rewrite the addresses in {}", file.display()),
                    || {
                        let mut t = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                        for (o, n) in REWRITE {
                            t = t.replace(o, n);
                        }
                        std::fs::write(&file, t).map_err(|e| e.to_string())
                    },
                );
            }
        }
    }
    let db_old = from.join(format!("{OLD}.db"));
    if db_old.is_file() {
        let db = to.join(format!("{NEW}.db"));
        run.step(
            format!("rewrite the addresses in the settings of {}", db.display()),
            || rewrite_db(&db),
        );
        for project in project_paths(&db_old).into_iter().filter(|_| projects) {
            let (a, b) = (
                project.join(format!(".{OLD}")),
                project.join(format!(".{NEW}")),
            );
            if a.is_dir() && !b.exists() {
                run.step(format!("rename {} -> .{NEW}", a.display()), || {
                    std::fs::rename(&a, &b).map_err(|e| e.to_string())
                });
            }
        }
    }
}

fn rewrite_db(db: &Path) -> Result<(), String> {
    let conn = rusqlite::Connection::open(db).map_err(|e| e.to_string())?;
    for table in ["settings", "servers"] {
        let cols: Vec<String> = {
            let mut st = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .map_err(|e| e.to_string())?;
            st.query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                .map_err(|e| e.to_string())?
                .flatten()
                .filter(|(_, ty)| ty.eq_ignore_ascii_case("TEXT"))
                .map(|(n, _)| n)
                .collect()
        };
        for col in cols {
            for (o, n) in REWRITE.iter().chain(IDS) {
                conn.execute(
                    &format!("UPDATE {table} SET {col} = replace({col}, ?1, ?2)"),
                    [o, n],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    // The app's own names stored as values: the built-in agent and the "changes" source of a project. Text the
    // owner wrote (chats, plans, memory) keeps the old name.
    for (sql, o, n) in [
        (
            "UPDATE projects SET settings = replace(settings, ?1, ?2)",
            r#""changes_from":"qanuvi""#,
            r#""changes_from":"jagnar""#,
        ),
        (
            "UPDATE sessions SET agent = ?2 WHERE agent = ?1",
            "qanuvi",
            "jagnar",
        ),
    ] {
        conn.execute(sql, [o, n]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The app's own identifiers inside settings and servers JSON (not addresses): the built-in agent's settings key
/// and the master program a server runs.
const IDS: &[(&str, &str)] = &[
    (r#""qanuvi":{"#, r#""jagnar":{"#),
    (r#""agent":"qanuvi""#, r#""agent":"jagnar""#),
    (
        r#""program":"qanuvi-master""#,
        r#""program":"jagnar-master""#,
    ),
];

fn project_paths(db: &Path) -> Vec<PathBuf> {
    let Ok(conn) =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Vec::new();
    };
    let Ok(mut st) = conn.prepare("SELECT path FROM projects") else {
        return Vec::new();
    };
    st.query_map([], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().map(PathBuf::from).collect())
        .unwrap_or_default()
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let (a, b) = (entry.path(), to.join(entry.file_name()));
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if ty.is_dir() {
            copy_dir(&a, &b)?;
        } else if ty.is_file() {
            std::fs::copy(&a, &b).map_err(|e| format!("{}: {e}", a.display()))?;
        }
    }
    Ok(())
}

/// The names of Qanuvi's programs that are running.
fn running_old() -> Vec<String> {
    let out = if cfg!(windows) {
        std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .output()
    } else {
        std::process::Command::new("ps")
            .args(["-eo", "comm"])
            .output()
    };
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut seen: Vec<String> = text
        .lines()
        .filter_map(|l| l.split(',').next())
        .map(|n| n.trim_matches('"').trim().to_string())
        .filter(|n| n.to_lowercase().starts_with(OLD))
        .collect();
    seen.sort();
    seen.dedup();
    seen
}

/// Secrets: every item of service "Qanuvi" in the system's store, copied to "Jagnar" (an item there already is kept).
fn secrets(run: &mut Run, drop_old: bool) {
    let keys = match old_secret_keys() {
        Ok(k) => k,
        Err(e) => {
            println!("secrets: {e}");
            return;
        }
    };
    if keys.is_empty() {
        println!("secrets: none in the system's store under Qanuvi");
    }
    for key in keys {
        // Names may carry the old site (`account:https://qanuvi.com`): Jagnar looks under the new one.
        let mut new_key = key.clone();
        for (o, n) in REWRITE {
            new_key = new_key.replace(o, n);
        }
        run.step(
            format!("copy the secret {key:?} to Jagnar as {new_key:?}"),
            || {
                let old = keyring::Entry::new("Qanuvi", &key).map_err(|e| e.to_string())?;
                let new = keyring::Entry::new("Jagnar", &new_key).map_err(|e| e.to_string())?;
                if new.get_password().is_ok() {
                    return Ok(());
                }
                let v = old.get_password().map_err(|e| e.to_string())?;
                new.set_password(&v).map_err(|e| e.to_string())
            },
        );
        if drop_old {
            run.step(format!("delete the old secret {key:?} (Qanuvi)"), || {
                let old = keyring::Entry::new("Qanuvi", &key).map_err(|e| e.to_string())?;
                let new = keyring::Entry::new("Jagnar", &new_key).map_err(|e| e.to_string())?;
                let (o, n) = (
                    old.get_password().map_err(|e| e.to_string())?,
                    new.get_password().map_err(|e| e.to_string())?,
                );
                if o != n {
                    return Err("the Jagnar copy differs; kept".into());
                }
                old.delete_credential().map_err(|e| e.to_string())
            });
        }
    }
}

#[cfg(windows)]
fn old_secret_keys() -> Result<Vec<String>, String> {
    use windows_sys::Win32::Security::Credentials::{CREDENTIALW, CredEnumerateW, CredFree};
    let filter: Vec<u16> = "*.Qanuvi\0".encode_utf16().collect();
    let mut count = 0u32;
    let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: the filter is NUL-ended; the list is freed with CredFree below.
    let ok = unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut list) };
    if ok == 0 {
        return Ok(Vec::new());
    }
    let mut keys = Vec::new();
    for i in 0..count as usize {
        // SAFETY: CredEnumerateW gave `count` valid pointers.
        let target = unsafe {
            let c = *list.add(i);
            let p = (*c).TargetName;
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        };
        if let Some(k) = target.strip_suffix(".Qanuvi") {
            keys.push(k.to_string());
        }
    }
    // SAFETY: the list came from CredEnumerateW.
    unsafe { CredFree(list as *const _) };
    Ok(keys)
}

#[cfg(target_os = "linux")]
fn old_secret_keys() -> Result<Vec<String>, String> {
    use dbus_secret_service::{EncryptionType, SecretService};
    let ss = SecretService::connect(EncryptionType::Dh)
        .map_err(|e| format!("the Secret Service: {e}"))?;
    let found = ss
        .search_items(std::collections::HashMap::from([("service", "Qanuvi")]))
        .map_err(|e| e.to_string())?;
    let mut keys = Vec::new();
    for item in found.unlocked.iter().chain(found.locked.iter()) {
        if let Some(u) = item
            .get_attributes()
            .ok()
            .and_then(|a| a.get("username").cloned())
        {
            keys.push(u);
        }
    }
    keys.sort();
    keys.dedup();
    Ok(keys)
}

#[cfg(target_os = "macos")]
fn old_secret_keys() -> Result<Vec<String>, String> {
    // A Mac keeps Jagnar's secrets in the data folder's file (mk1), which moved and was renamed with it.
    Ok(Vec::new())
}
