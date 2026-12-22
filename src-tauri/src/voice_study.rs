//! Studying a project the voice found by name (PLAN-VOICE-HANDS 24, owner 2026-12-22). The voice never reads the whole
//! project or the whole memory: a study takes a compact, capped bundle from the project's index (its size, main
//! folders, the newest changed files with their code-map lines, the README's start), its memory notes, its decisions
//! and its plan files (title, done and open steps). The window has a model write a short summary from it, aimed at
//! talking about the project, and it is kept here per project folder with the exact sources it was made from: each
//! file's size:time stamp (as the index keeps them) and the last-changed times of the notes and decisions.
//!
//! On the next mention the stamps are compared here, in code, with no model: nothing changed = the kept summary is
//! used at once; something changed or a source is gone = only the changed parts go back to the model with the old
//! summary to update it (owner: concrete change tracking). A project with no index gets one built the first time it
//! is studied, even with "Project index for chats" off (owner decision "a"); that setting is not changed.

use crate::store::{Db, now};
use crate::voice_thin::cut;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The longest kept summary (the window asks for this size and cuts to it too).
pub const SUMMARY_MAX: usize = 900;
/// The longest bundle a study gives the model. The parts' own caps add up to less, so a fresh study is never cut and
/// every part shown is a source (a part cut away would look new at every check).
pub const MATERIAL_MAX: usize = 9000;
/// Newest changed files read from the index.
pub const RECENT_FILES: usize = 8;
const FILE_MAX: usize = 160;
const README_MAX: usize = 800;
/// Plan files read, the most lately changed first.
pub const PLANS: usize = 3;
const PLAN_MAX: usize = 1000;
const PLAN_READ_MAX: u64 = 512 * 1024;
/// The project's own memory notes read, newest first.
pub const NOTES: usize = 8;
const NOTE_MAX: usize = 200;
/// The project's decisions read, newest first.
pub const DECISIONS: usize = 6;
const DECISION_MAX: usize = 160;
const FOLDERS: usize = 8;
const OVERVIEW_MAX: usize = 400;

/// One thing a summary was made from, with its stamp: a file's or plan's "size:time" (nanoseconds, as the index keeps
/// them), a note's or decision's last-changed time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// "readme", "file", "plan", "note" or "decision".
    pub kind: String,
    /// The path in the project (readme, file, plan) or the note's or decision's id.
    pub id: String,
    /// A short name for the voice log.
    #[serde(default)]
    pub name: String,
    pub stamp: String,
}

impl Source {
    fn key(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }

    fn label(&self) -> String {
        format!("{} {}", self.kind, self.name)
    }
}

/// A piece of the bundle and the source it was read from.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub source: Source,
    pub text: String,
}

/// A summary kept between talks with its sources.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub summary: String,
    pub sources: Vec<Source>,
    pub made_at: i64,
}

/// What a study came to, for the window.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Study {
    /// "same" (the kept summary holds; no model needed), "changed" (update the kept summary from `material`, which
    /// holds only what changed) or "new" (write a summary from `material`).
    pub state: &'static str,
    pub name: String,
    /// The kept summary ("" when there is none).
    pub summary: String,
    pub material: String,
    /// The sources new or changed since the kept summary (labels, for the log).
    pub changed: Vec<String>,
    /// The sources that are gone (they count as changed).
    pub gone: Vec<String>,
    /// The project's index was built now (it had none).
    pub built: bool,
    /// The sources to keep with the new summary (empty when the state is "same").
    pub sources: Vec<Source>,
    pub made_at: i64,
}

/// What a study may read now: the parts shown, in order, and the stamp and text of kept sources not among them.
#[derive(Clone, Debug, Default)]
pub struct Pool {
    pub overview: String,
    pub parts: Vec<Part>,
    pub others: HashMap<String, Part>,
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

/// A plan file as a few lines: its title, how many steps are done and open, the open ones first.
pub fn plan_digest(rel: &str, text: &str) -> String {
    let mut title = String::new();
    let (mut done, mut open) = (0usize, Vec::new());
    let mut lead = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if title.is_empty() && t.starts_with("# ") {
            title = t[2..].trim().to_string();
        } else if t.starts_with("- [x]") || t.starts_with("- [X]") {
            done += 1;
        } else if let Some(step) = t.strip_prefix("- [ ]") {
            open.push(step.replace("**", "").trim().to_string());
        } else if lead.len() < 3 && !t.is_empty() && !t.starts_with('#') {
            lead.push(t.to_string());
        }
    }
    let head = if title.is_empty() {
        format!("Plan {rel}")
    } else {
        format!("Plan {rel}: {title}")
    };
    let body = if done + open.len() == 0 {
        lead.join(" ")
    } else if open.is_empty() {
        format!("all {done} steps done.")
    } else {
        format!(
            "{done} steps done, {} open. Open: {}",
            open.len(),
            open.join("; ")
        )
    };
    cut(&format!("{head}. {body}"), PLAN_MAX)
}

fn read_capped(path: &Path) -> String {
    use std::io::Read;
    let mut s = String::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(PLAN_READ_MAX).read_to_string(&mut s);
    }
    s
}

fn plan_part(root: &Path, rel: &str) -> Option<Part> {
    let path = root.join(rel);
    let stamp = crate::project_index::stamp(&path);
    if stamp.is_empty() {
        return None;
    }
    Some(Part {
        text: plan_digest(rel, &read_capped(&path)),
        source: Source {
            kind: "plan".into(),
            id: rel.to_string(),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            stamp,
        },
    })
}

fn readme_part(root: &Path) -> Option<Part> {
    let rel = ["README.md", "readme.md", "Readme.md", "README"]
        .into_iter()
        .find(|r| root.join(r).is_file())?;
    let path = root.join(rel);
    Some(Part {
        text: cut(
            &format!("{rel} (its start): {}", read_capped(&path)),
            README_MAX,
        ),
        source: Source {
            kind: "readme".into(),
            id: rel.to_string(),
            name: rel.to_string(),
            stamp: crate::project_index::stamp(&path),
        },
    })
}

/// Reads what a study may use now. `kept` names the sources of the kept summary, so those no longer shown (other
/// files changed later, newer notes came) can still be checked.
pub fn gather(db: &Db, project_id: &str, root: &Path, kept: &[Source]) -> Pool {
    let mut pool = Pool::default();
    let kept_files: Vec<String> = kept
        .iter()
        .filter(|s| s.kind == "file")
        .map(|s| s.id.clone())
        .collect();
    let view = crate::project_index::study_view(db, root, RECENT_FILES, &kept_files);
    let folders: Vec<String> = view
        .folders
        .iter()
        .take(FOLDERS)
        .map(|(d, n)| format!("{d} ({n})"))
        .collect();
    pool.overview = cut(
        &format!(
            "Folder {}: {} files; main folders: {}.",
            crate::projects::display_path(root),
            view.total,
            folders.join(", ")
        ),
        OVERVIEW_MAX,
    );
    if let Some(p) = readme_part(root) {
        pool.parts.push(p);
    }
    // Plans: the most lately changed first.
    let mut plans: Vec<(std::time::SystemTime, String)> = crate::files::plan_files(root)
        .unwrap_or_default()
        .into_iter()
        .map(|rel| {
            let t = std::fs::metadata(root.join(&rel))
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (t, rel)
        })
        .collect();
    plans.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let shown_plans: Vec<String> = plans.iter().take(PLANS).map(|(_, r)| r.clone()).collect();
    for rel in &shown_plans {
        if let Some(p) = plan_part(root, rel) {
            pool.parts.push(p);
        }
    }
    for s in kept.iter().filter(|s| s.kind == "plan") {
        if !shown_plans.contains(&s.id)
            && let Some(p) = plan_part(root, &s.id)
        {
            pool.others.insert(p.source.key(), p);
        }
    }
    // Files: the newest changed ones from the index; kept ones further back are checked, not shown.
    let file_part = |(path, stamp, line): (String, String, String)| Part {
        text: cut(&line, FILE_MAX),
        source: Source {
            kind: "file".into(),
            name: path.clone(),
            id: path,
            stamp,
        },
    };
    pool.parts.extend(view.recent.into_iter().map(file_part));
    for p in view.wanted.into_iter().map(file_part) {
        pool.others.insert(p.source.key(), p);
    }
    // The project's own memory notes (not the ones for every project: those are About me's), newest first.
    let mut notes: Vec<_> = crate::memory::list(db, Some(project_id), false)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.scope == project_id && e.kind != "skill" && e.status == "active")
        .collect();
    notes.sort_by_key(|e| std::cmp::Reverse(e.updated_at));
    for (i, e) in notes.into_iter().enumerate() {
        let p = Part {
            text: cut(&format!("Note \"{}\": {}", e.title, e.body), NOTE_MAX),
            source: Source {
                kind: "note".into(),
                id: e.id.clone(),
                name: cut(&e.title, 60),
                // The last-changed time is in seconds: the words' own fingerprint catches an edit in the same second.
                stamp: format!(
                    "{}:{:x}",
                    e.updated_at,
                    fnv(&format!("{}\n{}", e.title, e.body))
                ),
            },
        };
        if i < NOTES {
            pool.parts.push(p);
        } else {
            pool.others.insert(p.source.key(), p);
        }
    }
    // Decisions given in the project's plans (they are never edited, only taken back), newest first.
    let decisions = crate::plan::v2::db::decisions_of_project(db, project_id).unwrap_or_default();
    for (i, g) in decisions.into_iter().enumerate() {
        let p = Part {
            text: cut(&format!("Decision: {}", g.reminder()), DECISION_MAX),
            source: Source {
                kind: "decision".into(),
                id: g.id.to_string(),
                name: cut(&format!("{} {}", g.action, g.target), 60),
                stamp: g.at.to_string(),
            },
        };
        if i < DECISIONS {
            pool.parts.push(p);
        } else {
            pool.others.insert(p.source.key(), p);
        }
    }
    pool
}

/// The bundle as text, within MATERIAL_MAX: the parts that fit, and the keys of those taken.
fn material_of(head: &str, parts: &[Part]) -> (String, HashSet<String>) {
    let mut out = head.to_string();
    let mut taken = HashSet::new();
    for p in parts {
        let line = format!("\n- {}", p.text.trim_start_matches("- "));
        if out.chars().count() + line.chars().count() > MATERIAL_MAX {
            continue;
        }
        out.push_str(&line);
        taken.insert(p.source.key());
    }
    (out.trim().to_string(), taken)
}

/// The change check, in code (no model): what is new, changed or gone since the kept summary, and the bundle to send.
pub fn compare(name: &str, kept: Option<&Kept>, pool: &Pool, built: bool) -> Study {
    let Some(kept) = kept.filter(|k| !k.summary.trim().is_empty()) else {
        let (material, taken) = material_of(&pool.overview, &pool.parts);
        let sources = pool
            .parts
            .iter()
            .filter(|p| taken.contains(&p.source.key()))
            .map(|p| p.source.clone())
            .collect();
        return Study {
            state: "new",
            name: name.to_string(),
            summary: String::new(),
            material,
            changed: Vec::new(),
            gone: Vec::new(),
            built,
            sources,
            made_at: 0,
        };
    };
    let old: HashMap<String, &Source> = kept.sources.iter().map(|s| (s.key(), s)).collect();
    let shown: HashSet<String> = pool.parts.iter().map(|p| p.source.key()).collect();
    let mut changed: Vec<&Part> = pool
        .parts
        .iter()
        .filter(|p| {
            old.get(&p.source.key())
                .is_none_or(|o| o.stamp != p.source.stamp)
        })
        .collect();
    let mut gone = Vec::new();
    // A kept source no longer shown: unchanged = let go quietly (newer things took its place, and they are new);
    // changed = studied again; not there any more = gone, which counts as changed.
    for s in &kept.sources {
        if shown.contains(&s.key()) {
            continue;
        }
        match pool.others.get(&s.key()) {
            Some(p) if p.source.stamp == s.stamp => {}
            Some(p) => changed.push(p),
            None => gone.push(s.label()),
        }
    }
    if changed.is_empty() && gone.is_empty() {
        return Study {
            state: "same",
            name: name.to_string(),
            summary: kept.summary.clone(),
            material: String::new(),
            changed: Vec::new(),
            gone: Vec::new(),
            built,
            sources: Vec::new(),
            made_at: kept.made_at,
        };
    }
    let owned: Vec<Part> = changed.iter().map(|p| (*p).clone()).collect();
    let (mut material, taken) = material_of("Changed since the summary:", &owned);
    if owned.is_empty() {
        material = String::new();
    }
    if !gone.is_empty() {
        let line = format!("No longer there: {}.", gone.join("; "));
        material = if material.is_empty() {
            line
        } else {
            format!("{material}\n{line}")
        };
    }
    // The sources kept with the updated summary: everything shown now, and the changed ones from further back; a
    // changed part that did not fit keeps its old stamp, so it is studied next time.
    let mut sources = Vec::new();
    for p in pool.parts.iter().chain(owned.iter()) {
        let k = p.source.key();
        if sources.iter().any(|s: &Source| s.key() == k) {
            continue;
        }
        let is_changed = owned.iter().any(|c| c.source.key() == k);
        if !is_changed || taken.contains(&k) {
            sources.push(p.source.clone());
        } else if let Some(o) = old.get(&k) {
            sources.push((*o).clone());
        }
    }
    Study {
        state: "changed",
        name: name.to_string(),
        summary: kept.summary.clone(),
        material,
        changed: owned.iter().map(|p| p.source.label()).collect(),
        gone,
        built,
        sources,
        made_at: kept.made_at,
    }
}

/// The summary kept for a project folder, if any.
pub fn kept(db: &Db, root: &Path) -> Option<Kept> {
    let row: Option<(String, String, i64)> = db
        .conn()
        .query_row(
            "SELECT summary, sources, made_at FROM voice_studies WHERE root = ?1",
            [crate::project_index::key(root)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    row.map(|(summary, sources, made_at)| Kept {
        summary,
        sources: serde_json::from_str(&sources).unwrap_or_default(),
        made_at,
    })
}

/// `voice_study`: a found project's study. The index is brought up to date first (built when the project has none),
/// then the stamps are compared with the kept summary's.
pub fn study(db: &Db, project_id: &str) -> Result<Study, String> {
    let p = crate::projects::get(db, project_id)?;
    let root = Path::new(&p.path);
    if !root.is_dir() {
        return Err(format!("The folder of {} is not there.", p.name));
    }
    let built = !crate::project_index::exists(db, root);
    crate::project_index::update(db, root, project_id)?;
    let kept = kept(db, root);
    let pool = gather(
        db,
        project_id,
        root,
        kept.as_ref().map(|k| k.sources.as_slice()).unwrap_or(&[]),
    );
    Ok(compare(&p.name, kept.as_ref(), &pool, built))
}

/// `voice_study_save`: keeps a project's summary with the sources it was made from. Answers the summary as kept.
pub fn save(
    db: &Db,
    project_id: &str,
    summary: &str,
    sources: &[Source],
) -> Result<String, String> {
    let p = crate::projects::get(db, project_id)?;
    let summary = cut(summary, SUMMARY_MAX);
    if summary.is_empty() {
        return Err("No summary to keep.".into());
    }
    let json = serde_json::to_string(sources).map_err(|e| e.to_string())?;
    db.conn()
        .execute(
            "INSERT INTO voice_studies (root, project_id, summary, sources, made_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(root) DO UPDATE SET project_id = excluded.project_id, summary = excluded.summary,
             sources = excluded.sources, made_at = excluded.made_at",
            params![
                crate::project_index::key(Path::new(&p.path)),
                project_id,
                summary,
                json,
                now()
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(summary)
}

#[cfg(test)]
#[path = "voice_study_tests.rs"]
mod tests;
