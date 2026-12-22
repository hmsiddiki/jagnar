//! Finding a project, plan, task, reminder or memory note by name for the voice (PLAN-VOICE-HANDS 23, owner
//! 2026-12-22). The voice names something ("tell me about the Jagnar mobile project"); the name is matched here, in
//! code and with no model, against Jagnar's own lists, by how it sounds (the same rough sound as the places index, so
//! "Jugner" finds Jagnar). One clear match is found; two or more that sound alike are asked about, never guessed; none
//! is said to be unknown. The user's answers are kept in the voice settings (`found_names`, heard form -> meant item)
//! so the same heard form picks its item directly next time and asking grows rare.
//!
//! What a found item is used for comes later: a project is studied in step 24, things are done about it in step 26;
//! both start from the `kind` and `id` given here.

use crate::store::Db;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// The kinds that can be found.
pub const KINDS: [&str; 5] = ["project", "plan", "task", "reminder", "note"];
/// How well a name must fit to count at all (1.0 = the same words).
pub const MIN_SCORE: f64 = 0.6;
/// Matches within this much of the best one sound alike: the user is asked which one is meant.
pub const CLOSE: f64 = 0.12;
/// How many choices a question names at most.
pub const MAX_CHOICES: usize = 4;
/// The longest detail given with a found item.
const DETAIL_MAX: usize = 200;

/// Words that say what kind of thing is meant, not which one ("the voice hands plan").
const FILLER: [&str; 20] = [
    "the", "a", "an", "my", "our", "of", "for", "about", "called", "named", "in", "project",
    "projects", "plan", "task", "reminder", "note", "notes", "memory", "md",
];

/// One thing Jagnar knows, as the voice can name it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: String,
    pub id: String,
    pub name: String,
    /// A short line for the voice: a project's folder, a plan's file, when a task runs, a note's words.
    #[serde(default)]
    pub detail: String,
    /// The words that name it (a plan: its file name), when they differ from `name`.
    #[serde(skip)]
    pub words: String,
    /// Words that may come with the name without counting against it (a plan: its project's name).
    #[serde(skip)]
    pub also: String,
}

/// A heard form the user answered once: what they meant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    pub heard: String,
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// What a lookup came to: "found" (one item), "ask" (the items that sound alike, best first) or "none".
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub result: &'static str,
    pub items: Vec<Item>,
    /// The heard form as kept for learning (lower case, filler words left out).
    pub key: String,
    /// Picked by an answer the user gave before.
    pub learned: bool,
    /// A learned item that no longer exists: its pair is forgotten and the name is matched afresh.
    pub gone: bool,
}

/// The words of a name, lower case, without filler words (all of them kept when nothing else is left).
fn name_words(text: &str) -> Vec<String> {
    let all: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let kept: Vec<String> = all
        .iter()
        .filter(|w| !FILLER.contains(&w.as_str()))
        .cloned()
        .collect();
    if kept.is_empty() { all } else { kept }
}

/// A heard name as kept for learning: its words, lower case, filler words left out.
pub fn key_of(heard: &str) -> String {
    name_words(heard).join(" ")
}

/// How well two words fit: the same, the same sound, or one the start of the other.
fn word_fit(heard: &str, name: &str) -> f64 {
    if heard == name {
        return 1.0;
    }
    let (hs, ns) = (crate::places::sound(heard), crate::places::sound(name));
    if hs.len() >= 2 && hs == ns {
        return 0.85;
    }
    let shorter = heard.chars().count().min(name.chars().count());
    if shorter >= 4 && (heard.starts_with(name) || name.starts_with(heard)) {
        return 0.7;
    }
    0.0
}

/// How well a heard name fits an item, from 0 to 1: every heard word should be in the name (or sound like a word of
/// it), and a name with many words not heard fits less ("Jagnar" fits Jagnar better than Jagnar mobile).
pub fn score(heard: &str, item: &Item) -> f64 {
    let names = name_words(if item.words.is_empty() {
        &item.name
    } else {
        &item.words
    });
    let also = name_words(&item.also);
    let mut heard_words = name_words(heard);
    if names.is_empty() || heard_words.is_empty() {
        return 0.0;
    }
    // The whole name run together: "q commerce" is qCommerce, "jag nar" is Jagnar.
    let (hj, nj) = (heard_words.concat(), names.concat());
    let joined = if hj == nj {
        1.0
    } else if crate::places::sound(&hj).len() >= 3
        && crate::places::sound(&hj) == crate::places::sound(&nj)
    {
        0.9
    } else {
        0.0
    };
    // A plan's project named with it ("the voice hands plan of Jagnar") neither counts nor hurts, but tips the scale.
    let before = heard_words.len();
    if !also.is_empty() {
        heard_words.retain(|h| {
            !also.iter().any(|a| word_fit(h, a) >= 0.85)
                || names.iter().any(|n| word_fit(h, n) > 0.0)
        });
    }
    let bonus = if heard_words.len() < before {
        0.05
    } else {
        0.0
    };
    if heard_words.is_empty() {
        return joined;
    }
    let mut sum = 0.0;
    let mut hit = vec![false; names.len()];
    for h in &heard_words {
        let mut best: f64 = 0.0;
        let mut at = None;
        for (i, n) in names.iter().enumerate() {
            let f = word_fit(h, n);
            if f > best {
                best = f;
                at = Some(i);
            }
        }
        if let Some(i) = at {
            hit[i] = true;
        }
        sum += best;
    }
    let cover = sum / heard_words.len() as f64;
    let name_cover = hit.iter().filter(|h| **h).count() as f64 / names.len() as f64;
    let words = cover * (0.6 + 0.4 * name_cover);
    (words.max(joined) + bonus).min(1.0)
}

/// The lookup itself, on lists already read: a learned answer first, then the best fits.
pub fn pick(heard: &str, kind: &str, items: &[Item], learned: &[Learned]) -> Found {
    let key = key_of(heard);
    let mut gone = false;
    // The heard form is what was learned: the kind the voice guessed this time does not matter.
    if let Some(l) = learned.iter().find(|l| key_of(&l.heard) == key) {
        match items.iter().find(|i| i.kind == l.kind && i.id == l.id) {
            Some(i) => {
                return Found {
                    result: "found",
                    items: vec![i.clone()],
                    key,
                    learned: true,
                    gone: false,
                };
            }
            None => gone = true,
        }
    }
    let of_kind: Vec<&Item> = items
        .iter()
        .filter(|i| kind.is_empty() || i.kind == kind)
        .collect();
    let mut scored = best_fits(heard, &of_kind);
    // The kind the voice gave may be wrong (a project called a plan): the name is looked for among everything then.
    if scored.is_empty() && !kind.is_empty() {
        scored = best_fits(heard, &items.iter().collect::<Vec<_>>());
    }
    let result = match scored.len() {
        0 => "none",
        1 => "found",
        _ => "ask",
    };
    Found {
        result,
        items: scored.into_iter().take(MAX_CHOICES).cloned().collect(),
        key,
        learned: false,
        gone,
    }
}

/// The items that fit well enough and as well as the best one (within CLOSE), best first.
fn best_fits<'a>(heard: &str, items: &[&'a Item]) -> Vec<&'a Item> {
    let mut scored: Vec<(f64, &Item)> = items
        .iter()
        .map(|i| (score(heard, i), *i))
        .filter(|(s, _)| *s >= MIN_SCORE)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let Some(&(top, _)) = scored.first() else {
        return Vec::new();
    };
    scored
        .into_iter()
        .take_while(|(s, _)| top - s <= CLOSE)
        .map(|(_, i)| i)
        .collect()
}

/// A plan file's name as words: "docs/PLAN-VOICE-HANDS.md" is "PLAN VOICE HANDS".
fn plan_title(rel: &str) -> String {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    let stem = file
        .strip_suffix(".md")
        .or_else(|| file.strip_suffix(".MD"))
        .unwrap_or(file);
    stem.replace(['-', '_', '.'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Jagnar's own lists as items: projects, the plan files of known projects (only when plans may be meant: reading
/// them walks each project's folder), tasks and reminders, and the memory notes (skills are the voice's own list).
pub fn items(db: &Db, kind: &str) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    let projects: Vec<_> = crate::projects::list(db)?
        .into_iter()
        .filter(|p| !p.missing && p.id != crate::projects::TASKS_PROJECT)
        .collect();
    for p in &projects {
        out.push(Item {
            kind: "project".into(),
            id: p.id.clone(),
            name: p.name.clone(),
            detail: crate::projects::display_path(Path::new(&p.path)),
            words: String::new(),
            also: String::new(),
        });
    }
    if kind.is_empty() || kind == "plan" {
        for p in &projects {
            for rel in crate::files::plan_files(Path::new(&p.path)).unwrap_or_default() {
                let title = plan_title(&rel);
                out.push(Item {
                    kind: "plan".into(),
                    id: format!("{}:{rel}", p.id),
                    name: format!("{title} in {}", p.name),
                    detail: crate::projects::display_path(&Path::new(&p.path).join(&rel)),
                    words: title,
                    also: p.name.clone(),
                });
            }
        }
    }
    for t in crate::tasks::list(db)? {
        let when = crate::master::task_when_text(&json!(t.schedule));
        let state = if t.state == "on" {
            String::new()
        } else {
            format!(", {}", t.state)
        };
        out.push(Item {
            kind: if t.kind == "reminder" {
                "reminder"
            } else {
                "task"
            }
            .into(),
            id: t.id.clone(),
            name: t.title.clone(),
            detail: crate::voice_thin::cut(&format!("{when}{state}"), DETAIL_MAX),
            words: String::new(),
            also: String::new(),
        });
    }
    for e in crate::memory::list(db, None, false)? {
        if e.kind == "skill" || e.status != "active" {
            continue;
        }
        out.push(Item {
            kind: "note".into(),
            id: e.id.clone(),
            name: e.title.clone(),
            detail: crate::voice_thin::cut(&e.body, DETAIL_MAX),
            words: String::new(),
            also: String::new(),
        });
    }
    Ok(out)
}

/// The learned pairs in the voice settings (anything of another shape is passed over).
pub fn learned_of(settings: &Value) -> Vec<Learned> {
    settings["found_names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .collect()
}

/// The voice's lookup (`voice_find`): the name as heard, the kind when the voice knows it ("" = any).
pub fn find(db: &Db, settings: &Value, name: &str, kind: &str) -> Result<Found, String> {
    let kind = if KINDS.contains(&kind) { kind } else { "" };
    let mut all = items(db, kind)?;
    // A plan learned for this heard form is still found when the voice gave another kind.
    let learned = learned_of(settings);
    let key = key_of(name);
    let plans_read = kind.is_empty() || kind == "plan";
    if !plans_read
        && learned
            .iter()
            .any(|l| l.kind == "plan" && key_of(&l.heard) == key)
    {
        all = items(db, "")?;
    }
    Ok(pick(name, kind, &all, &learned))
}

/// At most this many named items are given back for one turn.
pub const NAMED_MAX: usize = 3;

/// The projects, tasks and reminders whose whole name is in what the user said, word for word (filler words left
/// out on both sides; a name shorter than 4 letters never counts). No model tokens: the voice uses it to see that a
/// talk named one of these without a lookup, and the judge then looks it up (PLAN-VOICE-HANDS 27). Plans and notes are
/// left to the talker's own lookup: their names are titles the user rarely says word for word.
pub fn named_in(heard: &str, items: &[Item]) -> Vec<Item> {
    let words = name_words(heard);
    let mut out: Vec<Item> = Vec::new();
    for i in items {
        if !matches!(i.kind.as_str(), "project" | "task" | "reminder") {
            continue;
        }
        let name = name_words(&i.name);
        if name.is_empty() || name.concat().chars().count() < 4 || name.len() > words.len() {
            continue;
        }
        if words.windows(name.len()).any(|w| w == name.as_slice())
            && !out.iter().any(|o| o.id == i.id)
        {
            out.push(i.clone());
            if out.len() == NAMED_MAX {
                break;
            }
        }
    }
    out
}

/// The voice's check for names said without a lookup (`voice_named`).
pub fn named(db: &Db, heard: &str) -> Result<Vec<Item>, String> {
    Ok(named_in(heard, &items(db, "task")?))
}

#[cfg(test)]
#[path = "voice_find_tests.rs"]
mod tests;
