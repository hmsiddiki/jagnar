//! PLAN-RUNNER-LANES step 4: a big step is split into pieces by its own agent (`pieces_plan`). Each piece has a title,
//! its files, the pieces it needs, a run mode and a suggested model, kept in `v2_pieces` and shown in the plan's index.
//! A step with no piece or one piece runs as one session, as before; the runner starts pieces from step 5 on.

use super::db::{self, Res};
use crate::store::{Db, now};
use rusqlite::{Row, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How a piece may run beside the step's other pieces: `together` beside the other ready pieces, `in_order` after
/// the pieces numbered before it, `alone` with nothing else running.
pub const MODES: &[&str] = &["together", "in_order", "alone"];
/// A piece nothing has started yet; only these are replaced when the agent writes its pieces again.
pub const PLANNED: &str = "planned";
/// The timeline line when a step's agent wrote its pieces.
pub const PLANNED_EVENT: &str = "pieces_planned";
/// What a fresh piece session costs before it does anything, in tokens (docs/test-plans/bank/LANES-MEASURE.md: 21-22k
/// for every fresh session).
pub const PIECE_START_TOKENS: u32 = 22_000;

/// When a step is split (decision D4), told to every step's first session and written in the plan's index.
pub fn size_rule() -> String {
    format!(
        "Split a step into pieces (pieces_plan) only when it is big: several parts that do not depend on each other, \
         across many files, more than one session's worth of work. Each piece starts a fresh session, and a fresh \
         session costs about {}k tokens before it does any work, so a small step stays whole: do it yourself in this \
         session and do not call pieces_plan. A step with no piece or one piece runs as one session.",
        PIECE_START_TOKENS / 1000
    )
}

/// The model each piece is suggested (a suggestion only; the owner's settings decide).
pub const MODEL_RULE: &str = "Suggest a model for each piece: a small one for docs and small edits, a mid one for \
code, the strongest for hard design. It is a suggestion only; the owner's settings decide.";

/// A piece of a step, as kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub id: i64,
    pub plan_id: i64,
    pub step_id: i64,
    pub number: i64,
    pub title: String,
    pub files: Vec<String>,
    /// The numbers of the pieces of the same step it needs.
    pub needs: Vec<i64>,
    pub mode: String,
    /// The suggested model; empty: the step's own.
    pub model: String,
    pub state: String,
    pub report: String,
}

/// A piece as the step's agent writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewPiece {
    pub number: i64,
    pub title: String,
    pub files: Vec<String>,
    pub needs: Vec<i64>,
    pub mode: String,
    pub model: String,
}

fn list_of<T: serde::de::DeserializeOwned>(s: String) -> Vec<T> {
    serde_json::from_str(&s).unwrap_or_default()
}

fn piece_row(r: &Row) -> rusqlite::Result<Piece> {
    Ok(Piece {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        step_id: r.get(2)?,
        number: r.get(3)?,
        title: r.get(4)?,
        files: list_of(r.get(5)?),
        needs: list_of(r.get(6)?),
        mode: r.get(7)?,
        model: r.get(8)?,
        state: r.get(9)?,
        report: r.get(10)?,
    })
}

const COLS: &str = "id, plan_id, step_id, number, title, files, needs, mode, model, state, report";

/// A step's pieces, by number.
pub fn of_step(db: &Db, step_id: i64) -> Res<Vec<Piece>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {COLS} FROM v2_pieces WHERE step_id = ?1 ORDER BY number"
    ))?;
    let rows = q.query_map([step_id], piece_row)?;
    rows.collect()
}

/// All the pieces of a plan, by step id, each step's by number.
pub fn of_plan(db: &Db, plan_id: i64) -> Res<BTreeMap<i64, Vec<Piece>>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {COLS} FROM v2_pieces WHERE plan_id = ?1 ORDER BY step_id, number"
    ))?;
    let rows = q.query_map([plan_id], piece_row)?;
    let mut out: BTreeMap<i64, Vec<Piece>> = BTreeMap::new();
    for p in rows {
        let p = p?;
        out.entry(p.step_id).or_default().push(p);
    }
    Ok(out)
}

/// Sets a piece's state and report (the runner, from step 5 on).
pub fn set_state(db: &Db, step_id: i64, number: i64, state: &str, report: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_pieces SET state = ?3, report = ?4, updated_at = ?5 WHERE step_id = ?1 AND number = ?2",
        params![step_id, number, state, report, now()],
    )?;
    Ok(())
}

/// The mode as kept: "in order" and "in-order" are `in_order`; empty is `in_order`.
pub fn mode_of(raw: &str) -> Option<String> {
    let m = raw.trim().to_lowercase().replace([' ', '-'], "_");
    let m = if m.is_empty() { "in_order".into() } else { m };
    MODES.contains(&m.as_str()).then_some(m)
}

/// Checks a step's pieces: numbers from 1 and unique, a title and at least one file each, a known mode, needs that
/// name other pieces of the same list, and no loop through the needs. `kept` are the started pieces the list keeps.
pub fn validate(new: &[NewPiece], kept: &[Piece]) -> Result<(), String> {
    let mut numbers: BTreeSet<i64> = kept.iter().map(|p| p.number).collect();
    for p in new {
        if p.number < 1 {
            return Err(format!("Piece numbers start at 1 (got {}).", p.number));
        }
        if !numbers.insert(p.number) {
            return Err(format!("Piece {} is named twice.", p.number));
        }
        if p.title.trim().is_empty() {
            return Err(format!("Piece {} has no title.", p.number));
        }
        if p.files.iter().all(|f| f.trim().is_empty()) {
            return Err(format!(
                "Piece {} names no file: give the files it works on.",
                p.number
            ));
        }
        if mode_of(&p.mode).is_none() {
            return Err(format!(
                "Piece {} has mode \"{}\"; the modes are {}.",
                p.number,
                p.mode,
                MODES.join(", ")
            ));
        }
    }
    let needs: BTreeMap<i64, Vec<i64>> = kept
        .iter()
        .map(|p| (p.number, p.needs.clone()))
        .chain(new.iter().map(|p| (p.number, p.needs.clone())))
        .collect();
    for (n, ns) in &needs {
        for x in ns {
            if x == n {
                return Err(format!("Piece {n} needs itself."));
            }
            if !needs.contains_key(x) {
                return Err(format!(
                    "Piece {n} needs piece {x}, which is not in the list."
                ));
            }
        }
    }
    if let Some(cycle) = a_loop(&needs) {
        return Err(format!(
            "The needs go round in a loop: {}. A piece cannot wait for itself.",
            cycle
                .iter()
                .map(|n| format!("piece {n}"))
                .collect::<Vec<_>>()
                .join(" -> ")
        ));
    }
    Ok(())
}

/// A loop through the needs, as the pieces on it (the first one repeated at the end), if there is one.
fn a_loop(needs: &BTreeMap<i64, Vec<i64>>) -> Option<Vec<i64>> {
    // 0: not seen, 1: on the path, 2: done.
    fn visit(
        n: i64,
        needs: &BTreeMap<i64, Vec<i64>>,
        mark: &mut BTreeMap<i64, u8>,
        path: &mut Vec<i64>,
    ) -> Option<Vec<i64>> {
        match mark.get(&n).copied().unwrap_or(0) {
            1 => {
                let at = path.iter().position(|x| *x == n).unwrap_or(0);
                let mut c = path[at..].to_vec();
                c.push(n);
                return Some(c);
            }
            2 => return None,
            _ => {}
        }
        mark.insert(n, 1);
        path.push(n);
        for x in needs.get(&n).into_iter().flatten() {
            if let Some(c) = visit(*x, needs, mark, path) {
                return Some(c);
            }
        }
        path.pop();
        mark.insert(n, 2);
        None
    }
    let mut mark = BTreeMap::new();
    for n in needs.keys() {
        let mut path = Vec::new();
        if let Some(c) = visit(*n, needs, &mut mark, &mut path) {
            return Some(c);
        }
    }
    None
}

/// What `write` did.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// The step's pieces now.
    pub pieces: Vec<Piece>,
    /// Started pieces the new list named again; they are kept as they were.
    pub kept_started: Vec<i64>,
}

/// Writes a step's pieces: the pieces nothing has started yet are replaced by `new`; a started piece is kept as it
/// was, and the new list's entry with its number is left out. The list is checked first (`validate`).
pub fn write(db: &Db, plan_id: i64, step_id: i64, new: &[NewPiece]) -> Result<Written, String> {
    let e = |x: rusqlite::Error| format!("the runner's database: {x}");
    let kept: Vec<Piece> = of_step(db, step_id)
        .map_err(e)?
        .into_iter()
        .filter(|p| p.state != PLANNED)
        .collect();
    let started: BTreeSet<i64> = kept.iter().map(|p| p.number).collect();
    let kept_started: Vec<i64> = new
        .iter()
        .map(|p| p.number)
        .filter(|n| started.contains(n))
        .collect();
    let fresh: Vec<NewPiece> = new
        .iter()
        .filter(|p| !started.contains(&p.number))
        .cloned()
        .collect();
    validate(&fresh, &kept)?;
    {
        let mut c = db.conn();
        let tx = c.transaction().map_err(e)?;
        tx.execute(
            "DELETE FROM v2_pieces WHERE step_id = ?1 AND state = ?2",
            params![step_id, PLANNED],
        )
        .map_err(e)?;
        let at = now();
        for p in &fresh {
            let files: Vec<&str> = p
                .files
                .iter()
                .map(|f| f.trim())
                .filter(|f| !f.is_empty())
                .collect();
            tx.execute(
                "INSERT INTO v2_pieces (plan_id, step_id, number, title, files, needs, mode, model, state, report,
                                        created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '', ?10, ?10)",
                params![
                    plan_id,
                    step_id,
                    p.number,
                    p.title.trim(),
                    json!(files).to_string(),
                    json!(p.needs).to_string(),
                    mode_of(&p.mode).unwrap_or_else(|| "in_order".into()),
                    p.model.trim(),
                    PLANNED,
                    at
                ],
            )
            .map_err(e)?;
        }
        tx.commit().map_err(e)?;
    }
    Ok(Written {
        pieces: of_step(db, step_id).map_err(e)?,
        kept_started,
    })
}

/// The pieces as `pieces_plan` takes them (`pieces`: a list of {number, title, files, needs, mode, model}).
pub fn from_args(args: &Value) -> Result<Vec<NewPiece>, String> {
    let Some(list) = args["pieces"].as_array() else {
        return Err("Give the pieces (pieces), a list; an empty list keeps the step whole.".into());
    };
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let number = |v: &Value| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    };
    let mut out = Vec::new();
    for (i, p) in list.iter().enumerate() {
        let n = number(&p["number"]).unwrap_or(i as i64 + 1);
        let files = match &p["files"] {
            Value::Array(a) => a.iter().map(text).collect(),
            Value::String(s) => s.split([',', '\n']).map(|f| f.trim().to_string()).collect(),
            _ => Vec::new(),
        };
        let needs = match &p["needs"] {
            Value::Array(a) => a
                .iter()
                .map(|x| number(x).ok_or(format!("Piece {n}: needs are piece numbers.")))
                .collect::<Result<Vec<_>, _>>()?,
            Value::Null => Vec::new(),
            x => vec![number(x).ok_or(format!("Piece {n}: needs are piece numbers."))?],
        };
        out.push(NewPiece {
            number: n,
            title: text(&p["title"]),
            files,
            needs,
            mode: text(&p["mode"]),
            model: text(&p["model"]),
        });
    }
    Ok(out)
}

/// A piece in a line, for the index and the tool's answer.
pub fn line(step_number: &str, p: &Piece) -> String {
    let mut l = format!(
        "- step {step_number}, piece {}: {} [{}, {}",
        p.number, p.title, p.state, p.mode
    );
    if !p.model.is_empty() {
        l.push_str(&format!(", suggested model {}", p.model));
    }
    l.push_str(&format!("] files: {}", p.files.join(", ")));
    if !p.needs.is_empty() {
        let ns: Vec<String> = p.needs.iter().map(|n| n.to_string()).collect();
        l.push_str(&format!("; needs piece {}", ns.join(", ")));
    }
    l
}

/// `pieces_plan`'s answer: the pieces kept, or that the step stays whole.
pub fn answer(step: &db::Step, w: &Written) -> String {
    let mut out = match w.pieces.len() {
        0 => "No pieces: the step stays whole and you do it in this session.".to_string(),
        1 => "One piece: the step stays whole and you do it in this session.".to_string(),
        n => format!(
            "{n} pieces kept. Until the runner starts pieces in sessions of their own, do them yourself in this \
             session, in the order their needs and modes give."
        ),
    };
    for p in &w.pieces {
        out.push('\n');
        out.push_str(&line(&step.number, p));
    }
    if !w.kept_started.is_empty() {
        let ns: Vec<String> = w.kept_started.iter().map(|n| n.to_string()).collect();
        out.push_str(&format!(
            "\nPiece {} had started and is kept as it was.",
            ns.join(", ")
        ));
    }
    out
}

#[cfg(test)]
#[path = "pieces_tests.rs"]
mod tests;
