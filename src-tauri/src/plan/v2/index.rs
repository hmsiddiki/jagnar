//! PLAN-RUNNER-LANES step 3: one index per plan, so a step session does not rediscover the project. Kept in the
//! database (`v2_index`, one JSON body per plan) and written read-only to `<db dir>/plans/plan-<id>/index.md`.
//!
//! Sections:
//! - **code map**: the project's code index (`crate::index`) cut to the folders the plan's steps touch: each file with
//!   its top-level symbols and their lines;
//! - **steps**: number, title, state and the files each step touches (named in its text, plus those its snapshots
//!   showed it changed);
//! - **decisions**: the owner's answers, the step agents' recorded choices and the plan judge's decisions, one line
//!   each (read live from the facts and the judge's log);
//! - **interfaces**: the functions and types finished steps added, with path:line (the symbols of the files a step
//!   changed, before and after it);
//! - **step pieces**: the size rule (when a step is split, lanes plan step 4) and the pieces big steps were split into
//!   (`pieces.rs`), read live;
//! - **piece reports**: what each piece of a big step reported when its session ended (lanes plan step 5, read live
//!   from `v2_pieces`).
//!
//! Built when a run starts and updated when a step ends. A session reads one section at a time with `index_get`, and
//! its packet (`handover::packet`) carries only its own slice.

use super::db::{self, Res, Status, Step};
use crate::index::{ProjectIndex, Symbol, extract, language_of};
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The sections `index_get` answers, in the order the index file shows them.
pub const SECTIONS: &[(&str, &str)] = &[
    ("code_map", "Code map"),
    ("steps", "Steps"),
    ("decisions", "Decisions"),
    ("interfaces", "Interfaces"),
    ("step_pieces", "Step pieces"),
    ("pieces", "Piece reports"),
    ("lanes", "Lane order"),
];
/// The timeline line when the index could not be built or updated (the run goes on without it).
pub const FAILED_EVENT: &str = "index_failed";
/// Symbols kept per file in the code map.
const MAP_SYMBOLS: usize = 20;
/// A project with no file named by any step is mapped whole up to this many files.
const SMALL_PROJECT: usize = 30;
/// A step's packet: at most this many of its files from the code map, with at most this many symbols each.
const SLICE_FILES: usize = 6;
const SLICE_SYMBOLS: usize = 8;
/// A step's packet: at most this many interfaces of the steps it needs.
const SLICE_INTERFACES: usize = 10;
/// Interfaces kept per step.
const STEP_INTERFACES: usize = 40;

/// One file of the code map.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileMap {
    pub path: String,
    /// "fn load:3", "struct Db:12".
    #[serde(default)]
    pub symbols: Vec<String>,
    /// Symbols left out past `MAP_SYMBOLS`.
    #[serde(default)]
    pub more: usize,
}

/// A function or type a finished step added.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Interface {
    pub step_id: i64,
    pub path: String,
    pub line: usize,
    pub kind: String,
    /// "load", or "Store::load" for a method.
    pub name: String,
}

/// What the database keeps for a plan; the steps' states and the decisions are read live.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    #[serde(default)]
    pub code_map: Vec<FileMap>,
    /// Files named in each step's text (by step id), resolved against the project's files where they exist.
    #[serde(default)]
    pub declared: BTreeMap<i64, Vec<String>>,
    /// Files each step changed, from its snapshots (by step id).
    #[serde(default)]
    pub learned: BTreeMap<i64, Vec<String>>,
    #[serde(default)]
    pub interfaces: Vec<Interface>,
    /// Piece reports written into the body (none since lanes plan step 5 reads them live from `v2_pieces`; kept so an
    /// older body still reads).
    #[serde(default)]
    pub pieces: Vec<Value>,
    /// Lanes plan step 8: the judge wrote its lane order (`runjudge::order_lanes`).
    #[serde(default)]
    pub ordered: bool,
    /// The judge's lane order, by step id: the open steps that may not run beside it, each with why. An open step
    /// not listed may run beside any other.
    #[serde(default)]
    pub apart: BTreeMap<i64, Vec<Apart>>,
}

/// A step that may not run beside another (lanes plan step 8).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Apart {
    pub step_id: i64,
    /// "needs step 2", "step 4 needs it", "both touch src/a.rs".
    pub why: String,
}

impl Index {
    /// The files a step touches: the ones it names, then the ones it changed.
    pub fn files_of(&self, step_id: i64) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in self
            .declared
            .get(&step_id)
            .into_iter()
            .chain(self.learned.get(&step_id))
            .flatten()
        {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }
}

/// A file a step changed, as it was before the step (None for a file it added, or whose old text was not kept).
#[derive(Clone, Debug, PartialEq)]
pub struct Touched {
    pub path: String,
    /// "added", "changed" or "deleted".
    pub kind: String,
    pub before: Option<String>,
}

pub fn load(db: &Db, plan_id: i64) -> Res<Option<Index>> {
    let body: Option<String> = db
        .conn()
        .query_row(
            "SELECT body FROM v2_index WHERE plan_id = ?1",
            [plan_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(body.map(|b| serde_json::from_str(&b).unwrap_or_default()))
}

pub fn save(db: &Db, plan_id: i64, ix: &Index) -> Res<()> {
    let body = serde_json::to_string(ix).unwrap_or_else(|_| "{}".into());
    db.conn().execute(
        "INSERT INTO v2_index (plan_id, body, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(plan_id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
        params![plan_id, body, now()],
    )?;
    Ok(())
}

/// Where the index file of a plan is written: `<db dir>/plans/plan-<id>/index.md` (None for a database in memory).
pub fn file_path(db: &Db, plan_id: i64) -> Option<PathBuf> {
    db.dir().map(|d| {
        d.join("plans")
            .join(format!("plan-{plan_id}"))
            .join("index.md")
    })
}

fn is_test_file(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    p.starts_with("tests/")
        || p.starts_with("test/")
        || p.contains("/tests/")
        || p.contains("/test/")
        || name.starts_with("test_")
        || ["_test.", ".test.", ".spec.", "_tests.", "_spec."]
            .iter()
            .any(|m| name.contains(m))
}

fn short_kind(kind: &str) -> &str {
    match kind {
        "function" => "fn",
        "constant" => "const",
        "module" => "mod",
        k => k,
    }
}

/// The symbols of a file's text that are not test code (a Rust file's `#[cfg(test)]` part is left out) and not
/// `impl` or `mod` lines.
fn code_symbols(path: &str, text: &str) -> Vec<Symbol> {
    let Some(lang) = language_of(path) else {
        return Vec::new();
    };
    let cut = (lang == "rust")
        .then(|| {
            text.lines()
                .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
                .map(|i| i + 1)
        })
        .flatten()
        .unwrap_or(usize::MAX);
    extract(lang, text)
        .into_iter()
        .filter(|s| s.line < cut && s.kind != "impl" && s.kind != "module")
        .collect()
}

pub(crate) fn file_map(root: &Path, path: &str) -> FileMap {
    let mut m = FileMap {
        path: path.to_string(),
        ..Default::default()
    };
    if is_test_file(path) {
        return m;
    }
    let text = std::fs::read(root.join(path))
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .unwrap_or_default();
    let top: Vec<String> = code_symbols(path, &text)
        .into_iter()
        .filter(|s| s.container.is_none())
        .map(|s| format!("{} {}:{}", short_kind(s.kind), s.name, s.line))
        .collect();
    m.more = top.len().saturating_sub(MAP_SYMBOLS);
    m.symbols = top.into_iter().take(MAP_SYMBOLS).collect();
    m
}

/// The files a step's text names (`src/a.rs`, `README.md`): each matched to the project's file it names (the same
/// path, or one ending in it); a path with a folder that matches none is kept as a file the step will add.
pub fn declared_paths(step: &Step, known: &[&str]) -> Vec<String> {
    let mut text = format!("{} {} {}", step.title, step.goal, step.design);
    for l in step.requirements.iter().chain(&step.details) {
        text.push(' ');
        text.push_str(l);
    }
    let mut out: Vec<String> = Vec::new();
    let words = text.split_whitespace().filter(|w| !w.contains("://"));
    for raw in
        words.flat_map(|w| w.split(|c: char| !(c.is_ascii_alphanumeric() || "_./-".contains(c))))
    {
        let t = raw.trim_matches(|c| c == '.' || c == '/' || c == '-');
        let t = t.strip_prefix("./").unwrap_or(t);
        let Some((stem, ext)) = t.rsplit_once('.') else {
            continue;
        };
        if ext.is_empty()
            || ext.len() > 6
            || !ext.chars().all(|c| c.is_ascii_alphabetic())
            || !stem.chars().any(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        let suffix = format!("/{t}");
        let found: Vec<&str> = known
            .iter()
            .copied()
            .filter(|k| *k == t || k.ends_with(&suffix))
            .collect();
        let picked: Vec<String> = if found.is_empty() {
            if t.contains('/') {
                vec![t.to_string()]
            } else {
                Vec::new()
            }
        } else {
            found.into_iter().map(str::to_string).collect()
        };
        for p in picked {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The project's files (empty when the folder cannot be read).
pub(crate) fn project_paths(root: &Path) -> Vec<String> {
    let mut pi = ProjectIndex::default();
    if pi.refresh(root).is_err() {
        return Vec::new();
    }
    pi.paths().into_iter().map(str::to_string).collect()
}

/// Builds the plan's index again from the project as it is now, keeping what steps learned (their changed files and
/// interfaces) and the piece reports; then writes its file. Interfaces whose symbol is gone are dropped, the others
/// get their line now.
/// Index updates read, change and write the whole index: two lanes that end a step at the same moment lost one
/// step's entry. Every update holds this lock from its read to its write.
static UPDATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn update_lock() -> std::sync::MutexGuard<'static, ()> {
    UPDATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn build(db: &Db, plan_id: i64, root: &Path) -> Result<Index, String> {
    let _held = update_lock();
    build_held(db, plan_id, root)
}

fn build_held(db: &Db, plan_id: i64, root: &Path) -> Result<Index, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let mut ix = load(db, plan_id).map_err(e)?.unwrap_or_default();
    let paths = project_paths(root);
    let known: Vec<&str> = paths.iter().map(String::as_str).collect();
    let steps = db::steps(db, plan_id).map_err(e)?;
    ix.declared = steps
        .iter()
        .map(|s| (s.id, declared_paths(s, &known)))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let folders: BTreeSet<&str> = ix
        .declared
        .values()
        .chain(ix.learned.values())
        .flatten()
        .map(|p| folder(p))
        .collect();
    ix.code_map = known
        .iter()
        .filter(|p| {
            if folders.is_empty() {
                known.len() <= SMALL_PROJECT
            } else {
                folders.contains(folder(p))
            }
        })
        .map(|p| file_map(root, p))
        .collect();
    let mut texts: BTreeMap<String, Vec<Symbol>> = BTreeMap::new();
    ix.interfaces.retain_mut(|i| {
        let syms = texts.entry(i.path.clone()).or_insert_with(|| {
            std::fs::read(root.join(&i.path))
                .map(|b| code_symbols(&i.path, &String::from_utf8_lossy(&b)))
                .unwrap_or_default()
        });
        match syms
            .iter()
            .find(|s| s.kind == i.kind && qualified(s) == i.name)
        {
            Some(s) => {
                i.line = s.line;
                true
            }
            None => false,
        }
    });
    save(db, plan_id, &ix).map_err(e)?;
    render(db, plan_id, &ix)?;
    Ok(ix)
}

fn qualified(s: &Symbol) -> String {
    match &s.container {
        Some(c) => format!("{c}::{}", s.name),
        None => s.name.clone(),
    }
}

/// A step ended: the files it changed are learned for it and, when it is done, the functions and types it added
/// become interfaces; then the index is built again (`build`).
pub fn step_ended(
    db: &Db,
    plan_id: i64,
    step_id: i64,
    root: &Path,
    touched: &[Touched],
) -> Result<Index, String> {
    let _held = update_lock();
    let e = |x: rusqlite::Error| x.to_string();
    let mut ix = load(db, plan_id).map_err(e)?.unwrap_or_default();
    let learned = ix.learned.entry(step_id).or_default();
    for t in touched {
        if t.kind != "deleted" && !learned.contains(&t.path) {
            learned.push(t.path.clone());
        }
    }
    learned.sort();
    if learned.is_empty() {
        ix.learned.remove(&step_id);
    }
    if db::step_get(db, step_id).map_err(e)?.status == Status::Done {
        let mut added = 0;
        for t in touched {
            if t.kind == "deleted" || is_test_file(&t.path) || language_of(&t.path).is_none() {
                continue;
            }
            // A changed file whose old text was not kept: what it added cannot be told apart.
            let before: Vec<Symbol> = match (&t.before, t.kind.as_str()) {
                (Some(b), _) => code_symbols(&t.path, b),
                (None, "added") => Vec::new(),
                (None, _) => continue,
            };
            let was: BTreeSet<(String, &str)> =
                before.iter().map(|s| (qualified(s), s.kind)).collect();
            let now_text = std::fs::read(root.join(&t.path))
                .map(|b| String::from_utf8_lossy(&b).to_string())
                .unwrap_or_default();
            for s in code_symbols(&t.path, &now_text) {
                let name = qualified(&s);
                if added >= STEP_INTERFACES
                    || was.contains(&(name.clone(), s.kind))
                    || ix
                        .interfaces
                        .iter()
                        .any(|i| i.path == t.path && i.name == name && i.kind == s.kind)
                {
                    continue;
                }
                ix.interfaces.push(Interface {
                    step_id,
                    path: t.path.clone(),
                    line: s.line,
                    kind: s.kind.to_string(),
                    name,
                });
                added += 1;
            }
        }
    }
    save(db, plan_id, &ix).map_err(e)?;
    build_held(db, plan_id, root)
}

fn number_of(steps: &[Step], id: i64) -> String {
    steps
        .iter()
        .find(|s| s.id == id)
        .map_or_else(|| "?".into(), |s| s.number.clone())
}

pub(crate) fn map_line(m: &FileMap, cap: usize) -> String {
    if m.symbols.is_empty() {
        return format!("- {}", m.path);
    }
    let more = m.more + m.symbols.len().saturating_sub(cap);
    let mut l = format!(
        "- {}: {}",
        m.path,
        m.symbols
            .iter()
            .take(cap)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
    if more > 0 {
        l.push_str(&format!(" (+{more} more)"));
    }
    l
}

fn interface_line(i: &Interface, steps: &[Step]) -> String {
    format!(
        "- {} {} {}:{} (step {})",
        short_kind(&i.kind),
        i.name,
        i.path,
        i.line,
        number_of(steps, i.step_id)
    )
}

/// A decision in a line, with the step it belongs to (None: the whole plan).
struct DecisionLine {
    step_id: Option<i64>,
    text: String,
}

fn decisions(db: &Db, plan_id: i64, steps: &[Step]) -> Res<Vec<DecisionLine>> {
    let mut out = Vec::new();
    let at = |id: Option<i64>| match id {
        Some(id) => format!("step {}", number_of(steps, id)),
        None => "plan".to_string(),
    };
    for f in db::facts(db, plan_id)? {
        let who = if super::blockers::owner_said(&f) {
            "the owner"
        } else if f.kind == super::runjudge::OWNER_FACT {
            "the owner (run chat)"
        } else if f.kind == super::tools::DECISION_KIND {
            "the step"
        } else {
            continue;
        };
        out.push(DecisionLine {
            step_id: f.step_id,
            text: format!("- {}, {who}: {}", at(f.step_id), f.text),
        });
    }
    for j in super::runjudge::judged(db, plan_id, None)? {
        let id = steps.iter().find(|s| s.number == j.step).map(|s| s.id);
        let mut l = format!("- {}, the judge: {} -> {}", at(id), j.about, j.answer);
        if !j.overturned.is_empty() {
            l.push_str(&format!(" (overturned by the owner: {})", j.overturned));
        }
        out.push(DecisionLine {
            step_id: id,
            text: l,
        });
    }
    Ok(out)
}

/// The judge's decisions for one step, one line each (the step's packet carries them with its facts).
pub fn judge_lines(db: &Db, step: &Step) -> Res<Vec<String>> {
    Ok(super::runjudge::judged(db, step.plan_id, None)?
        .into_iter()
        .filter(|j| j.step == step.number)
        .map(|j| {
            let mut l = format!("- the judge decided: {} -> {}", j.about, j.answer);
            if !j.overturned.is_empty() {
                l.push_str(&format!(" (overturned by the owner: {})", j.overturned));
            }
            l
        })
        .collect())
}

/// One section's lines. `filter` is a step number (that step's part) or else a piece of a path or of the text.
fn section_lines(
    db: &Db,
    plan_id: i64,
    ix: &Index,
    section: &str,
    filter: &str,
) -> Res<Vec<String>> {
    let steps = db::steps(db, plan_id)?;
    let pieces = super::pieces::of_plan(db, plan_id)?;
    let f = filter.trim();
    let by_step = steps.iter().find(|s| !f.is_empty() && s.number == f);
    let fl = f.to_lowercase();
    let has = |t: &str| fl.is_empty() || t.to_lowercase().contains(&fl);
    Ok(match section {
        "code_map" => {
            let files = by_step.map(|s| ix.files_of(s.id));
            ix.code_map
                .iter()
                .filter(|m| match &files {
                    Some(fs) => fs.contains(&m.path),
                    None => has(&m.path),
                })
                .map(|m| map_line(m, MAP_SYMBOLS))
                .collect()
        }
        "steps" => steps
            .iter()
            .filter(|s| !s.archived && s.status != Status::Dropped)
            .filter_map(|s| {
                let files = ix.files_of(s.id);
                let keep = match by_step {
                    Some(b) => b.id == s.id,
                    None => fl.is_empty() || files.iter().any(|p| has(p)),
                };
                keep.then(|| {
                    let mut l = format!("- {}. {} [{}]", s.number, s.title, s.status.as_str());
                    if !files.is_empty() {
                        l.push_str(&format!(" files: {}", files.join(", ")));
                    }
                    if let Some(ps) = pieces.get(&s.id).filter(|ps| ps.len() > 1) {
                        l.push_str(&format!(" pieces: {}", ps.len()));
                    }
                    l
                })
            })
            .collect(),
        "lanes" if ix.ordered => steps
            .iter()
            .filter(|s| {
                !s.archived && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
            })
            .filter(|s| by_step.is_none_or(|b| b.id == s.id))
            .map(|s| {
                let apart: Vec<String> = ix
                    .apart
                    .get(&s.id)
                    .into_iter()
                    .flatten()
                    .map(|a| format!("{} ({})", number_of(&steps, a.step_id), a.why))
                    .collect();
                if apart.is_empty() {
                    format!("- step {}: may run beside any other open step", s.number)
                } else {
                    format!(
                        "- step {}: not beside step {}",
                        s.number,
                        apart.join(", step ")
                    )
                }
            })
            .filter(|l| by_step.is_some() || has(l))
            .collect(),
        "step_pieces" => {
            let mut out = vec![format!(
                "Size rule: {} {}",
                super::pieces::size_rule(),
                super::pieces::MODEL_RULE
            )];
            for s in &steps {
                if by_step.is_some_and(|b| b.id != s.id) {
                    continue;
                }
                out.extend(
                    pieces
                        .get(&s.id)
                        .into_iter()
                        .flatten()
                        .map(|p| super::pieces::line(&s.number, p))
                        .filter(|l| by_step.is_some() || has(l)),
                );
            }
            out
        }
        "decisions" => decisions(db, plan_id, &steps)?
            .into_iter()
            .filter(|d| match by_step {
                Some(b) => d.step_id == Some(b.id),
                None => has(&d.text),
            })
            .map(|d| d.text)
            .collect(),
        "interfaces" => ix
            .interfaces
            .iter()
            .filter(|i| match by_step {
                Some(b) => i.step_id == b.id,
                None => has(&i.path) || has(&i.name),
            })
            .map(|i| interface_line(i, &steps))
            .collect(),
        "pieces" => {
            let mut out: Vec<String> = ix
                .pieces
                .iter()
                .map(|p| match p.as_str() {
                    Some(t) => format!("- {t}"),
                    None => format!("- {p}"),
                })
                .filter(|l| by_step.is_none() && has(l))
                .collect();
            for s in &steps {
                if by_step.is_some_and(|b| b.id != s.id) {
                    continue;
                }
                for p in pieces.get(&s.id).into_iter().flatten() {
                    if p.report.trim().is_empty() && p.state != super::pieces::FAILED {
                        continue;
                    }
                    let l = format!(
                        "- step {}, piece {}: {} [{}] {}",
                        s.number,
                        p.number,
                        p.title,
                        p.state,
                        p.report.trim().replace('\n', " / ")
                    );
                    if by_step.is_some() || has(&l) {
                        out.push(l.trim_end().to_string());
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    })
}

fn title_of(section: &str) -> Option<&'static str> {
    SECTIONS
        .iter()
        .find(|(k, _)| *k == section)
        .map(|(_, t)| *t)
}

/// `index_get`: one section of the plan's index, filtered by a step number or a piece of a path.
pub fn get(db: &Db, plan_id: i64, section: &str, filter: &str) -> Result<String, String> {
    let names: Vec<&str> = SECTIONS.iter().map(|(k, _)| *k).collect();
    let section = section.trim();
    let title = title_of(section).ok_or(format!(
        "No section \"{section}\". The sections are: {}.",
        names.join(", ")
    ))?;
    let e = |x: rusqlite::Error| format!("the runner's database: {x}");
    let ix = load(db, plan_id).map_err(e)?.unwrap_or_default();
    let lines = section_lines(db, plan_id, &ix, section, filter).map_err(e)?;
    let head = if filter.trim().is_empty() {
        format!("## {title}")
    } else {
        format!("## {title} ({})", filter.trim())
    };
    let body = if lines.is_empty() {
        "(nothing here yet)".to_string()
    } else {
        lines.join("\n")
    };
    Ok(format!("{head}\n{body}"))
}

/// The whole index as the file shows it.
pub fn text(db: &Db, plan_id: i64, ix: &Index) -> Res<String> {
    let plan = db::plan_get(db, plan_id)?;
    let mut out = format!(
        "# Plan index: {}\n\nWritten by the runner; read-only. In a step, index_get(section, filter) gives one section.\n",
        plan.title
    );
    for (k, title) in SECTIONS {
        let lines = section_lines(db, plan_id, ix, k, "")?;
        out.push_str(&format!("\n## {title}\n"));
        if lines.is_empty() {
            out.push_str("(nothing here yet)\n");
        }
        for l in lines {
            out.push_str(&l);
            out.push('\n');
        }
    }
    Ok(out)
}

/// Writes the index file again from what the database keeps now (after a step wrote its pieces).
pub fn rewrite(db: &Db, plan_id: i64) -> Result<(), String> {
    let ix = load(db, plan_id)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    render(db, plan_id, &ix)
}

/// Writes the index file (read-only) next to the database; a database in memory has none.
pub fn render(db: &Db, plan_id: i64, ix: &Index) -> Result<(), String> {
    let Some(path) = file_path(db, plan_id) else {
        return Ok(());
    };
    let body = text(db, plan_id, ix).map_err(|e| e.to_string())?;
    write_read_only(&path, &body)
}

pub(crate) fn write_read_only(path: &Path, body: &str) -> Result<(), String> {
    let e = |x: std::io::Error| format!("{}: {x}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(e)?;
    }
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perm = meta.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            std::fs::set_permissions(path, perm).map_err(e)?;
        }
    }
    std::fs::write(path, body).map_err(e)?;
    let mut perm = std::fs::metadata(path).map_err(e)?.permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(path, perm).map_err(e)
}

/// The step's slice of the index for its packet: its files in the code map and the interfaces of the steps it needs
/// (those not in its own files), under one line that points at `index_get`. Empty when the plan has no index yet.
pub fn slice(db: &Db, step: &Step) -> Res<Vec<String>> {
    let Some(ix) = load(db, step.plan_id)? else {
        return Ok(Vec::new());
    };
    let files = ix.files_of(step.id);
    let mut lines: Vec<String> = ix
        .code_map
        .iter()
        .filter(|m| files.contains(&m.path))
        .take(SLICE_FILES)
        .map(|m| map_line(m, SLICE_SYMBOLS))
        .collect();
    let steps = db::steps(db, step.plan_id)?;
    let needed: Vec<i64> = steps
        .iter()
        .filter(|s| step.needs.iter().any(|n| n.trim() == s.number))
        .map(|s| s.id)
        .collect();
    lines.extend(
        ix.interfaces
            .iter()
            .filter(|i| needed.contains(&i.step_id) && !files.contains(&i.path))
            .take(SLICE_INTERFACES)
            .map(|i| interface_line(i, &steps)),
    );
    Ok(lines)
}

/// A piece's slice of the index for its brief (lanes plan step 5): the code map lines of its files (a file given as a
/// part of a path matches the mapped paths that end with it) and the interfaces earlier steps added in them.
pub fn files_slice(db: &Db, plan_id: i64, files: &[String]) -> Res<Vec<String>> {
    let Some(ix) = load(db, plan_id)? else {
        return Ok(Vec::new());
    };
    let wanted: Vec<String> = files
        .iter()
        .map(|f| {
            f.trim()
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_string()
        })
        .filter(|f| !f.is_empty())
        .collect();
    let hit = |path: &str| {
        wanted
            .iter()
            .any(|f| path == f || path.ends_with(&format!("/{f}")))
    };
    let mut lines: Vec<String> = ix
        .code_map
        .iter()
        .filter(|m| hit(&m.path))
        .take(SLICE_FILES)
        .map(|m| map_line(m, SLICE_SYMBOLS))
        .collect();
    let steps = db::steps(db, plan_id)?;
    lines.extend(
        ix.interfaces
            .iter()
            .filter(|i| hit(&i.path))
            .take(SLICE_INTERFACES)
            .map(|i| interface_line(i, &steps)),
    );
    Ok(lines)
}

/// The step ids whose recorded choices a step's packet carries: its own and those of the steps it needs.
pub fn near_steps(db: &Db, step: &Step) -> Res<Vec<i64>> {
    let mut ids = vec![step.id];
    ids.extend(
        db::steps(db, step.plan_id)?
            .iter()
            .filter(|s| step.needs.iter().any(|n| n.trim() == s.number))
            .map(|s| s.id),
    );
    Ok(ids)
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
