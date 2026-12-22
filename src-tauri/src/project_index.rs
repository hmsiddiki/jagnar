//! A project-wide index for normal chats (PLAN-RUNNER-LANES step 5a), behind the setting "Project index for chats"
//! (off by default). It reuses the plan index's code map (`plan::v2::index`): per file the top-level definitions with
//! their lines, kept in the database per project folder with a read-only `index.md` copy beside the database. A chat
//! reads slices of it with `index_get(section, filter)` instead of whole files. It is updated from what changed (a
//! file whose size or time changed is read again, a gone file is dropped), never rebuilt whole at a turn's end.

use crate::plan::v2::index::{FileMap, file_map, map_line, project_paths, write_read_only};
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The settings key (a boolean; absent means off).
pub const SETTING: &str = "projectIndexChats";
/// The sections `index_get` answers.
pub const SECTIONS: &[(&str, &str)] = &[
    ("code_map", "Code map"),
    ("recent", "Recently changed files"),
    ("decisions", "Decisions"),
];
/// Most files one `code_map` answer lists (a filter narrows to the rest).
const MAP_FILES: usize = 150;
/// Symbols shown per file in an answer.
const MAP_SHOWN: usize = 12;
/// Files kept in the "recently changed" list.
const RECENT: usize = 30;
/// The longest handover note a chat with the index on keeps, in characters (it points into the index for the rest).
pub const NOTE_MAX: usize = 1800;

/// The note a chat's session starts with when the setting is on.
pub const START_NOTE: &str = "This project has an index. Before reading a file, call index_get(section, filter) \
(sections: code_map, recent, decisions; the filter is a piece of a path) to find the file and its definitions, then \
use outline and read_lines for just the lines you need instead of reading whole files.";

pub fn enabled(db: &Db) -> bool {
    crate::settings::get_all(db)
        .map(|s| s.get(SETTING).and_then(|v| v.as_bool()).unwrap_or(false))
        .unwrap_or(false)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// "size:modified" of the file when it was read.
    stamp: String,
    map: FileMap,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Body {
    #[serde(default)]
    files: BTreeMap<String, Entry>,
    /// Newest first.
    #[serde(default)]
    recent: Vec<String>,
}

/// What an update did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Files read again (new or changed).
    pub read: usize,
    pub dropped: usize,
    pub total: usize,
}

pub(crate) fn key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn load(db: &Db, root: &str) -> Body {
    let body: Option<String> = db
        .conn()
        .query_row(
            "SELECT body FROM project_index WHERE root = ?1",
            [root],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    body.and_then(|b| serde_json::from_str(&b).ok())
        .unwrap_or_default()
}

/// "size:modified" of a file (nanoseconds), "" when it is gone: the stamp an index entry keeps.
pub(crate) fn stamp(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(m) => {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("{}:{t}", m.len())
        }
        Err(_) => String::new(),
    }
}

/// Where the project's index file is written: `<db dir>/project-index/<folder name>-<hash>/index.md`.
pub fn file_path(db: &Db, root: &Path) -> Option<PathBuf> {
    let k = key(root);
    let hash = k.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    let name: String = Path::new(&k)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    db.dir().map(|d| {
        d.join("project-index")
            .join(format!("{name}-{hash:08x}"))
            .join("index.md")
    })
}

/// Brings the project's index up to date: reads again only the files whose size or time changed, drops the gone
/// ones. The file copy is written only when something changed.
pub fn update(db: &Db, root: &Path, scope: &str) -> Result<Stats, String> {
    let k = key(root);
    let canon = PathBuf::from(&k);
    let mut body = load(db, &k);
    let paths = project_paths(&canon);
    let mut stats = Stats::default();
    let mut changed: Vec<String> = Vec::new();
    for p in &paths {
        let st = stamp(&canon.join(p));
        if body.files.get(p).is_some_and(|e| e.stamp == st) {
            continue;
        }
        body.files.insert(
            p.clone(),
            Entry {
                stamp: st,
                map: file_map(&canon, p),
            },
        );
        changed.push(p.clone());
    }
    stats.read = changed.len();
    let before = body.files.len();
    body.files.retain(|p, _| paths.contains(p));
    stats.dropped = before - body.files.len();
    stats.total = body.files.len();
    if stats.read == 0 && stats.dropped == 0 {
        return Ok(stats);
    }
    // A first build is not "recent": the list shows what changed since.
    if stats.read < paths.len() || stats.dropped > 0 {
        let mut recent = changed;
        recent.append(&mut body.recent);
        let mut seen = std::collections::HashSet::new();
        recent.retain(|p| seen.insert(p.clone()) && body.files.contains_key(p));
        recent.truncate(RECENT);
        body.recent = recent;
    }
    let json = serde_json::to_string(&body).map_err(|e| e.to_string())?;
    db.conn()
        .execute(
            "INSERT INTO project_index (root, body, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(root) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
            params![k, json, now()],
        )
        .map_err(|e| e.to_string())?;
    if let Some(path) = file_path(db, root) {
        let text = text(db, &body, &k, scope);
        write_read_only(&path, &text)?;
    }
    Ok(stats)
}

fn decisions_text(db: &Db, scope: &str) -> String {
    if scope.is_empty() {
        return "(none)".into();
    }
    match crate::plan::v2::db::decisions_of_project(db, scope) {
        Ok(l) if !l.is_empty() => crate::plan::v2::db::decision_lines(&l),
        _ => "(none)".into(),
    }
}

fn lines_of(db: &Db, body: &Body, section: &str, filter: &str, scope: &str) -> Vec<String> {
    let f = filter.trim().to_ascii_lowercase();
    match section {
        "code_map" => {
            let hits: Vec<&Entry> = body
                .files
                .iter()
                .filter(|(p, _)| f.is_empty() || p.to_ascii_lowercase().contains(&f))
                .map(|(_, e)| e)
                .collect();
            let mut out: Vec<String> = hits
                .iter()
                .take(MAP_FILES)
                .map(|e| map_line(&e.map, MAP_SHOWN))
                .collect();
            if hits.len() > MAP_FILES {
                out.push(format!(
                    "(+{} more files; give a filter, a piece of a path)",
                    hits.len() - MAP_FILES
                ));
            }
            out
        }
        "recent" => body
            .recent
            .iter()
            .filter(|p| f.is_empty() || p.to_ascii_lowercase().contains(&f))
            .map(|p| format!("- {p}"))
            .collect(),
        _ => decisions_text(db, scope)
            .lines()
            .map(str::to_string)
            .collect(),
    }
}

fn text(db: &Db, body: &Body, root: &str, scope: &str) -> String {
    let mut out = format!(
        "# Project index: {root}\n\nWritten by Jagnar; read-only. In a chat, index_get(section, filter) gives one section.\n"
    );
    for (k, title) in SECTIONS {
        out.push_str(&format!("\n## {title}\n"));
        let lines = lines_of(db, body, k, "", scope);
        if lines.is_empty() {
            out.push_str("(nothing here yet)\n");
        }
        for l in lines {
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}

/// `index_get`: one section of the project's index (brought up to date first), narrowed by a piece of a path.
pub fn get(
    db: &Db,
    root: &Path,
    scope: &str,
    section: &str,
    filter: &str,
) -> Result<String, String> {
    if !enabled(db) {
        return Err("The project index is off (Settings, Agents, Project index for chats).".into());
    }
    let section = section.trim();
    let Some((_, title)) = SECTIONS.iter().find(|(k, _)| *k == section) else {
        let names: Vec<&str> = SECTIONS.iter().map(|(k, _)| *k).collect();
        return Err(format!(
            "No section \"{section}\". The sections are: {}.",
            names.join(", ")
        ));
    };
    update(db, root, scope)?;
    let body = load(db, &key(root));
    let lines = lines_of(db, &body, section, filter, scope);
    let head = if filter.trim().is_empty() {
        format!("## {title}")
    } else {
        format!("## {title} ({})", filter.trim())
    };
    let rest = if lines.is_empty() {
        "(nothing here yet)".to_string()
    } else {
        lines.join("\n")
    };
    Ok(format!("{head}\n{rest}"))
}

/// Whether the project folder has an index yet (the voice builds one the first time it studies a project).
pub fn exists(db: &Db, root: &Path) -> bool {
    db.conn()
        .query_row(
            "SELECT 1 FROM project_index WHERE root = ?1",
            [key(root)],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
}

/// What the voice's study reads of an index (PLAN-VOICE-HANDS 24): its size, its main folders, and some files with
/// their stamps and code-map lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StudyView {
    pub total: usize,
    /// Top-level folders (or "." for files at the top) with how many files each holds, most first.
    pub folders: Vec<(String, usize)>,
    /// (path, stamp, code-map line) of the newest changed files, newest first (at most `recent_n`).
    pub recent: Vec<(String, String, String)>,
    /// The same for the `wanted` files still in the index that are not among the recent ones.
    pub wanted: Vec<(String, String, String)>,
}

/// The index as the voice's study reads it, read once (the index is brought up to date by the caller).
pub fn study_view(db: &Db, root: &Path, recent_n: usize, wanted: &[String]) -> StudyView {
    let body = load(db, &key(root));
    let mut folders: BTreeMap<String, usize> = BTreeMap::new();
    for p in body.files.keys() {
        let top = match p.split_once('/') {
            Some((d, _)) => d.to_string(),
            None => ".".to_string(),
        };
        *folders.entry(top).or_default() += 1;
    }
    let mut folders: Vec<(String, usize)> = folders.into_iter().collect();
    folders.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let line = |p: &String| {
        body.files
            .get(p)
            .map(|e| (p.clone(), e.stamp.clone(), map_line(&e.map, MAP_SHOWN)))
    };
    let recent: Vec<_> = body.recent.iter().take(recent_n).filter_map(line).collect();
    let wanted = wanted
        .iter()
        .filter(|w| !recent.iter().any(|(p, _, _)| p == *w))
        .filter_map(line)
        .collect();
    StudyView {
        total: body.files.len(),
        folders,
        recent,
        wanted,
    }
}

/// A chat's turn ended: with the setting on, the index of its project is brought up to date (in the background).
pub fn turn_ended(db: &Db, session_id: &str) {
    if !enabled(db) {
        return;
    }
    let Ok(s) = crate::agent::get(db, session_id) else {
        return;
    };
    let Ok(p) = crate::projects::get(db, &s.project_id) else {
        return;
    };
    let (db, root, scope) = (db.clone(), PathBuf::from(p.path), s.project_id);
    std::thread::spawn(move || {
        let _ = update(&db, &root, &scope);
    });
}

/// The handover request when the setting is on: a short note that points into the index.
pub fn request_text(context_k: &str, mark: &str, note_head: &str) -> String {
    format!(
        "{mark} This session's context is now about {context_k} tokens; a new session takes the chat over so the \
         work stays focused and the cost stays down. Finish the edit you are making so no file is left half-written \
         or broken; do not start anything new. Then answer with a SHORT handover note only (under 15 lines), \
         starting with the line \"{note_head}\", holding just: the goal; the next step; open questions; pointers \
         into the project index (file paths to look up with index_get). Do not list what is done or the code facts: \
         the index and the files hold them. Nothing else after the note.)"
    )
}

/// The note a chat with the index on keeps: at most `NOTE_MAX` characters, then a line pointing into the index.
pub fn compact_note(note: &str) -> String {
    let pointer = "Done work, files and decisions: see the project index (index_get code_map, recent, decisions).";
    let note = note.trim();
    if note.contains(pointer) && note.chars().count() <= NOTE_MAX + pointer.len() + 2 {
        return note.to_string();
    }
    let base = note.replace(pointer, "");
    let base = base.trim();
    let cut: String = if base.chars().count() > NOTE_MAX {
        let mut s: String = base.chars().take(NOTE_MAX).collect();
        s.push_str(" ...");
        s
    } else {
        base.to_string()
    };
    format!("{cut}\n\n{pointer}")
}

#[cfg(test)]
#[path = "project_index_tests.rs"]
mod tests;
