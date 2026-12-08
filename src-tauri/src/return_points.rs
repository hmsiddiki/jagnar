//! Return points (owner, 2026-12-02): before every plan run Jagnar keeps the project as it was, so the owner can put
//! it back in one action after the run. The files come from Jagnar's own snapshot (git not needed); the database,
//! when the project has one Jagnar can find (its login in the project's own config), is dumped next to it. A rewind
//! puts the files back (added files are moved aside, never deleted) and loads the dump; the database as it was just
//! before the rewind is dumped first, so a rewind loses nothing. The last few points per project are kept.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Return points kept per project; older ones are removed (and their snapshots may be pruned).
pub const KEEP_PER_PROJECT: usize = 5;

/// A database login found in the project's own files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbLogin {
    /// "mysql" (MySQL or MariaDB) or "sqlite".
    pub kind: String,
    pub host: String,
    pub port: String,
    pub name: String,
    pub user: String,
    pub pass: String,
    /// The SQLite file (from the project folder), for kind "sqlite".
    pub file: String,
    /// The project file the login came from ("config.php", ".env", "wp-config.php").
    pub from: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDb {
    pub kind: String,
    pub name: String,
    pub from: String,
    /// The dump (or the SQLite copy) in the point's folder.
    pub file: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub run_id: String,
    pub root: String,
    pub plan_file: String,
    pub at: u64,
    pub snapshot: String,
    #[serde(default)]
    pub also: Vec<String>,
    /// The files as the run left them (taken when the run ended), to tell what changed after the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db: Option<SavedDb>,
    /// Why the database was not saved, when the project has one Jagnar found but could not dump.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub db_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewound_at: Option<u64>,
}

/// What the plan screen shows for a run's return point.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub at: u64,
    pub files: bool,
    /// The database name, when it was saved.
    pub db: String,
    pub db_note: String,
    pub rewound_at: Option<u64>,
}

/// What a rewind did, or (with `asked`) why it waits for a yes first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rewound {
    /// Files changed after the run ended: nothing was done; the owner is asked first.
    pub asked: Vec<String>,
    pub done: bool,
    pub restored: Vec<String>,
    pub removed: Vec<String>,
    pub kept: Vec<String>,
    pub moved_to: String,
    /// What happened to the database, in plain words ("" when the point has none).
    pub db: String,
    /// The whole outcome in one or two plain sentences.
    pub said: String,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn dir() -> PathBuf {
    crate::paths::data_dir().join("return-points")
}

fn point_dir(run_id: &str) -> Result<PathBuf, String> {
    if run_id.is_empty()
        || !run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Unknown run.".into());
    }
    Ok(dir().join(run_id))
}

fn same_root(a: &str, b: &Path) -> bool {
    let b = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
    norm(a) == norm(&b.to_string_lossy())
}

pub fn load(run_id: &str) -> Option<Point> {
    let text = std::fs::read_to_string(point_dir(run_id).ok()?.join("point.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn store(p: &Point) -> Result<(), String> {
    let d = point_dir(&p.run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?;
    std::fs::write(d.join("point.json"), json).map_err(|e| e.to_string())
}

// ---------- Finding the project's database ----------

fn unquote(v: &str) -> String {
    let v = v.trim();
    let v = v.split(" #").next().unwrap_or(v).trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

fn split_host(host: &str) -> (String, String) {
    match host.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), p.to_string())
        }
        _ => (host.to_string(), String::new()),
    }
}

/// A PHP string in single or double quotes, escapes allowed; its text is group N or N+1 (see `php_value`).
const VALUE: &str = r#"(?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)")"#;

fn php_value(c: &regex::Captures, first: usize) -> String {
    let raw = c
        .get(first)
        .or_else(|| c.get(first + 1))
        .map_or("", |m| m.as_str());
    let mut out = String::new();
    let mut it = raw.chars();
    while let Some(ch) = it.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match it.next() {
            Some(n @ ('\\' | '\'' | '"')) => out.push(n),
            Some(n) => {
                out.push('\\');
                out.push(n);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// A Qlopy config.php: `'db_name' => '...'` pairs.
fn from_qlopy(text: &str) -> Option<DbLogin> {
    let re = regex::Regex::new(&format!(
        r#"['"]db_(host|name|user|pass|port)['"]\s*=>\s*{VALUE}"#
    ))
    .ok()?;
    let mut l = DbLogin {
        kind: "mysql".into(),
        from: "config.php".into(),
        ..Default::default()
    };
    for c in re.captures_iter(text) {
        let v = php_value(&c, 2);
        match &c[1] {
            "host" => l.host = v,
            "name" => l.name = v,
            "user" => l.user = v,
            "pass" => l.pass = v,
            _ => l.port = v,
        }
    }
    if l.port.is_empty() {
        (l.host, l.port) = split_host(&l.host);
    }
    (!l.name.is_empty()).then_some(l)
}

/// A WordPress wp-config.php: `define('DB_NAME', '...')`.
fn from_wordpress(text: &str) -> Option<DbLogin> {
    let re = regex::Regex::new(&format!(
        r#"define\s*\(\s*['"]DB_(NAME|USER|PASSWORD|HOST)['"]\s*,\s*{VALUE}"#
    ))
    .ok()?;
    let mut l = DbLogin {
        kind: "mysql".into(),
        from: "wp-config.php".into(),
        ..Default::default()
    };
    for c in re.captures_iter(text) {
        let v = php_value(&c, 2);
        match &c[1] {
            "NAME" => l.name = v,
            "USER" => l.user = v,
            "PASSWORD" => l.pass = v,
            _ => (l.host, l.port) = split_host(&v),
        }
    }
    (!l.name.is_empty()).then_some(l)
}

/// A .env (Laravel and the like): DB_CONNECTION, DB_HOST, DB_PORT, DB_DATABASE, DB_USERNAME, DB_PASSWORD.
fn from_env(text: &str, root: &Path) -> Option<DbLogin> {
    let mut l = DbLogin {
        from: ".env".into(),
        ..Default::default()
    };
    let mut conn = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = unquote(v);
        match k.trim() {
            "DB_CONNECTION" => conn = v.to_lowercase(),
            "DB_HOST" => l.host = v,
            "DB_PORT" => l.port = v,
            "DB_DATABASE" => l.name = v,
            "DB_USERNAME" => l.user = v,
            "DB_PASSWORD" => l.pass = v,
            _ => {}
        }
    }
    match conn.as_str() {
        "mysql" | "mariadb" if !l.name.is_empty() => {
            l.kind = "mysql".into();
            Some(l)
        }
        "sqlite" => {
            let rel = if l.name.is_empty() {
                "database/database.sqlite".to_string()
            } else {
                l.name.clone()
            };
            let full = if Path::new(&rel).is_absolute() {
                PathBuf::from(&rel)
            } else {
                root.join(&rel)
            };
            if !full.is_file() {
                return None;
            }
            l.kind = "sqlite".into();
            l.file = full.to_string_lossy().to_string();
            l.name = full
                .file_name()
                .map_or(rel, |n| n.to_string_lossy().to_string());
            Some(l)
        }
        _ => None,
    }
}

/// The project's database, from its own config files; None when it has none Jagnar knows how to read.
pub fn find_db(root: &Path) -> Option<DbLogin> {
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    if let Some(t) = read(".env")
        && let Some(l) = from_env(&t, root)
    {
        return Some(l);
    }
    if let Some(t) = read("wp-config.php")
        && let Some(l) = from_wordpress(&t)
    {
        return Some(l);
    }
    if let Some(t) = read("config.php")
        && let Some(l) = from_qlopy(&t)
    {
        return Some(l);
    }
    None
}

// ---------- The database tools ----------

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Folders a MySQL/MariaDB client may be in: PATH, the bin folders beside a PATH folder's parent (a WAMP-like stack
/// keeps php/ on PATH and mariadb/bin next to it), and the usual install places.
fn tool_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path: Vec<PathBuf> = std::env::split_paths(&path).collect();
    out.extend(on_path.iter().cloned());
    for p in &on_path {
        if let Some(parent) = p.parent() {
            for sub in ["mariadb/bin", "mysql/bin", "MariaDB/bin", "MySQL/bin"] {
                out.push(parent.join(sub));
            }
        }
    }
    for fixed in [
        "C:/xampp/mysql/bin",
        "C:/wamp64/bin/mysql",
        "C:/laragon/bin/mysql",
        "C:/Program Files/MariaDB",
        "C:/Program Files/MySQL",
        "/usr/bin",
        "/usr/local/bin",
        "/usr/local/mysql/bin",
        "/opt/homebrew/bin",
        "/Applications/MAMP/Library/bin",
    ] {
        let d = PathBuf::from(fixed);
        out.push(d.clone());
        // Versioned folders: C:/laragon/bin/mysql/mysql-8.0/bin, C:/Program Files/MariaDB 11.4/bin.
        if let Some(parent) = d.parent()
            && let Ok(rd) = std::fs::read_dir(parent)
        {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.contains("mysql") || n.contains("mariadb") {
                    out.push(e.path().join("bin"));
                    for inner in std::fs::read_dir(e.path()).into_iter().flatten().flatten() {
                        out.push(inner.path().join("bin"));
                    }
                }
            }
        }
    }
    out
}

/// The dump tool and the client beside it (MariaDB's names first).
fn tools() -> Option<(PathBuf, PathBuf)> {
    for d in tool_dirs() {
        for (dump, client) in [("mariadb-dump", "mariadb"), ("mysqldump", "mysql")] {
            let (a, b) = (d.join(exe(dump)), d.join(exe(client)));
            if a.is_file() && b.is_file() {
                return Some((a, b));
            }
        }
    }
    None
}

/// The password goes in an option file (never on the command line); removed after the call.
fn option_file(at: &Path, l: &DbLogin) -> Result<PathBuf, String> {
    let f = at.join(format!("login-{}.cnf", std::process::id()));
    let pass = l.pass.replace('\\', "\\\\").replace('"', "\\\"");
    std::fs::write(&f, format!("[client]\npassword=\"{pass}\"\n")).map_err(|e| e.to_string())?;
    Ok(f)
}

fn login_args(cmd: &mut Command, opt: &Path, l: &DbLogin) {
    cmd.arg(format!("--defaults-extra-file={}", opt.to_string_lossy()));
    if !l.host.is_empty() {
        cmd.arg(format!("--host={}", l.host));
    }
    if !l.port.is_empty() {
        cmd.arg(format!("--port={}", l.port));
    }
    if !l.user.is_empty() {
        cmd.arg(format!("--user={}", l.user));
    }
}

fn first_line(b: &[u8]) -> String {
    String::from_utf8_lossy(b)
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Dumps the database into `to` (a whole-database dump that drops and makes the database again when loaded).
fn dump(l: &DbLogin, to: &Path) -> Result<u64, String> {
    dump_as(l, to, true)
}

/// `whole`: with DROP/CREATE DATABASE and USE (loads back into the same name); else only the tables, so the dump
/// loads into any database (copy-first). Never with the dump date, so two dumps of the same data are the same text.
pub(crate) fn dump_as(l: &DbLogin, to: &Path, whole: bool) -> Result<u64, String> {
    if l.kind == "sqlite" {
        return std::fs::copy(&l.file, to).map_err(|e| e.to_string());
    }
    let (dump, _) = tools().ok_or("no mysqldump or mariadb-dump was found on this machine")?;
    let at = to.parent().ok_or("no folder")?;
    let opt = option_file(at, l)?;
    let run = |extra: &[&str]| {
        let mut cmd = Command::new(&dump);
        login_args(&mut cmd, &opt, l);
        cmd.args([
            "--single-transaction",
            "--skip-lock-tables",
            "--skip-dump-date",
        ])
        .args(extra)
        .arg(format!("--result-file={}", to.to_string_lossy()));
        if whole {
            cmd.args(["--add-drop-database", "--databases", &l.name]);
        } else {
            cmd.arg(&l.name);
        }
        cmd.stdin(Stdio::null());
        crate::agent::no_window(&mut cmd);
        cmd.output()
    };
    // Routines, triggers and events need rights a project login may lack: tried with them first, then without.
    let mut out = run(&["--routines", "--triggers", "--events"]);
    if out.as_ref().is_ok_and(|o| !o.status.success()) {
        out = run(&["--triggers"]);
    }
    let _ = std::fs::remove_file(&opt);
    let out = out.map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = std::fs::remove_file(to);
        return Err(first_line(&out.stderr));
    }
    std::fs::metadata(to)
        .map(|m| m.len())
        .map_err(|e| e.to_string())
}

/// Loads a dump made by `dump` (or puts the SQLite copy back).
fn load_dump(l: &DbLogin, from: &Path) -> Result<(), String> {
    load_as(l, from, None)
}

/// Runs SQL text with the login (no database chosen first).
pub(crate) fn run_sql(l: &DbLogin, at: &Path, text: &str) -> Result<(), String> {
    let f = at.join(format!("q-{}.sql", std::process::id()));
    std::fs::write(&f, text).map_err(|e| e.to_string())?;
    let out = load_as(l, &f, None);
    let _ = std::fs::remove_file(&f);
    out
}

/// Loads SQL from `from`; with `into`, into that database (a tables-only dump from `dump_as(.., false)`).
pub(crate) fn load_as(l: &DbLogin, from: &Path, into: Option<&str>) -> Result<(), String> {
    if l.kind == "sqlite" {
        return std::fs::copy(from, &l.file)
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let (_, client) = tools().ok_or("no mysql or mariadb client was found on this machine")?;
    let at = from.parent().ok_or("no folder")?;
    let opt = option_file(at, l)?;
    let input = std::fs::File::open(from).map_err(|e| e.to_string());
    let out = input.and_then(|input| {
        let mut cmd = Command::new(&client);
        login_args(&mut cmd, &opt, l);
        if let Some(db) = into {
            cmd.arg(db);
        }
        cmd.stdin(Stdio::from(input));
        crate::agent::no_window(&mut cmd);
        cmd.output().map_err(|e| e.to_string())
    });
    let _ = std::fs::remove_file(&opt);
    let out = out?;
    if out.status.success() {
        Ok(())
    } else {
        Err(first_line(&out.stderr))
    }
}

// ---------- Saving, telling and rewinding ----------

fn plan_logs_skip(plan_file: &str) -> impl Fn(&str) -> bool {
    // The run's own record (its log folder) stays; the plan file itself goes back with the rest, so a new run does
    // its steps again.
    let logs = crate::plan::guidance::log_dir(plan_file);
    move |p: &str| p.replace('\\', "/").starts_with(&format!("{logs}/"))
}

/// Keeps the last KEEP_PER_PROJECT points of `root`'s project and pins their snapshots. One at a time: the pin list
/// is the whole list, so two runs closing together could otherwise write back a pin the other had just let go (a
/// baseline test failed that way under load, 2026-12-05).
fn prune(root: &Path) {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut all: Vec<Point> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| load(&e.file_name().to_string_lossy()))
        .collect();
    let mut mine: Vec<&Point> = all.iter().filter(|p| same_root(&p.root, root)).collect();
    mine.sort_by_key(|p| std::cmp::Reverse(p.at));
    let old: BTreeSet<String> = mine
        .iter()
        .skip(KEEP_PER_PROJECT)
        .map(|p| p.run_id.clone())
        .collect();
    for id in &old {
        if let Ok(d) = point_dir(id) {
            let _ = std::fs::remove_dir_all(d);
        }
    }
    all.retain(|p| !old.contains(&p.run_id));
    let pins: BTreeSet<String> = all
        .iter()
        .flat_map(|p| std::iter::once(p.snapshot.clone()).chain(p.end_snapshot.clone()))
        .collect();
    let _ = crate::snapshots::set_pinned(&pins);
}

/// Saves the return point of run `run_id`: its start snapshot (already taken) and the database. Answers the point;
/// a database that could not be dumped is said in `db_note`, the files are kept anyway.
pub fn save(
    root: &Path,
    run_id: &str,
    plan_file: &str,
    snapshot: &str,
    also: &[String],
) -> Result<Point, String> {
    let d = point_dir(run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let canon = root.canonicalize().map_err(|e| e.to_string())?;
    let mut p = Point {
        run_id: run_id.into(),
        root: canon.to_string_lossy().to_string(),
        plan_file: plan_file.into(),
        at: now_secs(),
        snapshot: snapshot.into(),
        also: also.to_vec(),
        ..Default::default()
    };
    if let Some(l) = find_db(&canon) {
        let file = if l.kind == "sqlite" {
            "db.sqlite"
        } else {
            "db.sql"
        };
        match dump(&l, &d.join(file)) {
            Ok(bytes) => {
                p.db = Some(SavedDb {
                    kind: l.kind.clone(),
                    name: l.name.clone(),
                    from: l.from.clone(),
                    file: file.into(),
                    bytes,
                })
            }
            Err(e) => {
                p.db_note = format!(
                    "the database {} (from {}) could not be saved: {e}",
                    l.name, l.from
                )
            }
        }
    }
    store(&p)?;
    prune(&canon);
    Ok(p)
}

/// The run ended: the files as it left them are recorded, so a rewind can tell what changed after it.
pub fn close(root: &Path, run_id: &str) -> Result<(), String> {
    close_outside(run_id)?;
    let Some(mut p) = load(run_id) else {
        return Ok(());
    };
    let t = crate::snapshots::take(root, &p.also)?;
    p.end_snapshot = Some(t.id);
    store(&p)?;
    prune(root);
    Ok(())
}

pub fn info(run_id: &str) -> Option<Info> {
    let p = load(run_id)?;
    Some(Info {
        at: p.at,
        files: crate::snapshots::exists(&p.snapshot),
        db: p.db.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
        db_note: p.db_note.clone(),
        rewound_at: p.rewound_at,
    })
}

/// One plain line for the run's decisions.
pub fn said(p: &Point) -> String {
    match (&p.db, p.db_note.is_empty()) {
        (Some(db), _) => format!(
            "the project's files and its database {} are saved; \"Rewind to before this run\" puts both back",
            db.name
        ),
        (None, false) => format!(
            "the project's files are saved; \"Rewind to before this run\" puts them back. Not the database: {}",
            p.db_note
        ),
        (None, true) => {
            "the project's files are saved; \"Rewind to before this run\" puts them back".into()
        }
    }
}

/// Puts the project back as it was before run `run_id`. Without `force`, files changed after the run ended (by the
/// owner, not the run) are named in `asked` and nothing is done.
pub fn rewind(root: &Path, run_id: &str, force: bool) -> Result<Rewound, String> {
    let mut p =
        load(run_id).ok_or("This run has no return point (it is older than the last few runs).")?;
    if !same_root(&p.root, root) {
        return Err("That return point belongs to another project.".into());
    }
    if !crate::snapshots::exists(&p.snapshot) {
        return Err("The files of this return point are gone (the data folder moved?).".into());
    }
    let logs = plan_logs_skip(&p.plan_file);
    // A SQLite database goes back from the point's own copy, not from the file snapshot.
    let db_file = find_db(root)
        .filter(|l| l.kind == "sqlite")
        .map(|l| l.file.replace('\\', "/").to_lowercase());
    let canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let skip = |rel: &str| {
        logs(rel)
            || db_file.as_ref().is_some_and(|f| {
                let full = canon
                    .join(rel)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_lowercase();
                let plain = root
                    .join(rel)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_lowercase();
                *f == full || *f == plain
            })
    };
    if !force {
        let mut asked: Vec<String> = match &p.end_snapshot {
            Some(end) => crate::snapshots::changes(root, end, &p.also, false, &skip)?
                .changes
                .into_iter()
                .map(|c| c.path)
                .collect(),
            None => vec![],
        };
        asked.extend(outside_changed_after(run_id));
        if !asked.is_empty() {
            return Ok(Rewound {
                asked,
                ..Default::default()
            });
        }
    }
    let d = point_dir(run_id)?;
    // The database first: when it fails, the files are left alone too.
    let mut db_said = String::new();
    if let Some(db) = &p.db {
        let l = find_db(root)
            .filter(|l| l.kind == db.kind && l.name == db.name)
            .ok_or(format!(
                "The project's config no longer names the database {}, so it was not put back and nothing changed.",
                db.name
            ))?;
        let keep = d.join(format!(
            "before-rewind-{}.{}",
            now_secs(),
            if l.kind == "sqlite" { "sqlite" } else { "sql" }
        ));
        dump(&l, &keep).map_err(|e| {
            format!("The database as it is now could not be kept first ({e}), so nothing changed.")
        })?;
        load_dump(&l, &d.join(&db.file)).map_err(|e| {
            format!("The database could not be put back ({e}); the files were not changed.")
        })?;
        db_said = format!(
            "the database {} is back as it was (as it was just now is kept in {})",
            db.name,
            keep.to_string_lossy()
        );
    }
    let u = crate::snapshots::undo(root, &p.snapshot, &p.also, &skip)?;
    let out = undo_outside(run_id)?;
    p.rewound_at = Some(now_secs());
    store(&p)?;
    let n = u.restored.len() + u.removed.len();
    let mut said = if n == 0 {
        "No file needed to go back".to_string()
    } else {
        format!("{n} file{} put back", if n == 1 { "" } else { "s" })
    };
    if !u.moved_to.is_empty() {
        said.push_str(&format!("; files the run added are kept in {}", u.moved_to));
    }
    if !u.kept.is_empty() {
        said.push_str(&format!(
            "; not put back (too large to keep): {}",
            u.kept.join(", ")
        ));
    }
    let m = out.restored.len() + out.removed.len();
    if m > 0 {
        said.push_str(&format!(
            "; {m} file{} outside the project put back",
            if m == 1 { "" } else { "s" }
        ));
        if !out.moved_to.is_empty() {
            said.push_str(&format!(
                " (as they were just now, and files the run made there, are kept in {})",
                out.moved_to
            ));
        }
    }
    if !out.kept.is_empty() {
        said.push_str(&format!(
            "; not put back outside the project (too large to keep, or could not be moved): {}",
            out.kept.join(", ")
        ));
    }
    if !db_said.is_empty() {
        said.push_str(&format!("; {db_said}"));
    } else if !p.db_note.is_empty() {
        said.push_str(&format!("; {}", p.db_note));
    }
    said.push('.');
    Ok(Rewound {
        asked: vec![],
        done: true,
        restored: u.restored.into_iter().chain(out.restored).collect(),
        removed: u.removed.into_iter().chain(out.removed).collect(),
        kept: u.kept.into_iter().chain(out.kept).collect(),
        moved_to: u.moved_to,
        db: db_said,
        said,
    })
}

// ---------- Files outside the project ----------

/// A file outside the project the run changed (Auto lets a step write outside it): its original is kept beside the
/// return point so a rewind can put it back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outside {
    pub path: String,
    /// The kept original in the point's `outside` folder; None when the run made the file (or it was too large).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
    /// The file existed but was too large to keep: a rewind cannot put it back.
    #[serde(default)]
    pub too_large: bool,
    /// The file's content as the run left it (a hash; "" = absent), taken when the run ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

/// Outside originals larger than this are not copied (named instead).
pub const OUTSIDE_KEEP_MAX: u64 = 64 * 1024 * 1024;

fn outside_list(run_id: &str) -> Vec<Outside> {
    point_dir(run_id)
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join("outside.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn outside_store(run_id: &str, list: &[Outside]) -> Result<(), String> {
    let d = point_dir(run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(d.join("outside.json"), json).map_err(|e| e.to_string())
}

/// The files outside the project run `run_id` changed, in order.
pub fn outside(run_id: &str) -> Vec<Outside> {
    outside_list(run_id)
}

/// A content mark for a file: "" when absent, "dir" for a folder, else size + hash.
fn mark(p: &Path) -> String {
    use std::hash::{Hash, Hasher};
    match std::fs::metadata(p) {
        Err(_) => String::new(),
        Ok(m) if m.is_dir() => "dir".into(),
        Ok(m) => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            match std::fs::read(p) {
                Ok(b) => b.hash(&mut h),
                Err(_) => m.modified().ok().hash(&mut h),
            }
            format!("{}:{:x}", m.len(), h.finish())
        }
    }
}

/// Before the run writes `path` outside the project: its original is kept (once per path per run). An existing
/// folder is left alone (writing into it touches files the gate names on their own). Answers what was done, for the
/// timeline ("kept the original", "a new file").
pub fn keep_outside(run_id: &str, path: &Path) -> Result<String, String> {
    let d = point_dir(run_id)?;
    let mut list = outside_list(run_id);
    let key = path.to_string_lossy().to_string();
    if list.iter().any(|o| o.path == key) {
        return Ok("already kept".into());
    }
    let mut o = Outside {
        path: key,
        ..Default::default()
    };
    let said = match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => return Ok("an existing folder".into()),
        Ok(m) if m.len() > OUTSIDE_KEEP_MAX => {
            o.too_large = true;
            "too large to keep; a rewind cannot put it back".to_string()
        }
        Ok(_) => {
            let dir = d.join("outside");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let name = format!("{}", list.len() + 1);
            std::fs::copy(path, dir.join(&name)).map_err(|e| {
                format!("the original of {} could not be kept: {e}", path.display())
            })?;
            o.kept = Some(name);
            "kept the original".to_string()
        }
        Err(_) => "a new file".to_string(),
    };
    list.push(o);
    outside_store(run_id, &list)?;
    Ok(said)
}

/// The run ended: the outside files as it left them are marked, so a rewind can tell what changed after it.
fn close_outside(run_id: &str) -> Result<(), String> {
    let mut list = outside_list(run_id);
    if list.is_empty() {
        return Ok(());
    }
    for o in &mut list {
        o.end = Some(mark(Path::new(&o.path)));
    }
    outside_store(run_id, &list)
}

/// Outside files changed again after the run ended (by someone else): a rewind asks first.
fn outside_changed_after(run_id: &str) -> Vec<String> {
    outside_list(run_id)
        .into_iter()
        .filter(|o| {
            o.end
                .as_ref()
                .is_some_and(|e| *e != mark(Path::new(&o.path)))
        })
        .map(|o| o.path)
        .collect()
}

#[derive(Default)]
struct OutsideUndo {
    restored: Vec<String>,
    removed: Vec<String>,
    kept: Vec<String>,
    moved_to: String,
}

/// Puts the outside files back: an original goes back (the file as it is now is kept aside first), a file the run
/// made is moved aside (never deleted).
fn undo_outside(run_id: &str) -> Result<OutsideUndo, String> {
    let list = outside_list(run_id);
    let mut u = OutsideUndo::default();
    if list.is_empty() {
        return Ok(u);
    }
    let d = point_dir(run_id)?;
    let aside = d.join(format!("outside-before-rewind-{}", now_secs()));
    for (i, o) in list.iter().enumerate() {
        let p = Path::new(&o.path);
        let now_there = std::fs::symlink_metadata(p).is_ok();
        let set_aside = |what: &str| -> Result<(), String> {
            std::fs::create_dir_all(&aside).map_err(|e| e.to_string())?;
            let name = format!(
                "{}-{}",
                i + 1,
                p.file_name().map_or("file".into(), |n| n.to_string_lossy())
            );
            std::fs::rename(p, aside.join(&name))
                .or_else(|_| {
                    if p.is_dir() {
                        Err(std::io::Error::other("a folder on another disk"))
                    } else {
                        std::fs::copy(p, aside.join(&name)).and_then(|_| std::fs::remove_file(p))
                    }
                })
                .map_err(|e| format!("{} could not be {what}: {e}", o.path))
        };
        if o.too_large {
            u.kept.push(o.path.clone());
        } else if let Some(k) = &o.kept {
            if mark(p) == mark(&d.join("outside").join(k)) {
                continue;
            }
            if now_there && set_aside("kept aside").is_err() {
                u.kept.push(o.path.clone());
                continue;
            }
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::copy(d.join("outside").join(k), p)
                .map_err(|e| format!("{} could not be put back: {e}", o.path))?;
            u.restored.push(o.path.clone());
        } else if now_there {
            match set_aside("moved aside") {
                Ok(()) => u.removed.push(o.path.clone()),
                Err(_) => u.kept.push(o.path.clone()),
            }
        }
    }
    if aside.exists() {
        u.moved_to = aside.to_string_lossy().to_string();
    }
    Ok(u)
}

#[cfg(test)]
mod tests;
