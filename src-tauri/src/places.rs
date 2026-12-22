//! The places index (owner 2026-12-06): the folders and files on this machine that Jagnar has looked at, kept bit by
//! bit as it looks (never one big scan), so the next look starts where the thing is instead of searching for it. The
//! voice's "look into it" reads it first and adds to it; agents search it with the `places_search` tool.
//!
//! It belongs to this machine (paths mean nothing on another), so it is not part of the account memory and never
//! travels. A place that is gone is dropped when it is next found; nothing in it is a rule.

use crate::store::{Db, now};
use rusqlite::params;
use serde::Serialize;
use std::path::Path;

/// How many places are kept; past it, the least used and oldest go.
const KEEP: i64 = 5000;

/// Places one look touched, each `(path, kind)`.
pub type Seen = Vec<(String, &'static str)>;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Place {
    pub path: String,
    /// "folder" or "file".
    pub kind: String,
    pub uses: i64,
    pub seen_at: i64,
}

/// Notes places seen (each `(path, kind)`): a new one is added, a known one counts one more use.
pub fn note(db: &Db, seen: &[(String, &str)]) -> Result<(), String> {
    if seen.is_empty() {
        return Ok(());
    }
    let conn = db.conn();
    let at = now();
    for (path, kind) in seen {
        let path = clean(path);
        if path.is_empty() {
            continue;
        }
        conn.execute(
            "INSERT INTO places (path, kind, uses, seen_at) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(path) DO UPDATE SET uses = uses + 1, seen_at = ?3",
            params![path, kind, at],
        )
        .map_err(|e| e.to_string())?;
    }
    conn.execute(
        "DELETE FROM places WHERE path NOT IN
         (SELECT path FROM places ORDER BY uses DESC, seen_at DESC LIMIT ?1)",
        params![KEEP],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// A path as kept: trimmed, without a trailing separator, wildcards cut off at the last whole folder.
fn clean(path: &str) -> String {
    let p = path.trim();
    let p = match p.find(['*', '?', '{', '[']) {
        Some(i) => &p[..p[..i].rfind(['/', '\\']).unwrap_or(0)],
        None => p,
    };
    let p = p.trim_end_matches(['/', '\\']);
    // A bare drive ("E:") or root says nothing about where a thing is.
    if p.len() <= 2 {
        String::new()
    } else {
        p.to_string()
    }
}

/// A word as it sounds, roughly: its consonants, repeats once ("Jugner" and "Jagnar" are both "jgnr"), so a name
/// misheard by speech recognition still finds its place.
pub(crate) fn sound(word: &str) -> String {
    let mut out = String::new();
    for c in word.to_lowercase().chars().filter(|c| c.is_alphanumeric()) {
        if "aeiouy".contains(c) || out.ends_with(c) {
            continue;
        }
        out.push(c);
    }
    out
}

/// The words of a question worth matching (three letters or more, not the common ones).
fn words(text: &str) -> Vec<String> {
    const SKIP: [&str; 24] = [
        "the", "and", "does", "did", "have", "has", "what", "where", "which", "this", "that",
        "with", "for", "from", "into", "about", "project", "folder", "file", "files", "my",
        "built", "yet", "there",
    ];
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3 && !SKIP.contains(&w.as_str()))
        .collect()
}

/// How well a place's path fits the words: a folder or file name that is a word (or sounds like it) counts most.
fn fit(path: &str, words: &[String]) -> f64 {
    let parts: Vec<String> = path
        .split(['/', '\\'])
        .map(str::to_lowercase)
        .filter(|p| !p.is_empty())
        .collect();
    let last = parts.len().saturating_sub(1);
    let mut score = 0.0;
    for w in words {
        let ws = sound(w);
        let mut best: f64 = 0.0;
        for (i, p) in parts.iter().enumerate() {
            let stem = p.rsplit_once('.').map(|(s, _)| s).unwrap_or(p);
            let near_end = if i == last { 1.0 } else { 0.7 };
            let s = if stem == w {
                3.0
            } else if ws.len() >= 3 && sound(stem) == ws {
                2.5
            } else if stem.contains(w.as_str()) {
                1.5
            } else {
                0.0
            };
            best = best.max(s * near_end);
        }
        score += best;
    }
    score
}

/// The places that fit a question best (gone ones are dropped from the index on the way).
pub fn find(db: &Db, text: &str, limit: usize) -> Result<Vec<Place>, String> {
    let words = words(text);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let all: Vec<Place> = {
        let conn = db.conn();
        let mut st = conn
            .prepare("SELECT path, kind, uses, seen_at FROM places")
            .map_err(|e| e.to_string())?;
        st.query_map([], |r| {
            Ok(Place {
                path: r.get(0)?,
                kind: r.get(1)?,
                uses: r.get(2)?,
                seen_at: r.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?
        .flatten()
        .collect()
    };
    let mut scored: Vec<(f64, Place)> = all
        .into_iter()
        .map(|p| (fit(&p.path, &words), p))
        .filter(|(s, _)| *s > 0.0)
        .collect();
    scored.sort_by(|a, b| {
        let ka = a.0 + (a.1.uses as f64).ln_1p() * 0.2;
        let kb = b.0 + (b.1.uses as f64).ln_1p() * 0.2;
        kb.total_cmp(&ka)
    });
    let mut out = Vec::new();
    let mut gone = Vec::new();
    for (_, p) in scored {
        if out.len() >= limit {
            break;
        }
        if Path::new(&p.path).exists() {
            out.push(p);
        } else {
            gone.push(p.path);
        }
    }
    if !gone.is_empty() {
        let conn = db.conn();
        for g in gone {
            let _ = conn.execute("DELETE FROM places WHERE path = ?1", params![g]);
        }
    }
    Ok(out)
}

/// The places one step of a look touched (a line of Claude Code's stream): a file read and its folder, a folder
/// searched.
pub fn seen_in_step(line: &serde_json::Value) -> Seen {
    let mut v = Vec::new();
    if line["type"] != "assistant" {
        return v;
    }
    for c in line["message"]["content"].as_array().into_iter().flatten() {
        if c["type"] != "tool_use" {
            continue;
        }
        let i = &c["input"];
        match c["name"].as_str() {
            Some("Read") => {
                if let Some(f) = i["file_path"].as_str() {
                    v.push((f.to_string(), "file"));
                    if let Some(d) = Path::new(f).parent() {
                        v.push((d.display().to_string(), "folder"));
                    }
                }
            }
            Some("Glob" | "Grep") => {
                if let Some(p) = i["path"].as_str() {
                    v.push((p.to_string(), "folder"));
                }
            }
            _ => {}
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_misheard_name_still_finds_its_place() {
        assert_eq!(sound("Jugner"), sound("jagnar"));
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let jagnar = dir.path().join("Projects").join("jagnar");
        let other = dir.path().join("Projects").join("stackwick");
        std::fs::create_dir_all(&jagnar).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let j = jagnar.display().to_string();
        note(
            &db,
            &[
                (j.clone(), "folder"),
                (other.display().to_string(), "folder"),
            ],
        )
        .unwrap();
        let found = find(&db, "Does my Jugner project have an extension system?", 5).unwrap();
        assert_eq!(found.first().map(|p| p.path.as_str()), Some(j.as_str()));
        assert!(find(&db, "what is the weather", 5).unwrap().is_empty());
    }

    #[test]
    fn places_count_uses_and_gone_ones_are_dropped() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        let n = notes.display().to_string();
        note(&db, &[(n.clone(), "folder")]).unwrap();
        note(&db, &[(format!("{n}/"), "folder")]).unwrap();
        assert_eq!(find(&db, "notes", 5).unwrap()[0].uses, 2);
        std::fs::remove_dir(&notes).unwrap();
        assert!(find(&db, "notes", 5).unwrap().is_empty());
        let left: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM places", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "a gone place leaves the index");
    }

    #[test]
    fn a_look_step_gives_the_places_it_touched() {
        let step = json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Read","input":{"file_path":"E:/Projects/jagnar/README.md"}},
            {"type":"tool_use","name":"Glob","input":{"pattern":"**/*.md","path":"E:/Projects/jagnar/docs"}}
        ]}});
        let seen = seen_in_step(&step);
        assert_eq!(
            seen,
            vec![
                ("E:/Projects/jagnar/README.md".to_string(), "file"),
                ("E:/Projects/jagnar".to_string(), "folder"),
                ("E:/Projects/jagnar/docs".to_string(), "folder"),
            ]
        );
        assert_eq!(clean("E:/Projects/**/x"), "E:/Projects");
        assert_eq!(clean("E:\\"), "");
    }
}
