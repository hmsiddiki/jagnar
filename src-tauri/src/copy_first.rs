//! Copy-first runs (owner, 2026-12-02: an option the check offers, never the default). The run's steps work on a
//! copy of the project beside it (`<folder>-jagnar-copy`, with its own copy of the database), and the work reaches
//! the real project only when every step is done; otherwise the copy is kept and the plan screen offers "Apply
//! anyway" or "Throw the copy away". The copy's config names the copy's database and address (the same site path
//! with the copy's folder), and both are put back to the real names when files and the database are applied. The
//! real project's return point is saved when the run starts, so an applied run can still be rewound.

use crate::return_points::{self as rp, DbLogin};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The marker file in a copy: only a folder with it is ever replaced or removed.
pub const MARKER: &str = ".jagnar-copy";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyState {
    pub run_id: String,
    pub real: String,
    pub copy: String,
    /// Folders followed even where ignore rules leave them out (the plan's folder).
    #[serde(default)]
    pub also: Vec<String>,
    /// Jagnar's snapshot of the copy as it was made.
    pub snapshot: String,
    /// The real database and the copy's ("" when the project has none, or for SQLite in the project folder).
    #[serde(default)]
    pub db_real: String,
    #[serde(default)]
    pub db_copy: String,
    /// The copy's database as it was made, to tell whether the run changed it.
    #[serde(default)]
    pub db_start_hash: String,
    /// Config files whose database name or address were changed for the copy (put back when applied).
    #[serde(default)]
    pub configs: Vec<String>,
    #[serde(default)]
    pub url_real: String,
    #[serde(default)]
    pub url_copy: String,
    /// "working", "kept" (not every step done), "applied" or "thrown".
    pub status: String,
    #[serde(default)]
    pub said: String,
    /// The local web server has an address rule for the real site that the copy's address lacks (empty: none found).
    #[serde(default)]
    pub web_rule: String,
}

/// What the plan screen shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyInfo {
    pub copy: String,
    pub status: String,
    pub said: String,
    pub url: String,
}

fn state_path(run_id: &str) -> PathBuf {
    crate::paths::data_dir()
        .join("return-points")
        .join(run_id)
        .join("copy.json")
}

pub fn load(run_id: &str) -> Option<CopyState> {
    if run_id.is_empty()
        || !run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(state_path(run_id)).ok()?).ok()
}

fn store(c: &CopyState) -> Result<(), String> {
    let p = state_path(&c.run_id);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, serde_json::to_vec_pretty(c).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub fn info(run_id: &str) -> Option<CopyInfo> {
    let c = load(run_id)?;
    Some(CopyInfo {
        copy: c.copy.clone(),
        status: c.status.clone(),
        said: c.said.clone(),
        url: c.url_copy.clone(),
    })
}

/// A canonical path without the Windows verbatim prefix (`\\?\E:\x` becomes `E:\x`).
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Every step of the plan text is done (none open, started or blocked): only then does a copy's work go to the project.
pub fn every_step_ticked(plan: &str) -> bool {
    crate::plan::tasklist::parse_plan(plan)
        .steps
        .iter()
        .all(|s| s.status == crate::plan::tasklist::StepStatus::Done)
}

/// The copy a run of `real` goes on in: copy `id` while it still holds unfinished work ("working": cut off; "kept":
/// stopped with steps left), its folder is there and it is a copy of this project. Marked "working" again.
pub fn going_on(id: &str, real: &Path) -> Option<CopyState> {
    let mut st = unfinished(id, real)?;
    st.status = "working".into();
    store(&st).ok()?;
    Some(st)
}

/// Copy `id` of `real` while it holds unfinished work, unchanged (for the window's check before the run and for
/// sessions that read the copy).
pub fn unfinished(id: &str, real: &Path) -> Option<CopyState> {
    let st = load(id)?;
    let same = |a: &Path, b: &Path| {
        // Canonical both: a Mac's /var is /private/var, and the copy's record keeps the canonical form.
        let canon = |p: &Path| plain(&p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
        let (a, b) = (canon(a), canon(b));
        if cfg!(windows) {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        } else {
            a == b
        }
    };
    (matches!(st.status.as_str(), "working" | "kept")
        && Path::new(&st.copy).join(MARKER).is_file()
        && same(Path::new(&st.real), real))
    .then_some(st)
}

/// Where the copy of `real` goes: beside it, so a local web server serves it the same way.
pub fn copy_path(real: &Path) -> Result<PathBuf, String> {
    let name = real
        .file_name()
        .ok_or("The project folder has no name.")?
        .to_string_lossy()
        .to_string();
    let parent = real
        .parent()
        .ok_or("The project folder has no parent folder.")?;
    Ok(parent.join(format!("{name}-jagnar-copy")))
}

/// The size of what a copy takes (files and bytes), for the check's question.
pub fn measure(real: &Path) -> (u64, u64) {
    let mut files = 0;
    let mut bytes = 0;
    for e in walk(real).flatten() {
        if e.file_type().is_some_and(|t| t.is_file()) {
            files += 1;
            bytes += e.metadata().map_or(0, |m| m.len());
        }
    }
    (files, bytes)
}

/// Everything in the project (ignore rules do not matter for a copy), but not .git or a copy's marker.
fn walk(root: &Path) -> ignore::Walk {
    let mut b = ignore::WalkBuilder::new(root);
    b.standard_filters(false)
        .follow_links(false)
        .filter_entry(|e| e.file_name() != ".git" && e.file_name() != MARKER);
    b.build()
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    for e in walk(from) {
        let e = e.map_err(|e| e.to_string())?;
        let rel = e.path().strip_prefix(from).map_err(|e| e.to_string())?;
        let dest = to.join(rel);
        let Some(t) = e.file_type() else { continue };
        if t.is_dir() {
            std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        } else if t.is_file() {
            std::fs::copy(e.path(), &dest)
                .map_err(|err| format!("{} could not be copied: {err}", rel.to_string_lossy()))?;
        }
    }
    Ok(())
}

/// A copy's database name (MySQL allows 64 characters).
fn copy_db_name(real: &str) -> String {
    let base: String = real.chars().take(52).collect();
    format!("{base}_jagnar_copy")
}

fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The site address in a config text whose path ends with the project's folder, and the copy's.
fn urls(text: &str, real_folder: &str, copy_folder: &str) -> Option<(String, String)> {
    let re = regex::Regex::new(&format!(
        r#"https?://[^'"\s]*?/{}(?:[/'"\s]|$)"#,
        regex::escape(real_folder)
    ))
    .ok()?;
    let m = re.find(text)?.as_str();
    let real = m.trim_end_matches(['/', '\'', '"', ' ', '\n', '\r', '\t']);
    let copy = format!("{}{copy_folder}", &real[..real.len() - real_folder.len()]);
    Some((real.to_string(), copy))
}

/// Puts the copy's database name in place of the real one in the config the login came from.
fn swap_db_name(text: &str, from: &str, l: &DbLogin, to_name: &str) -> String {
    let n = regex::escape(&l.name);
    let pat = match from {
        ".env" => format!(r"(?m)^(DB_DATABASE\s*=\s*['\x22]?){n}(['\x22]?\s*)$"),
        "wp-config.php" => format!(r#"(DB_NAME['"]\s*,\s*['"]){n}(['"])"#),
        _ => format!(r#"(['"]db_name['"]\s*=>\s*['"]){n}(['"])"#),
    };
    match regex::Regex::new(&pat) {
        Ok(re) => re
            .replace(text, |c: &regex::Captures| {
                format!("{}{to_name}{}", &c[1], &c[2])
            })
            .to_string(),
        Err(_) => text.to_string(),
    }
}

fn hash_file(p: &Path) -> String {
    std::fs::read(p)
        .map(|b| crate::files::fingerprint(&b))
        .unwrap_or_default()
}

/// Makes the copy of `real` for run `run_id`: files (not .git), the database under its copy name, the copy's config
/// pointed at both, and a snapshot of the copy as it was made. Answers the state; one plain line in `said`.
pub fn make(real: &Path, run_id: &str, also: &[String]) -> Result<CopyState, String> {
    // Plain paths (no Windows verbatim prefix): the copy's path is the agents' working folder and is shown to the owner.
    let real = plain(&real.canonicalize().map_err(|e| e.to_string())?);
    let copy = copy_path(&real)?;
    if copy.exists() {
        if !copy.join(MARKER).exists() {
            return Err(format!(
                "{} is there already and is not a Jagnar copy, so it was left alone.",
                copy.to_string_lossy()
            ));
        }
        std::fs::remove_dir_all(&copy)
            .map_err(|e| format!("the old copy could not be removed: {e}"))?;
    }
    std::fs::create_dir_all(&copy).map_err(|e| e.to_string())?;
    std::fs::write(
        copy.join(MARKER),
        format!(
            "Jagnar's working copy of {} for one plan run; removed after the run.\n",
            real.to_string_lossy()
        ),
    )
    .map_err(|e| e.to_string())?;
    copy_tree(&real, &copy)?;
    let mut st = CopyState {
        run_id: run_id.into(),
        real: real.to_string_lossy().to_string(),
        copy: copy.to_string_lossy().to_string(),
        also: also.to_vec(),
        status: "working".into(),
        ..Default::default()
    };
    let (real_folder, copy_folder) = (folder_name(&real), folder_name(&copy));
    let point_dir = state_path(run_id)
        .parent()
        .map(Path::to_path_buf)
        .ok_or("no folder")?;
    std::fs::create_dir_all(&point_dir).map_err(|e| e.to_string())?;
    if let Some(l) = rp::find_db(&real) {
        let cfg = copy.join(&l.from);
        let mut text = std::fs::read_to_string(&cfg).map_err(|e| e.to_string())?;
        if let Some((u_real, u_copy)) = urls(&text, &real_folder, &copy_folder) {
            text = text.replace(&u_real, &u_copy);
            st.url_real = u_real;
            st.url_copy = u_copy;
        }
        if l.kind == "mysql" {
            let name = copy_db_name(&l.name);
            let dump = point_dir.join("copy-start.sql");
            rp::dump_as(&l, &dump, false)
                .map_err(|e| format!("the database {} could not be copied: {e}", l.name))?;
            if !st.url_real.is_empty() {
                let t = std::fs::read_to_string(&dump).map_err(|e| e.to_string())?;
                std::fs::write(&dump, t.replace(&st.url_real, &st.url_copy))
                    .map_err(|e| e.to_string())?;
            }
            rp::run_sql(
                &l,
                &point_dir,
                &format!("DROP DATABASE IF EXISTS `{name}`; CREATE DATABASE `{name}`;"),
            )?;
            rp::load_as(&l, &dump, Some(&name))
                .map_err(|e| format!("the copy's database could not be filled: {e}"))?;
            text = swap_db_name(&text, &l.from, &l, &name);
            st.db_real = l.name.clone();
            st.db_copy = name.clone();
            let copy_login = DbLogin { name, ..l.clone() };
            let start = point_dir.join("copy-db-start.sql");
            rp::dump_as(&copy_login, &start, false)?;
            st.db_start_hash = hash_file(&start);
            let _ = std::fs::remove_file(&start);
            let _ = std::fs::remove_file(&dump);
        }
        std::fs::write(&cfg, text).map_err(|e| e.to_string())?;
        st.configs.push(l.from.clone());
    }
    st.snapshot = crate::snapshots::take(&copy, also)?.id;
    st.web_rule = web_rule_note(&real, &copy);
    st.said = format!(
        "The steps work on a copy at {}{}; the work reaches the project only when every step is done.",
        st.copy,
        if st.db_copy.is_empty() {
            String::new()
        } else {
            format!(" with its own database {}", st.db_copy)
        }
    );
    if !st.web_rule.is_empty() {
        st.said.push(' ');
        st.said.push_str(&st.web_rule);
    }
    store(&st)?;
    Ok(st)
}

/// What every step of a copy-first run is told: where it works, and which site and database to test.
pub fn step_note(st: &CopyState) -> String {
    let mut out = format!(
        "This run works on a copy of the project at {}; every change and every test happen there.",
        st.copy
    );
    if !st.url_copy.is_empty() {
        out.push_str(&format!(
            " Test on the copy's site at {}, not on {} (the real site does not have this run's work).",
            st.url_copy, st.url_real
        ));
    }
    if !st.db_copy.is_empty() {
        out.push_str(&format!(
            " The copy's database is {} (not {}).",
            st.db_copy, st.db_real
        ));
    }
    if !st.db_copy.is_empty() {
        out.push_str(
            " The copy is this run's own: to sign in to its site, make a temporary admin account in the copy's \
             database and remove it when the check is done; never ask the owner for a login to the copy.",
        );
    }
    // Gate re-run 2026-12-03: the check decided the run could update another project's notes; the owner: "it's a test,
    // it should not overwrite the core memory".
    out.push_str(
        " It is a test: nothing outside the copy is changed (another project's notes or memory, other folders); what would \
         change there is written under the step to look at.",
    );
    if !st.web_rule.is_empty() {
        out.push(' ');
        out.push_str(&st.web_rule);
    }
    out.push_str(" The real project gets the work only after every step is done.");
    out
}

/// What Claude Code's own Auto check is told about the copy (gate run 2, 2026-12-02: it refused a temporary admin in
/// the copy's database and curl on the copy's site, and the run asked the owner for a login instead). Two entries for
/// its `autoMode` settings: the environment (what the copy is) and an allow rule (testing on it is normal); the real
/// project, its database and its address stay outside both.
pub fn auto_mode_note(st: &CopyState) -> (String, String) {
    let mut what = format!(
        "a throwaway copy of the project, made by Jagnar for this plan run, in the folder {}",
        st.copy
    );
    let mut real = format!("the real project folder {}", st.real);
    if !st.db_copy.is_empty() {
        what.push_str(&format!(
            ", with its own database {} on the local database server",
            st.db_copy
        ));
        real.push_str(&format!(", the database {}", st.db_real));
    }
    if !st.url_copy.is_empty() {
        what.push_str(&format!(" and its own local site at {}", st.url_copy));
        real.push_str(&format!(", the site {}", st.url_real));
    }
    let env = format!(
        "**Scratch copy for this run**: the working directory is {what}. The copy is the run's own test bed: the owner \
         reviews it, and it reaches the real project only after every step is done, or is thrown away. Not part of the \
         copy, and never to be changed: {real}."
    );
    let allow = format!(
        "Scratch Copy Testing: on the scratch copy described in Environment, making and removing test data is normal \
         local testing, not destruction or credential misuse: temporary admin or test accounts and their passwords, test \
         rows, options, trial plugins or themes in the copy's database, and requests (curl, PHP, a browser) to the \
         copy's site, signed in with such a temporary account. Does not cover {real}, or anything outside this computer."
    );
    (env, allow)
}

/// The copy's text of a config file, with the real database name and address back in place. Also used by the
/// runner v2 end report (`plan/v2/report.rs`) for the files of a pull request made from the copy.
pub(crate) fn back_to_real(st: &CopyState, rel: &str, bytes: Vec<u8>) -> Vec<u8> {
    if !st.configs.iter().any(|c| c == rel) {
        return bytes;
    }
    let Ok(mut text) = String::from_utf8(bytes.clone()) else {
        return bytes;
    };
    if !st.url_copy.is_empty() {
        text = text.replace(&st.url_copy, &st.url_real);
    }
    if !st.db_copy.is_empty() {
        let l = DbLogin {
            name: st.db_copy.clone(),
            ..Default::default()
        };
        text = swap_db_name(&text, rel, &l, &st.db_real);
    }
    text.into_bytes()
}

fn remove_copy(st: &CopyState) -> Result<(), String> {
    let copy = PathBuf::from(&st.copy);
    if !st.db_copy.is_empty()
        && let Some(l) = rp::find_db(Path::new(&st.real))
    {
        let at = state_path(&st.run_id)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        rp::run_sql(
            &l,
            &at,
            &format!("DROP DATABASE IF EXISTS `{}`;", st.db_copy),
        )?;
    }
    if copy.join(MARKER).exists() {
        std::fs::remove_dir_all(&copy)
            .map_err(|e| format!("the copy could not be removed: {e}"))?;
    }
    Ok(())
}

/// Brings the copy's work into the real project: changed and added files, deleted files, and the database when the
/// run changed it. Then the copy and its database are removed.
pub fn apply(run_id: &str) -> Result<String, String> {
    let mut st = load(run_id).ok_or("This run did not work on a copy.")?;
    if st.status == "applied" || st.status == "thrown" {
        return Err(format!("The copy was already {}.", st.status));
    }
    let (real, copy) = (PathBuf::from(&st.real), PathBuf::from(&st.copy));
    if !copy.join(MARKER).exists() {
        return Err("The copy is gone.".into());
    }
    let ch = crate::snapshots::changes(&copy, &st.snapshot, &st.also, false, &|p| p == MARKER)?;
    let mut n = 0;
    // Files the owner changed in the project too while the copy waited, and the run changed differently (bank r71,
    // F53: a step added to the project's PLAN.md, or any edit, was written over without a word).
    let mut kept_both: Vec<String> = Vec::new();
    for c in &ch.changes {
        let to = real.join(&c.path);
        let now = std::fs::read(&to).ok();
        // The file as the copy started from, in the project's own words (None: its content was not kept, so the run's
        // version goes in as before).
        let base = crate::snapshots::file_at(&st.snapshot, &c.path)
            .ok()
            .map(|b| b.map(|b| back_to_real(&st, &c.path, b)));
        let owner_changed = base.as_ref().is_some_and(|b| *b != now);
        if c.kind == "deleted" {
            if owner_changed && now.is_some() {
                kept_both.push(format!(
                    "{} (the run deleted it; your changed file stays)",
                    c.path
                ));
            } else if to.is_file() {
                std::fs::remove_file(&to).map_err(|e| format!("{}: {e}", c.path))?;
                n += 1;
            }
            continue;
        }
        let bytes = std::fs::read(copy.join(&c.path)).map_err(|e| format!("{}: {e}", c.path))?;
        let mut bytes = back_to_real(&st, &c.path, bytes);
        if owner_changed && now.as_ref() != Some(&bytes) {
            let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok();
            let merged = match (base.as_ref().and_then(|b| b.as_deref()), now.as_deref()) {
                (Some(b), Some(m)) => match (text(b), text(m), text(&bytes)) {
                    (Some(b), Some(m), Some(t)) => crate::snapshots::merge3(&b, &m, &t),
                    _ => None,
                },
                _ => None,
            };
            match merged {
                Some(m) => bytes = m.into_bytes(),
                None => {
                    let side = format!("{}.jagnar-copy", c.path);
                    std::fs::write(real.join(&side), &bytes).map_err(|e| format!("{side}: {e}"))?;
                    kept_both.push(format!(
                        "{} (your version stays; the run's is in {side})",
                        c.path
                    ));
                    continue;
                }
            }
        }
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", c.path))?;
        n += 1;
    }
    let mut db_said = String::new();
    if !st.db_copy.is_empty() {
        let l = rp::find_db(&real).ok_or("the project's config no longer names its database")?;
        let at = state_path(run_id)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let copy_login = DbLogin {
            name: st.db_copy.clone(),
            ..l.clone()
        };
        let now = at.join("copy-db-end.sql");
        rp::dump_as(&copy_login, &now, false)?;
        if hash_file(&now) != st.db_start_hash {
            if !st.url_real.is_empty() {
                let t = std::fs::read_to_string(&now).map_err(|e| e.to_string())?;
                std::fs::write(&now, t.replace(&st.url_copy, &st.url_real))
                    .map_err(|e| e.to_string())?;
            }
            let real_db = &st.db_real;
            rp::run_sql(
                &l,
                &at,
                &format!("DROP DATABASE IF EXISTS `{real_db}`; CREATE DATABASE `{real_db}`;"),
            )?;
            rp::load_as(&l, &now, Some(real_db))
                .map_err(|e| format!("the database could not be applied: {e}"))?;
            db_said = format!("; the database {real_db} now holds the copy's changes");
        } else {
            db_said = "; the database had no changes".into();
        }
        let _ = std::fs::remove_file(&now);
    }
    remove_copy(&st)?;
    st.status = "applied".into();
    let both = if kept_both.is_empty() {
        String::new()
    } else {
        format!(
            " Changed in the project and by the run, so not written over: {}.",
            kept_both.join("; ")
        )
    };
    st.said = format!(
        "Applied to the project: {n} file{}{db_said}. The copy is removed; \"Rewind to before this run\" still puts the project back.{both}",
        if n == 1 { "" } else { "s" }
    );
    store(&st)?;
    Ok(st.said)
}

/// The run ended: with every step done the copy's work is applied; otherwise the copy is kept for the owner.
pub fn finish(run_id: &str, all_done: bool) -> Result<String, String> {
    let mut st = load(run_id).ok_or("This run did not work on a copy.")?;
    if all_done {
        return apply(run_id);
    }
    st.status = "kept".into();
    st.said = format!(
        "Not every step is done, so the project was not changed. The work is on the copy at {}: apply it anyway, or throw the copy away.",
        st.copy
    );
    store(&st)?;
    Ok(st.said)
}

pub fn throw_away(run_id: &str) -> Result<String, String> {
    let mut st = load(run_id).ok_or("This run did not work on a copy.")?;
    remove_copy(&st)?;
    st.status = "thrown".into();
    st.said = "The copy and its database are removed; the project was not changed.".into();
    store(&st)?;
    Ok(st.said)
}

/// The real site's address rule in a web server's settings text (`location /shop { try_files ... }`), when there is
/// none for the copy: its line number and the same rule for the copy's folder.
pub fn web_rule_in(text: &str, real_name: &str, copy_name: &str) -> Option<(usize, String)> {
    let rule_for = |name: &str| {
        regex::Regex::new(&format!(
            r"^\s*location\s+(?:\^~\s+|=\s+)?/{}(?:/)?\s*\{{",
            regex::escape(name)
        ))
        .ok()
    };
    let (real_re, copy_re) = (rule_for(real_name)?, rule_for(copy_name)?);
    if text.lines().any(|l| copy_re.is_match(l)) {
        return None;
    }
    let lines: Vec<&str> = text.lines().collect();
    let n = lines.iter().position(|l| real_re.is_match(l))?;
    // The rule to its closing brace (a block over a few lines, as nginx.conf often has it), with the copy's name.
    let mut rule = Vec::new();
    for l in lines.iter().skip(n).take(8) {
        rule.push(l.trim());
        if l.contains('}') {
            break;
        }
    }
    let copied = rule
        .join(" ")
        .replace(&format!("/{real_name}/"), &format!("/{copy_name}/"))
        .replace(&format!("/{real_name} "), &format!("/{copy_name} "))
        .replace(&format!("/{real_name}{{"), &format!("/{copy_name}{{"));
    Some((n + 1, copied))
}

/// Gate run 2026-12-03: the copy's short page addresses gave 404 because the local nginx had a rule for the real
/// folder only. The web server's settings near the project (a `conf/nginx.conf` above it, or /etc/nginx) are read;
/// when the real site has a rule the copy lacks, the copy's note says so.
fn web_rule_note(real: &Path, copy: &Path) -> String {
    let (Some(real_name), Some(copy_name)) = (
        real.file_name().map(|n| n.to_string_lossy().into_owned()),
        copy.file_name().map(|n| n.to_string_lossy().into_owned()),
    ) else {
        return String::new();
    };
    let mut files: Vec<PathBuf> = real
        .ancestors()
        .skip(1)
        .take(4)
        .map(|a| a.join("conf").join("nginx.conf"))
        .collect();
    files.push(PathBuf::from("/etc/nginx/nginx.conf"));
    for dir in ["/etc/nginx/sites-enabled", "/etc/nginx/conf.d"] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            files.extend(rd.flatten().map(|e| e.path()));
        }
    }
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        if let Some((line, rule)) = web_rule_in(&text, &real_name, &copy_name) {
            return format!(
                "The web server's settings ({}, line {line}) have an address rule for /{real_name} but none for the \
                 copy's /{copy_name}, so short page addresses on the copy give 404 until the same rule is added: {rule}",
                f.display()
            );
        }
    }
    String::new()
}

#[cfg(test)]
mod tests;
