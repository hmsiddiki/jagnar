//! PLAN-RUNNER-LANES step 4: a big step is split into pieces by its own agent (`pieces_plan`). Each piece has a title,
//! its files, the pieces it needs, a run mode and a suggested model, kept in `v2_pieces` and shown in the plan's index.
//! A step with no piece or one piece runs as one session, as before. With more, the runner runs each piece in a fresh
//! session of its own when the step's turn ends (step 5, `run_pieces` in run.rs): needs first, then in number order,
//! one at a time. A piece ends with its report (`piece_done`); the step's own session then goes on with the reports.

use super::db::{self, Res};
use crate::store::{Db, now};
use rusqlite::{Row, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How a piece may run beside the step's other pieces: `together` beside the other ready pieces, `in_order` after
/// the pieces numbered before it, `alone` with nothing else running.
pub const MODES: &[&str] = &["together", "in_order", "alone"];
/// A piece nothing has started yet; these (and failed ones) are replaced when the agent writes its pieces again.
pub const PLANNED: &str = "planned";
/// A piece whose session is at work, or was cut by a Stop or a Pause (it runs again when the run goes on).
pub const RUNNING: &str = "running";
/// A piece whose session ended with its report.
pub const DONE: &str = "done";
/// A piece whose session failed or ended without a report; it goes back to the step's agent.
pub const FAILED: &str = "failed";
/// The timeline lines of a piece's run.
pub const STARTED_EVENT: &str = "piece_started";
pub const DONE_EVENT: &str = "piece_done";
pub const FAILED_EVENT: &str = "piece_failed";
/// The piece's session wrote its report (`piece_done`).
pub const REPORTED_EVENT: &str = "piece_reported";
/// What a piece's session is told when the owner pauses or stops the run while it works: its piece stays unfinished
/// and a fresh session does it when the run goes on.
pub const PAUSE_ASK: &str = "(Jagnar: the owner pauses the run now. Finish only the edit you are making so no file is \
left half-written; do not start anything new. Then call piece_done with what is done so far and what is left, and \
stop. When the run goes on, a fresh session finishes this piece from your report.)";
pub const STOP_ASK: &str = "(Jagnar: the owner stops the run now. Finish only the edit you are making so no file is \
left half-written; do not start anything new. Then call piece_done with what is done so far and what is left, and \
stop. When the run goes on, a fresh session finishes this piece from your report.)";
/// The most characters of a piece's report the step's session is given (the whole one is in the index).
const REPORT_CHARS: usize = 800;
/// The most characters of the step's goal a piece's brief carries.
const GOAL_CHARS: usize = 400;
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

/// Told to every step's and piece's session: text first, a picture only when text cannot answer.
pub const TEXT_FIRST_RULE: &str = "Read a page or the screen as text first (browser_read, browser_fields, the text \
describe gives); take a screenshot only when the text cannot answer the question. For work on a page or the \
screen (clicking, filling forms, looking something up), send the job in plain words to browser_do or screen_do: a \
small model does it and you get text back, never a picture.";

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

/// Whether a piece may be replaced when the agent writes its pieces again: nothing started it, or it failed.
pub fn replaceable(state: &str) -> bool {
    state == PLANNED || state == FAILED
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

/// Writes a step's pieces: the pieces nothing has started yet, and the failed ones, are replaced by `new`; a running
/// or done piece is kept as it was, and the new list's entry with its number is left out. The list is checked first
/// (`validate`).
pub fn write(db: &Db, plan_id: i64, step_id: i64, new: &[NewPiece]) -> Result<Written, String> {
    let e = |x: rusqlite::Error| format!("the runner's database: {x}");
    let kept: Vec<Piece> = of_step(db, step_id)
        .map_err(e)?
        .into_iter()
        .filter(|p| !replaceable(&p.state))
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
            "DELETE FROM v2_pieces WHERE step_id = ?1 AND state IN (?2, ?3)",
            params![step_id, PLANNED, FAILED],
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
            "{n} pieces kept. End your turn now and do not do them yourself: the runner then runs each piece not done \
             yet in a fresh session of its own (needs first, then in number order), with its suggested model or else \
             this step's, and each ends with its report. Then this session goes on with the reports: combine the work, \
             run the step's checks and call step_ready."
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

/// The piece the runner runs next, one at a time: of those not done (planned, or cut by a Stop or a Pause), the
/// lowest-numbered whose needs are all done. None when every piece is done, or the rest wait for a failed one.
pub fn next(pieces: &[Piece]) -> Option<&Piece> {
    let done = |n: &i64| pieces.iter().any(|p| p.number == *n && p.state == DONE);
    pieces
        .iter()
        .filter(|p| p.state == PLANNED || p.state == RUNNING)
        .find(|p| p.needs.iter().all(done))
}

/// Whether the runner runs pieces of the step now: it was split (more than one piece) and one is ready to run.
pub fn due(pieces: &[Piece]) -> bool {
    pieces.len() > 1 && next(pieces).is_some()
}

/// The piece in a line for the run screen and the session's title: "Step 3 · piece 2/4: <title>".
pub fn label(step_number: &str, p: &Piece, count: usize) -> String {
    format!(
        "Step {step_number} · piece {}/{count}: {}",
        p.number, p.title
    )
}

fn cut(text: &str, max: usize) -> String {
    let t = text.trim();
    match t.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_string(),
    }
}

/// The first message of a piece's fresh session: the piece's entry (title, files, the reports of the pieces it needs),
/// the index's lines for its files and where the rest of the index is. Not the step's packet: the step's own session
/// keeps that and combines the pieces.
pub fn brief(db: &Db, step: &db::Step, p: &Piece, all: &[Piece]) -> Res<String> {
    let mut out = format!(
        "Step {}: {}, piece {} of {}: {}\n\nYou do this one piece of the step in a fresh session, with the runner's tools \
         ({}). The step's own session split it into pieces, and it combines them and runs the step's checks after \
         them; work only on this piece.\nStep goal: {}\nFiles of this piece: {}",
        step.number,
        step.title,
        p.number,
        all.len(),
        p.title,
        super::tools::SERVER_NAME,
        cut(&step.goal, GOAL_CHARS),
        p.files.join(", ")
    );
    let needed: Vec<&Piece> = all.iter().filter(|x| p.needs.contains(&x.number)).collect();
    if !needed.is_empty() {
        out.push_str("\n\nThe pieces it needs, done before it:");
        for x in needed {
            out.push_str(&format!(
                "\n- piece {}: {}: {}",
                x.number,
                x.title,
                cut(&x.report, REPORT_CHARS)
            ));
        }
    }
    if p.state == RUNNING {
        out.push_str(
            "\n\nAn earlier session worked on this piece and was cut off by a Stop or a Pause; check what is in its \
             files before you change them.",
        );
        if !p.report.trim().is_empty() {
            out.push_str(&format!(" It said: {}", cut(&p.report, REPORT_CHARS)));
        }
    }
    let lines = super::index::files_slice(db, step.plan_id, &p.files)?;
    out.push_str("\n\nThe plan's index for these files:");
    if lines.is_empty() {
        out.push_str(" (nothing mapped yet)");
    }
    for l in lines {
        out.push('\n');
        out.push_str(&l);
    }
    out.push_str(&format!(
        "\nMore of the index: index_get(section, filter), sections code_map, steps, decisions, interfaces, \
         step_pieces, pieces (filter: a step number or a piece of a path).\n\nWhen this piece is done, call piece_done \
         with what changed, the interfaces you added (path:line) and anything left, then end your turn. A session that \
         ends without piece_done counts as failed. check_run runs one of step {}'s checks if it helps. {}\n\n{}",
        step.number,
        super::tools::TEST_DATA_RULE,
        TEXT_FIRST_RULE
    ));
    Ok(out)
}

/// What `piece_done` keeps as the piece's report: what changed, the interfaces it added and what is left.
pub fn report_of(args: &Value) -> Result<String, String> {
    let text = |k: &str| match &args[k] {
        Value::String(t) => t.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("; "),
        _ => String::new(),
    };
    let changed = text("changed");
    if changed.is_empty() {
        return Err(
            "Say what the piece changed (changed); add the interfaces it added and anything left."
                .into(),
        );
    }
    let mut out = format!("Changed: {changed}");
    let interfaces = text("interfaces");
    if !interfaces.is_empty() {
        out.push_str(&format!("\nInterfaces added: {interfaces}"));
    }
    let left = text("left");
    if !left.is_empty() {
        out.push_str(&format!("\nLeft: {left}"));
    }
    Ok(out)
}

fn report_lines(pieces: &[Piece]) -> String {
    pieces
        .iter()
        .map(|p| {
            let said = if p.report.trim().is_empty() {
                String::new()
            } else {
                format!("\n  {}", cut(&p.report, REPORT_CHARS).replace('\n', "\n  "))
            };
            format!("- piece {}: {} [{}]{said}", p.number, p.title, p.state)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The step's own session goes on after every piece is done: the reports, then what it does now.
pub fn reports_prompt(step: &db::Step, pieces: &[Piece]) -> String {
    format!(
        "The runner ran the pieces of step {} in fresh sessions of their own. Their reports:\n{}\n\nNow combine the \
         work: read what the pieces changed, put right what does not fit together, run the step's checks (check_run) \
         and call step_ready when the step is done. The reports are also in index_get(\"pieces\", \"{}\").",
        step.number,
        report_lines(pieces),
        step.number
    )
}

/// A piece failed: the step's own session hears why, with every piece's state, and decides.
pub fn failed_prompt(step: &db::Step, failed: &Piece, why: &str, pieces: &[Piece]) -> String {
    format!(
        "Piece {} of step {} ({}) failed: {why}\nThe pieces now:\n{}\n\nYou decide what comes next: fix it yourself in \
         this session; run it again (pieces_plan with it in the list: a failed piece and the pieces not started are \
         replaced, done ones are kept); or split the rest differently (pieces_plan with a new list; an empty list \
         drops the pieces not done and leaves the rest of the step with you). Pieces that need the failed one wait \
         until it is done. When the step is done, call step_ready.",
        failed.number,
        step.number,
        failed.title,
        report_lines(pieces)
    )
}

#[cfg(test)]
#[path = "pieces_tests.rs"]
mod tests;
