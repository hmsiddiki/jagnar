//! Plan changes (docs/RUNNER-V2.md section 1): a plan changes only through a conversation, and only on the owner's
//! confirm. This is the record and the apply path: a change is proposed as a row (`v2_changes`) with a plain-words
//! card and the exact change; nothing in the plan moves until the owner confirms and `apply` runs.
//!
//! The doctor's split into sub-steps and its "the check itself is wrong" (section 6, decisions b and c) are proposed
//! here. PLAN-RUNNER-V2 step 21 puts the card in front of the owner (chat, Inbox), confirms by meaning, pauses only the
//! steps a chat-asked change touches, and resumes; it calls `apply` / `decline` below.

use super::db::{self, NewStep, Res, Status, Step};
use crate::store::{now, Db};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The check kinds a proposed check may have (the runnable ones, `checks.rs`).
pub const CHECK_KINDS: &[&str] = &["command", "tests", "file", "url", "page", "db"];

/// A check in a proposed change: its kind and spec, as `v2_checks` keeps them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewCheck {
    pub kind: String,
    #[serde(default)]
    pub spec: Value,
}

impl NewCheck {
    /// What is wrong with it, or None when it can run.
    pub fn problem(&self) -> Option<String> {
        if !CHECK_KINDS.contains(&self.kind.as_str()) {
            return Some(format!("a check's kind is one of {} (not \"{}\")", CHECK_KINDS.join(", "), self.kind));
        }
        let key = match self.kind.as_str() {
            "command" | "tests" => "command",
            "file" => "path",
            "url" | "page" => "url",
            _ => "query",
        };
        if self.spec[key].as_str().is_none_or(|v| v.trim().is_empty()) {
            return Some(format!("a {} check needs its {key} in the spec", self.kind));
        }
        None
    }

    pub fn words(&self) -> String {
        let s = |k: &str| self.spec[k].as_str().unwrap_or("").to_string();
        match self.kind.as_str() {
            "command" | "tests" => format!("`{}` passes", s("command")),
            "file" if !s("contains").is_empty() => format!("{} contains \"{}\"", s("path"), s("contains")),
            "file" => format!("{} exists", s("path")),
            "url" | "page" => format!("{} answers", s("url")),
            k => format!("{k} check {}", self.spec),
        }
    }
}

/// One sub-step of a split: its own goal and its own checks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubStep {
    /// Given by the runner ("12a", "12b", …), not by the proposer.
    #[serde(default)]
    pub number: String,
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub requirements: Vec<String>,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub checks: Vec<NewCheck>,
}

/// The exact change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// The step becomes a parent with these sub-steps; it is done when they are.
    Split { sub_steps: Vec<SubStep> },
    /// The step's check is wrong: replaced by another, or removed.
    Check { check_id: i64, why: String, replace: Option<NewCheck> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanChange {
    pub id: i64,
    pub plan_id: i64,
    pub step_id: Option<i64>,
    pub run_id: Option<String>,
    /// doctor / owner / agent
    pub proposed_by: String,
    pub why: String,
    /// The change in plain words, as the owner reads it.
    pub card: String,
    pub change: Change,
    /// proposed / applied / declined
    pub status: String,
}

const COLS: &str = "id, plan_id, step_id, run_id, proposed_by, why, card, body, status";

fn row(r: &Row) -> Res<PlanChange> {
    let body: String = r.get(7)?;
    let change = serde_json::from_str(&body).unwrap_or(Change::Split { sub_steps: Vec::new() });
    Ok(PlanChange {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        step_id: r.get(2)?,
        run_id: r.get(3)?,
        proposed_by: r.get(4)?,
        why: r.get(5)?,
        card: r.get(6)?,
        change,
        status: r.get(8)?,
    })
}

/// The numbers the next sub-steps of a step get: its number and a letter, past the ones it has.
pub fn sub_numbers(db: &Db, step: &Step, n: usize) -> Res<Vec<String>> {
    let taken: Vec<String> = db::steps(db, step.plan_id)?.into_iter().map(|s| s.number).collect();
    let mut out = Vec::new();
    for c in 'a'..='z' {
        if out.len() == n {
            break;
        }
        let num = format!("{}{c}", step.number);
        if !taken.contains(&num) {
            out.push(num);
        }
    }
    // Past z: a number after a dot, as many as are needed.
    let mut i = 1;
    while out.len() < n {
        let num = format!("{}.{i}", step.number);
        if !taken.contains(&num) {
            out.push(num);
        }
        i += 1;
    }
    Ok(out)
}

/// The card: the exact change in plain words.
pub fn card(db: &Db, step: &Step, change: &Change) -> Res<String> {
    Ok(match change {
        Change::Split { sub_steps } => {
            let mut lines = vec![format!(
                "Split step {} ({}) into {} sub-steps; step {} is done when they are:",
                step.number,
                step.title,
                sub_steps.len(),
                step.number
            )];
            for s in sub_steps {
                let checks: Vec<String> = s.checks.iter().map(NewCheck::words).collect();
                let goal = if s.goal.is_empty() { String::new() } else { format!(": {}", s.goal) };
                lines.push(format!("- {} {}{goal} (done when {})", s.number, s.title, checks.join(" and ")));
            }
            lines.join("\n")
        }
        Change::Check { check_id, why, replace } => {
            let old = db::checks(db, step.plan_id, Some(step.id))?
                .into_iter()
                .find(|c| c.id == *check_id)
                .map(|c| super::view::check_words(&c))
                .unwrap_or_else(|| format!("check {check_id}"));
            match replace {
                Some(n) => format!("Step {}: replace the check \"{old}\" with \"{}\", because {why}", step.number, n.words()),
                None => format!("Step {}: remove the check \"{old}\", because {why}", step.number),
            }
        }
    })
}

/// Proposes a change to a step. Nothing in the plan changes: the row waits for the owner's confirm. Sub-steps get
/// their numbers here, so the card shows them.
pub fn propose(db: &Db, step: &Step, run_id: Option<&str>, by: &str, why: &str, mut change: Change) -> Res<PlanChange> {
    if let Change::Split { sub_steps } = &mut change {
        let numbers = sub_numbers(db, step, sub_steps.len())?;
        for (s, n) in sub_steps.iter_mut().zip(numbers) {
            s.number = n;
        }
    }
    let card = card(db, step, &change)?;
    let body = serde_json::to_string(&change).unwrap_or_else(|_| "{}".into());
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_changes (plan_id, step_id, run_id, proposed_by, why, card, body, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'proposed', ?8)",
        params![step.plan_id, step.id, run_id, by, why, card, body, now()],
    )?;
    let id = c.last_insert_rowid();
    drop(c);
    db::timeline_add(
        db,
        step.plan_id,
        run_id,
        Some(step.id),
        by,
        "plan_change_proposed",
        &format!("plan change {id}: {card}; it waits for the owner's confirm"),
        &json!({"change_id": id, "card": card}),
    )?;
    get(db, id)
}

pub fn get(db: &Db, id: i64) -> Res<PlanChange> {
    db.conn().query_row(&format!("SELECT {COLS} FROM v2_changes WHERE id = ?1"), [id], row)
}

/// The changes that wait for the owner's confirm.
pub fn pending(db: &Db, plan_id: i64) -> Res<Vec<PlanChange>> {
    let c = db.conn();
    let mut q = c.prepare(&format!("SELECT {COLS} FROM v2_changes WHERE plan_id = ?1 AND status = 'proposed' ORDER BY id"))?;
    let rows = q.query_map([plan_id], row)?;
    rows.collect()
}

/// The change waiting for a step, if any.
pub fn pending_for(db: &Db, step_id: i64) -> Res<Option<PlanChange>> {
    db.conn()
        .query_row(
            &format!("SELECT {COLS} FROM v2_changes WHERE step_id = ?1 AND status = 'proposed' ORDER BY id DESC LIMIT 1"),
            [step_id],
            row,
        )
        .optional()
}

fn close(db: &Db, id: i64, status: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_changes SET status = ?2, decided_at = ?3 WHERE id = ?1",
        params![id, status, now()],
    )?;
    Ok(())
}

/// Applies a proposed change on the owner's confirm: the sub-steps are added under the step with their checks, or the
/// check is replaced or removed; the step is reopened, so the next run works it. Answers what changed, one line each.
/// The caller writes the plan's view again.
pub fn apply(db: &Db, id: i64, run_id: Option<&str>) -> Res<Vec<String>> {
    let pc = get(db, id)?;
    if pc.status != "proposed" {
        return Ok(Vec::new());
    }
    let Some(step_id) = pc.step_id else {
        close(db, id, "applied")?;
        return Ok(Vec::new());
    };
    let step = db::step_get(db, step_id)?;
    let mut done = Vec::new();
    match &pc.change {
        Change::Split { sub_steps } => {
            let taken: Vec<String> = db::steps(db, step.plan_id)?.into_iter().map(|s| s.number).collect();
            let fresh = sub_numbers(db, &step, sub_steps.len())?;
            let mut fresh = fresh.into_iter();
            for s in sub_steps {
                // A number taken since the proposal (another change) gets the next free one.
                let number = if s.number.is_empty() || taken.contains(&s.number) { fresh.next().unwrap_or_default() } else { s.number.clone() };
                let sub = db::step_add_after(
                    db,
                    step.plan_id,
                    step.id,
                    &NewStep {
                        number: number.clone(),
                        title: s.title.clone(),
                        section: step.section.clone(),
                        goal: s.goal.clone(),
                        requirements: s.requirements.clone(),
                        needs: s.needs.clone(),
                        parent_id: Some(step.id),
                        ..Default::default()
                    },
                )?;
                for c in &s.checks {
                    db::check_add(db, step.plan_id, Some(sub.id), &c.kind, &c.spec)?;
                }
                done.push(format!("added sub-step {number} {}", s.title));
            }
        }
        Change::Check { check_id, replace, .. } => {
            let owned = db::checks(db, step.plan_id, Some(step.id))?.iter().any(|c| c.id == *check_id);
            if owned {
                db::check_remove(db, *check_id)?;
                done.push(format!("removed check {check_id}"));
            }
            if let Some(n) = replace {
                let c = db::check_add(db, step.plan_id, Some(step.id), &n.kind, &n.spec)?;
                done.push(format!("added check {} ({})", c.id, n.words()));
            }
        }
    }
    if matches!(step.status, Status::SetAside | Status::Working) {
        db::step_set_status(db, step.id, Status::Open)?;
        done.push(format!("step {} reopened", step.number));
    }
    close(db, id, "applied")?;
    db::timeline_add(
        db,
        step.plan_id,
        run_id,
        Some(step.id),
        "owner",
        "plan_change_applied",
        &format!("plan change {id} confirmed: {}", done.join("; ")),
        &json!({"change_id": id, "done": done}),
    )?;
    Ok(done)
}

/// The owner said no: the change is closed and the plan stays as it is.
pub fn decline(db: &Db, id: i64, run_id: Option<&str>) -> Res<()> {
    let pc = get(db, id)?;
    if pc.status != "proposed" {
        return Ok(());
    }
    close(db, id, "declined")?;
    db::timeline_add(
        db,
        pc.plan_id,
        run_id,
        pc.step_id,
        "owner",
        "plan_change_declined",
        &format!("plan change {id} declined: the plan stays as it is"),
        &json!({"change_id": id}),
    )?;
    Ok(())
}
