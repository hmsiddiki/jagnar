//! The v2 tables (store.rs migration 16) as typed rows: plans with their brief, steps and sub-steps, checks, grants,
//! runs, blockers, handovers, facts, the timeline and attempts. Everything the runner knows lives here; the plan's
//! Markdown file is written from it (`view.rs`) and never read back during a run.

use crate::store::{Db, now};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Res<T> = rusqlite::Result<T>;

/// The plan's fixed direction (docs/RUNNER-V2.md section 2). Only the owner changes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    #[serde(default)]
    pub goal: String,
    /// Plan-level checks, in words as the owner agreed them; the runnable ones are `v2_checks` rows with no step.
    #[serde(default)]
    pub done_when: Vec<String>,
    #[serde(default)]
    pub design: Vec<Decision>,
    #[serde(default)]
    pub not_doing: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<String>,
}

/// One agreed design decision and the reason for it, so later agents don't argue with it or route around it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub text: String,
    #[serde(default)]
    pub why: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: i64,
    pub project_id: String,
    pub file: String,
    pub title: String,
    pub brief: Brief,
    pub status: String,
    pub md_hash: String,
}

/// Step states. `SetAside` waits for something (a blocker, a step it needs); `Dropped` was removed by a plan change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Open,
    Working,
    Done,
    SetAside,
    Dropped,
    /// An owner step the owner chose to leave open: its prep is done and passed its checks, and it waits for the owner.
    Waiting,
    /// An owner step the owner chose to do: the run never starts it.
    Skipped,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Working => "working",
            Status::Done => "done",
            Status::SetAside => "set_aside",
            Status::Dropped => "dropped",
            Status::Waiting => "waiting",
            Status::Skipped => "skipped",
        }
    }

    /// Removed from the work for good: dropped by a plan change, or left to the owner (the owner does it).
    pub fn gone(self) -> bool {
        matches!(self, Status::Dropped | Status::Skipped)
    }

    /// Not picked up by a run: gone, set aside, or waiting for the owner.
    pub fn parked(self) -> bool {
        matches!(
            self,
            Status::Dropped | Status::Skipped | Status::SetAside | Status::Waiting
        )
    }

    pub fn parse(s: &str) -> Status {
        match s {
            "working" => Status::Working,
            "done" => Status::Done,
            "set_aside" => Status::SetAside,
            "dropped" => Status::Dropped,
            "waiting" => Status::Waiting,
            "skipped" => Status::Skipped,
            _ => Status::Open,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: i64,
    pub plan_id: i64,
    /// "12", "12a"; unique in the plan.
    pub number: String,
    pub title: String,
    pub section: String,
    /// The short note after the title, "(settings page)".
    pub note: String,
    pub status: Status,
    pub goal: String,
    /// The goal as numbered requirements, checked item by item by the spec review.
    pub requirements: Vec<String>,
    pub design: String,
    /// Detail lines that are none of the typed parts (what to do, files), kept in order.
    pub details: Vec<String>,
    pub model: String,
    pub needs: Vec<String>,
    pub parent_id: Option<i64>,
    pub ord: i64,
    pub done_note: String,
    /// Imported from the plan's archive file: done, counted for numbers and Needs, not shown in the view.
    pub archived: bool,
}

/// What a new step is made from.
#[derive(Clone, Debug, Default)]
pub struct NewStep {
    pub number: String,
    pub title: String,
    pub section: String,
    pub note: String,
    pub status: Option<Status>,
    pub goal: String,
    pub requirements: Vec<String>,
    pub design: String,
    pub details: Vec<String>,
    pub model: String,
    pub needs: Vec<String>,
    pub parent_id: Option<i64>,
    pub done_note: String,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub id: i64,
    pub plan_id: i64,
    /// None: a plan-level Done-when check.
    pub step_id: Option<i64>,
    pub kind: String,
    pub spec: Value,
    pub last_ok: Option<bool>,
    pub last_output: String,
    pub last_run_at: Option<i64>,
}

/// One grant: a target (host, path, database, service, command) and an action (read, write, restart, deploy, …).
/// The owner's remembered decisions are grants too: for a step, the plan or the whole project, a yes or a no.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grant {
    pub id: i64,
    pub plan_id: i64,
    /// None: the whole plan.
    pub step_id: Option<i64>,
    pub target_kind: String,
    pub target: String,
    pub action: String,
    pub granted_by: String,
    pub why: String,
    /// "step", "plan" or "project": how far it holds (never beyond the project).
    pub scope: String,
    /// The owner said no: the act is refused and not asked again within the scope.
    pub said_no: bool,
    /// The owner's own words, when the decision came from them.
    pub words: String,
    /// When it was given (seconds).
    pub at: i64,
}

impl Grant {
    /// "you allowed deploy path /var/www on basevm376 on 8 Dec, for this plan".
    pub fn reminder(&self) -> String {
        let what = format!("{} {} {}", self.action, self.target_kind, self.target);
        let when = day(self.at);
        let scope = match self.scope.as_str() {
            "project" => "for this project".to_string(),
            "step" => "for this step".to_string(),
            _ => "for this plan".to_string(),
        };
        if self.said_no {
            format!("you said no to {what} on {when}, {scope}")
        } else {
            format!("you allowed {what} on {when}, {scope}")
        }
    }
}

/// "8 Dec" (UTC) for a time in seconds.
pub fn day(secs: i64) -> String {
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Days to civil date (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{d} {}", M[(m - 1) as usize])
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blocker {
    pub id: i64,
    pub plan_id: i64,
    pub step_id: Option<i64>,
    pub kind: String,
    pub need: String,
    pub tried: String,
    pub answers: Vec<String>,
    pub status: String,
    pub resolution: String,
    pub inbox_id: Option<String>,
    /// What the kind needs, typed (`blockers.rs`): a grant's target and action, a decision's options, a proposal.
    pub detail: Value,
    /// The resolution card waiting for the owner's confirm (Null when none).
    pub pending: Value,
    /// agent / doctor / runner
    pub raised_by: String,
    /// The run it was raised in.
    pub run_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub id: i64,
    pub plan_id: i64,
    pub step_id: Option<i64>,
    /// finding / decision / promise / secret-ref
    pub kind: String,
    pub text: String,
    /// For a promise: the step number it is aimed at.
    pub for_step: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub id: i64,
    pub plan_id: i64,
    pub run_id: Option<String>,
    pub step_id: Option<i64>,
    pub at: i64,
    /// runner / agent / owner / doctor
    pub actor: String,
    pub event: String,
    pub reason: String,
    pub data: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub id: i64,
    pub step_id: i64,
    pub run_id: String,
    pub try_no: i64,
    pub model: String,
    pub session_id: String,
    pub approach: String,
    pub fingerprint: String,
    pub checks_before: i64,
    pub checks_after: Option<i64>,
    pub cost: f64,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub outcome: String,
    /// What the turn used (lanes plan step 1); 0 on rows from before it was kept.
    pub usage: TurnUse,
    /// Lanes plan step 5: the number of the step's piece whose fresh session took this turn (0: the step's own turn).
    pub piece: i64,
}

/// What one turn used: tokens (input counts cache writes too), the agent's working seconds, and `start_tokens`, the
/// context size of a fresh session's first model call (its start-up size; 0 when the turn went on in a session).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnUse {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub seconds: f64,
    pub start_tokens: i64,
}

impl TurnUse {
    /// All the tokens the turn read and wrote.
    pub fn tokens(&self) -> i64 {
        self.input_tokens + self.cache_read_tokens + self.output_tokens
    }
}

fn json_list(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

fn list_from(s: String) -> Vec<String> {
    serde_json::from_str(&s).unwrap_or_default()
}

// --- plans ---------------------------------------------------------------------------------------------------------

fn plan_row(r: &Row) -> Res<Plan> {
    let brief: String = r.get(4)?;
    Ok(Plan {
        id: r.get(0)?,
        project_id: r.get(1)?,
        file: r.get(2)?,
        title: r.get(3)?,
        brief: serde_json::from_str(&brief).unwrap_or_default(),
        status: r.get(5)?,
        md_hash: r.get(6)?,
    })
}

const PLAN_COLS: &str = "id, project_id, file, title, brief, status, md_hash";

/// The plan for this project and file, made when it doesn't exist yet. The title is kept when it does.
pub fn plan_open(db: &Db, project_id: &str, file: &str, title: &str) -> Res<Plan> {
    let c = db.conn();
    let t = now();
    c.execute(
        "INSERT INTO v2_plans (project_id, file, title, brief, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, '{}', 'new', ?4, ?4)
         ON CONFLICT (project_id, file) DO NOTHING",
        params![project_id, file, title, t],
    )?;
    c.query_row(
        &format!("SELECT {PLAN_COLS} FROM v2_plans WHERE project_id = ?1 AND file = ?2"),
        params![project_id, file],
        plan_row,
    )
}

pub fn plan_find(db: &Db, project_id: &str, file: &str) -> Res<Option<Plan>> {
    db.conn()
        .query_row(
            &format!("SELECT {PLAN_COLS} FROM v2_plans WHERE project_id = ?1 AND file = ?2"),
            params![project_id, file],
            plan_row,
        )
        .optional()
}

/// The plan of a project that a session belongs to: a step's attempt or handover session, or the plan judge's session
/// (F54: words typed in such a session after its run ended go to the plan's chat). None for any other session, and
/// for one whose plan is gone.
pub fn plan_of_session(db: &Db, project_id: &str, session_id: &str) -> Res<Option<Plan>> {
    if session_id.is_empty() {
        return Ok(None);
    }
    let cols = PLAN_COLS
        .split(", ")
        .map(|c| format!("p.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    db.conn()
        .query_row(
            &format!(
                "SELECT {cols} FROM v2_plans p WHERE p.project_id = ?1 AND (
                    EXISTS (SELECT 1 FROM v2_judge j WHERE j.plan_id = p.id AND j.session_id = ?2)
                 OR EXISTS (SELECT 1 FROM v2_attempts a JOIN v2_steps s ON s.id = a.step_id
                            WHERE s.plan_id = p.id AND a.session_id = ?2)
                 OR EXISTS (SELECT 1 FROM v2_handovers h JOIN v2_steps s ON s.id = h.step_id
                            WHERE s.plan_id = p.id AND h.session_id = ?2))
                 LIMIT 1"
            ),
            params![project_id, session_id],
            plan_row,
        )
        .optional()
}

pub fn plan_get(db: &Db, id: i64) -> Res<Plan> {
    db.conn().query_row(
        &format!("SELECT {PLAN_COLS} FROM v2_plans WHERE id = ?1"),
        [id],
        plan_row,
    )
}

pub fn plan_set_brief(db: &Db, id: i64, brief: &Brief) -> Res<()> {
    let s = serde_json::to_string(brief).unwrap_or_else(|_| "{}".into());
    db.conn().execute(
        "UPDATE v2_plans SET brief = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, s, now()],
    )?;
    Ok(())
}

pub fn plan_set_title(db: &Db, id: i64, title: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_plans SET title = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, title, now()],
    )?;
    Ok(())
}

pub fn plan_set_status(db: &Db, id: i64, status: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_plans SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, status, now()],
    )?;
    Ok(())
}

/// The hash of the Markdown the runner last wrote, so an edit from outside is seen.
pub fn plan_set_md_hash(db: &Db, id: i64, hash: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_plans SET md_hash = ?2 WHERE id = ?1",
        params![id, hash],
    )?;
    Ok(())
}

// --- steps ---------------------------------------------------------------------------------------------------------

const STEP_COLS: &str = "id, plan_id, number, title, section, note, status, goal, requirements, design, details, \
                         model, needs, parent_id, ord, done_note, archived";

fn step_row(r: &Row) -> Res<Step> {
    Ok(Step {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        number: r.get(2)?,
        title: r.get(3)?,
        section: r.get(4)?,
        note: r.get(5)?,
        status: Status::parse(&r.get::<_, String>(6)?),
        goal: r.get(7)?,
        requirements: list_from(r.get(8)?),
        design: r.get(9)?,
        details: list_from(r.get(10)?),
        model: r.get(11)?,
        needs: list_from(r.get(12)?),
        parent_id: r.get(13)?,
        ord: r.get(14)?,
        done_note: r.get(15)?,
        archived: r.get::<_, i64>(16)? != 0,
    })
}

/// The next free place at the end of the plan. Steps and text blocks share one order, so the view can put the
/// plan's headings and prose back between the steps where they were.
fn next_ord(c: &Connection, plan_id: i64) -> Res<i64> {
    c.query_row(
        "SELECT MAX(COALESCE((SELECT MAX(ord) FROM v2_steps WHERE plan_id = ?1), 0),
                    COALESCE((SELECT MAX(ord) FROM v2_text WHERE plan_id = ?1), 0)) + 10",
        [plan_id],
        |r| r.get(0),
    )
}

/// Adds a step at the end of the plan.
pub fn step_add(db: &Db, plan_id: i64, s: &NewStep) -> Res<Step> {
    let c = db.conn();
    let ord = next_ord(&c, plan_id)?;
    insert_step(&c, plan_id, s, ord)
}

/// Adds a step right after another one (sub-steps, steps added by a plan change). What comes later moves down.
pub fn step_add_after(db: &Db, plan_id: i64, after: i64, s: &NewStep) -> Res<Step> {
    let c = db.conn();
    let after_ord: i64 = c.query_row("SELECT ord FROM v2_steps WHERE id = ?1", [after], |r| {
        r.get(0)
    })?;
    // Past every sub-step already under `after`, so 12a, 12b stay in order.
    let last: i64 = c.query_row(
        "SELECT COALESCE(MAX(ord), ?2) FROM v2_steps WHERE plan_id = ?1 AND (parent_id = ?3 OR id = ?3)",
        params![plan_id, after_ord, after],
        |r| r.get(0),
    )?;
    c.execute(
        "UPDATE v2_steps SET ord = ord + 10 WHERE plan_id = ?1 AND ord > ?2",
        params![plan_id, last],
    )?;
    c.execute(
        "UPDATE v2_text SET ord = ord + 10 WHERE plan_id = ?1 AND ord > ?2",
        params![plan_id, last],
    )?;
    insert_step(&c, plan_id, s, last + 10)
}

// --- text blocks (headings and prose of the view) ------------------------------------------------------------------

/// A heading or a run of prose lines in the plan's view, kept where it was among the steps.
#[derive(Clone, Debug, PartialEq)]
pub struct TextBlock {
    pub id: i64,
    pub ord: i64,
    /// "heading" or "text"
    pub kind: String,
    /// Heading level (1-6); 0 for text.
    pub level: i64,
    pub text: String,
}

/// Removes a plan's headings and prose (before laying its file out again).
pub fn texts_clear(db: &Db, plan_id: i64) -> Res<()> {
    db.conn()
        .execute("DELETE FROM v2_text WHERE plan_id = ?1", [plan_id])?;
    Ok(())
}

pub fn text_add(db: &Db, plan_id: i64, kind: &str, level: i64, text: &str) -> Res<TextBlock> {
    let c = db.conn();
    let ord = next_ord(&c, plan_id)?;
    c.execute(
        "INSERT INTO v2_text (plan_id, ord, kind, level, text) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![plan_id, ord, kind, level, text],
    )?;
    Ok(TextBlock {
        id: c.last_insert_rowid(),
        ord,
        kind: kind.into(),
        level,
        text: text.into(),
    })
}

pub fn texts(db: &Db, plan_id: i64) -> Res<Vec<TextBlock>> {
    let c = db.conn();
    let mut q = c.prepare(
        "SELECT id, ord, kind, level, text FROM v2_text WHERE plan_id = ?1 ORDER BY ord, id",
    )?;
    let rows = q.query_map([plan_id], |r| {
        Ok(TextBlock {
            id: r.get(0)?,
            ord: r.get(1)?,
            kind: r.get(2)?,
            level: r.get(3)?,
            text: r.get(4)?,
        })
    })?;
    rows.collect()
}

fn insert_step(c: &Connection, plan_id: i64, s: &NewStep, ord: i64) -> Res<Step> {
    c.execute(
        "INSERT INTO v2_steps (plan_id, number, title, section, note, status, goal, requirements, design, details,
                               model, needs, parent_id, ord, done_note, archived, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            plan_id,
            s.number,
            s.title,
            s.section,
            s.note,
            s.status.unwrap_or(Status::Open).as_str(),
            s.goal,
            json_list(&s.requirements),
            s.design,
            json_list(&s.details),
            s.model,
            json_list(&s.needs),
            s.parent_id,
            ord,
            s.done_note,
            s.archived as i64,
            now()
        ],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {STEP_COLS} FROM v2_steps WHERE id = ?1"),
        [id],
        step_row,
    )
}

/// Every step of the plan in plan order (sub-steps right after their parent).
pub fn steps(db: &Db, plan_id: i64) -> Res<Vec<Step>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {STEP_COLS} FROM v2_steps WHERE plan_id = ?1 ORDER BY ord, id"
    ))?;
    let rows = q.query_map([plan_id], step_row)?;
    rows.collect()
}

pub fn step_get(db: &Db, id: i64) -> Res<Step> {
    db.conn().query_row(
        &format!("SELECT {STEP_COLS} FROM v2_steps WHERE id = ?1"),
        [id],
        step_row,
    )
}

pub fn step_by_number(db: &Db, plan_id: i64, number: &str) -> Res<Option<Step>> {
    db.conn()
        .query_row(
            &format!("SELECT {STEP_COLS} FROM v2_steps WHERE plan_id = ?1 AND number = ?2"),
            params![plan_id, number],
            step_row,
        )
        .optional()
}

pub fn step_set_status(db: &Db, id: i64, status: Status) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_steps SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, status.as_str(), now()],
    )?;
    Ok(())
}

/// What the owner chose in the start form for an owner step (a step only he can do).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerMode {
    /// The run may do the prep the owner named; the step then waits for him.
    LeaveOpen,
    /// The run never touches the step: the owner does it.
    Skip,
    /// The run does the whole step as any other.
    DoIt,
}

impl OwnerMode {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnerMode::LeaveOpen => "leave_open",
            OwnerMode::Skip => "skip",
            OwnerMode::DoIt => "do_it",
        }
    }

    pub fn parse(s: &str) -> Option<OwnerMode> {
        match s.trim() {
            "leave_open" => Some(OwnerMode::LeaveOpen),
            "skip" => Some(OwnerMode::Skip),
            "do_it" => Some(OwnerMode::DoIt),
            _ => None,
        }
    }
}

/// The owner's structured choice for a step, and what is ready for the owner once a left-open step finished its prep.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerStep {
    pub step_id: i64,
    pub mode: OwnerMode,
    pub ready: String,
}

fn owner_step_row(r: &Row) -> rusqlite::Result<OwnerStep> {
    Ok(OwnerStep {
        step_id: r.get(0)?,
        mode: OwnerMode::parse(&r.get::<_, String>(1)?).unwrap_or(OwnerMode::DoIt),
        ready: r.get(2)?,
    })
}

/// Records the owner's choice for a step (a later choice replaces an earlier one; what was ready is forgotten).
pub fn owner_step_set(db: &Db, step_id: i64, mode: OwnerMode) -> Res<()> {
    let c = db.conn();
    let plan_id: i64 = c.query_row(
        "SELECT plan_id FROM v2_steps WHERE id = ?1",
        [step_id],
        |r| r.get(0),
    )?;
    c.execute(
        "INSERT INTO v2_owner_steps (step_id, plan_id, mode, ready, chosen_at) VALUES (?1, ?2, ?3, '', ?4)
         ON CONFLICT(step_id) DO UPDATE SET mode = ?3, ready = '', chosen_at = ?4",
        params![step_id, plan_id, mode.as_str(), now()],
    )?;
    Ok(())
}

pub fn owner_step(db: &Db, step_id: i64) -> Res<Option<OwnerStep>> {
    db.conn()
        .query_row(
            "SELECT step_id, mode, ready FROM v2_owner_steps WHERE step_id = ?1",
            [step_id],
            owner_step_row,
        )
        .optional()
}

pub fn owner_steps(db: &Db, plan_id: i64) -> Res<Vec<OwnerStep>> {
    let c = db.conn();
    let mut q = c.prepare("SELECT step_id, mode, ready FROM v2_owner_steps WHERE plan_id = ?1")?;
    q.query_map([plan_id], owner_step_row)?.collect()
}

/// What is ready for the owner on a step that waits for him (the text of the plan file's Waiting line).
pub fn owner_step_ready(db: &Db, step_id: i64, ready: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_owner_steps SET ready = ?2 WHERE step_id = ?1",
        params![step_id, ready],
    )?;
    Ok(())
}

pub fn step_set_done_note(db: &Db, id: i64, note: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_steps SET done_note = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, note, now()],
    )?;
    Ok(())
}

/// Replaces a step's contract parts (a plan change the owner confirmed). Number, place and status stay.
pub fn step_update(db: &Db, id: i64, s: &NewStep) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_steps SET title = ?2, section = ?3, note = ?4, goal = ?5, requirements = ?6, design = ?7,
                             details = ?8, model = ?9, needs = ?10, updated_at = ?11
         WHERE id = ?1",
        params![
            id,
            s.title,
            s.section,
            s.note,
            s.goal,
            json_list(&s.requirements),
            s.design,
            json_list(&s.details),
            s.model,
            json_list(&s.needs),
            now()
        ],
    )?;
    Ok(())
}

// --- checks --------------------------------------------------------------------------------------------------------

fn check_row(r: &Row) -> Res<Check> {
    let spec: String = r.get(4)?;
    Ok(Check {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        step_id: r.get(2)?,
        kind: r.get(3)?,
        spec: serde_json::from_str(&spec).unwrap_or(Value::Null),
        last_ok: r.get::<_, Option<i64>>(5)?.map(|v| v != 0),
        last_output: r.get(6)?,
        last_run_at: r.get(7)?,
    })
}

const CHECK_COLS: &str = "id, plan_id, step_id, kind, spec, last_ok, last_output, last_run_at";

pub fn check_add(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    kind: &str,
    spec: &Value,
) -> Res<Check> {
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_checks (plan_id, step_id, kind, spec) VALUES (?1, ?2, ?3, ?4)",
        params![plan_id, step_id, kind, spec.to_string()],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {CHECK_COLS} FROM v2_checks WHERE id = ?1"),
        [id],
        check_row,
    )
}

/// A step's checks, or the plan-level ones with `None`.
pub fn checks(db: &Db, plan_id: i64, step_id: Option<i64>) -> Res<Vec<Check>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {CHECK_COLS} FROM v2_checks WHERE plan_id = ?1 AND step_id IS ?2 ORDER BY id"
    ))?;
    let rows = q.query_map(params![plan_id, step_id], check_row)?;
    rows.collect()
}

pub fn check_set_result(db: &Db, id: i64, ok: bool, output: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_checks SET last_ok = ?2, last_output = ?3, last_run_at = ?4 WHERE id = ?1",
        params![id, ok as i64, output, now()],
    )?;
    Ok(())
}

/// Makes a check another kind in place (a plain-words line made runnable): its id and order stay, its last result
/// goes, as it was the result of the old kind.
pub fn check_set(db: &Db, id: i64, kind: &str, spec: &Value) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_checks SET kind = ?2, spec = ?3, last_ok = NULL, last_output = '', last_run_at = NULL WHERE id = ?1",
        params![id, kind, spec.to_string()],
    )?;
    Ok(())
}

pub fn check_remove(db: &Db, id: i64) -> Res<()> {
    db.conn()
        .execute("DELETE FROM v2_checks WHERE id = ?1", [id])?;
    Ok(())
}

// --- grants --------------------------------------------------------------------------------------------------------

fn grant_row(r: &Row) -> Res<Grant> {
    Ok(Grant {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        step_id: r.get(2)?,
        target_kind: r.get(3)?,
        target: r.get(4)?,
        action: r.get(5)?,
        granted_by: r.get(6)?,
        why: r.get(7)?,
        scope: {
            let s: String = r.get(8)?;
            let step: Option<i64> = r.get(2)?;
            if s == "project" {
                s
            } else if step.is_some() {
                "step".into()
            } else {
                "plan".into()
            }
        },
        said_no: r.get::<_, i64>(9)? != 0,
        words: r.get(10)?,
        at: r.get(11)?,
    })
}

const GRANT_COLS: &str = "id, plan_id, step_id, target_kind, target, action, granted_by, why, scope, said_no, words, created_at";

pub struct NewGrant<'a> {
    pub step_id: Option<i64>,
    pub target_kind: &'a str,
    pub target: &'a str,
    pub action: &'a str,
    pub granted_by: &'a str,
    pub why: &'a str,
}

pub fn grant_add(db: &Db, plan_id: i64, g: &NewGrant) -> Res<Grant> {
    grant_remember(db, plan_id, g, "", false, "")
}

/// A grant the owner gave in an answer, remembered with its scope ("project" holds for every plan of the project;
/// otherwise the step or the plan, as `step_id` says), a yes or a no, and his words.
pub fn grant_remember(
    db: &Db,
    plan_id: i64,
    g: &NewGrant,
    scope: &str,
    said_no: bool,
    words: &str,
) -> Res<Grant> {
    let c = db.conn();
    let scope = if scope == "project" { "project" } else { "" };
    let step_id = if scope == "project" { None } else { g.step_id };
    c.execute(
        "INSERT INTO v2_grants (plan_id, step_id, target_kind, target, action, granted_by, why, created_at, scope,
             said_no, words)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            plan_id,
            step_id,
            g.target_kind,
            g.target,
            g.action,
            g.granted_by,
            g.why,
            now(),
            scope,
            said_no as i64,
            words
        ],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {GRANT_COLS} FROM v2_grants WHERE id = ?1"),
        [id],
        grant_row,
    )
}

/// The grants and remembered decisions in force for a step (yes and no): the plan's, the step's own, and the
/// project-wide ones of any plan of the same project. Taken-back ones are left out. With `None`, no step's own.
pub fn decisions_for(db: &Db, plan_id: i64, step_id: Option<i64>) -> Res<Vec<Grant>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {GRANT_COLS} FROM v2_grants
         WHERE revoked_at IS NULL AND (
             (plan_id = ?1 AND (step_id IS NULL OR step_id IS ?2))
             OR (scope = 'project' AND plan_id IN (
                 SELECT id FROM v2_plans WHERE project_id = (
                     SELECT project_id FROM v2_plans WHERE id = ?1 AND project_id <> ''))))
         ORDER BY id"
    ))?;
    let rows = q.query_map(params![plan_id, step_id], grant_row)?;
    rows.collect()
}

/// The grants (yes) that apply to a step: see `decisions_for`.
pub fn grants_for(db: &Db, plan_id: i64, step_id: Option<i64>) -> Res<Vec<Grant>> {
    Ok(decisions_for(db, plan_id, step_id)?
        .into_iter()
        .filter(|g| !g.said_no)
        .collect())
}

/// The owner's remembered "no"s that apply to a step.
pub fn denials_for(db: &Db, plan_id: i64, step_id: Option<i64>) -> Res<Vec<Grant>> {
    Ok(decisions_for(db, plan_id, step_id)?
        .into_iter()
        .filter(|g| g.said_no)
        .collect())
}

/// Every grant and remembered decision in force in a project (all its plans), newest first: what any chat of the
/// project may show and take back.
pub fn decisions_of_project(db: &Db, project_id: &str) -> Res<Vec<Grant>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {GRANT_COLS} FROM v2_grants
         WHERE revoked_at IS NULL AND plan_id IN (SELECT id FROM v2_plans WHERE project_id = ?1)
         ORDER BY id DESC"
    ))?;
    let rows = q.query_map([project_id], grant_row)?;
    rows.collect()
}

/// The project a plan belongs to.
pub fn plan_project(db: &Db, plan_id: i64) -> Res<String> {
    db.conn().query_row(
        "SELECT project_id FROM v2_plans WHERE id = ?1",
        [plan_id],
        |r| r.get(0),
    )
}

/// Takes a decision back (the owner's words say so); it no longer holds anywhere. Answers it, or None when it is not
/// one of this project's (or was taken back already).
pub fn decision_revoke(db: &Db, project_id: &str, id: i64, words: &str) -> Res<Option<Grant>> {
    let Some(g) = decisions_of_project(db, project_id)?
        .into_iter()
        .find(|g| g.id == id)
    else {
        return Ok(None);
    };
    db.conn().execute(
        "UPDATE v2_grants SET revoked_at = ?2, revoked_words = ?3 WHERE id = ?1",
        params![id, now(), words],
    )?;
    Ok(Some(g))
}

/// The decisions as numbered lines for a model's prompt: "[id] you allowed ... (the owner's words)".
pub fn decision_lines(list: &[Grant]) -> String {
    list.iter()
        .map(|g| {
            let words = if g.words.trim().is_empty() {
                String::new()
            } else {
                format!(" (the owner's words: \"{}\")", g.words.trim())
            };
            format!("[{}] {}{words}", g.id, g.reminder())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// --- runs ----------------------------------------------------------------------------------------------------------

pub fn run_start(db: &Db, plan_id: i64, run_id: &str) -> Res<()> {
    db.conn().execute(
        "INSERT INTO v2_runs (id, plan_id, status, started_at) VALUES (?1, ?2, 'running', ?3)",
        params![run_id, plan_id, now()],
    )?;
    Ok(())
}

pub fn run_end(db: &Db, run_id: &str, status: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_runs SET status = ?2, ended_at = ?3 WHERE id = ?1",
        params![run_id, status, now()],
    )?;
    Ok(())
}

/// At the master's start: the v2 runs a master that ended left at work are closed as stopped (no run outlives its
/// master). Their open tries end as paused, no failed try; their steps at work are open again; their plans stopped.
/// Without this a run stays "running" for good: no retro, the screen shows the step at work, its session counts as
/// a run's.
pub fn close_cut_off(db: &Db) -> Res<usize> {
    let c = db.conn();
    let at = now();
    c.execute(
        "UPDATE v2_attempts SET outcome = 'paused', ended_at = ?1 WHERE ended_at IS NULL
           AND run_id IN (SELECT id FROM v2_runs WHERE status = 'running')",
        [at],
    )?;
    c.execute(
        "UPDATE v2_steps SET status = 'open' WHERE status = 'working'
           AND plan_id IN (SELECT plan_id FROM v2_runs WHERE status = 'running')",
        [],
    )?;
    c.execute(
        "UPDATE v2_plans SET status = 'stopped', updated_at = ?1
         WHERE id IN (SELECT plan_id FROM v2_runs WHERE status = 'running')",
        [at],
    )?;
    c.execute(
        "UPDATE v2_runs SET status = 'stopped', ended_at = ?1 WHERE status = 'running'",
        [at],
    )
}

/// The plan's latest run and how it ended ("finished", "stopped", "running"...), None when it never ran.
pub fn run_last(db: &Db, plan_id: i64) -> Res<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT id, status FROM v2_runs WHERE plan_id = ?1 ORDER BY rowid DESC LIMIT 1",
            [plan_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
}

pub fn run_status(db: &Db, run_id: &str) -> Res<Option<String>> {
    db.conn()
        .query_row("SELECT status FROM v2_runs WHERE id = ?1", [run_id], |r| {
            r.get(0)
        })
        .optional()
}

/// The runs that make up this one's stretch of the plan, oldest first: every run of the plan since its last finished run
/// before this one, up to this one (a plan that waited for the owner ends in one run and goes on in the next).
pub fn runs_since_finished(db: &Db, plan_id: i64, run_id: &str) -> Res<Vec<String>> {
    let c = db.conn();
    let mut q = c.prepare(
        "SELECT id FROM v2_runs WHERE plan_id = ?1
           AND rowid <= (SELECT rowid FROM v2_runs WHERE id = ?2)
           AND rowid > COALESCE((SELECT MAX(rowid) FROM v2_runs WHERE plan_id = ?1 AND status = 'finished'
                                   AND rowid < (SELECT rowid FROM v2_runs WHERE id = ?2)), 0)
         ORDER BY rowid",
    )?;
    let rows = q.query_map(params![plan_id, run_id], |r| r.get(0))?;
    rows.collect()
}

// --- blockers ------------------------------------------------------------------------------------------------------

fn blocker_row(r: &Row) -> Res<Blocker> {
    Ok(Blocker {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        step_id: r.get(2)?,
        kind: r.get(3)?,
        need: r.get(4)?,
        tried: r.get(5)?,
        answers: list_from(r.get(6)?),
        status: r.get(7)?,
        resolution: r.get(8)?,
        inbox_id: r.get(9)?,
        detail: serde_json::from_str(&r.get::<_, String>(10)?).unwrap_or(Value::Null),
        pending: serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or(Value::Null),
        raised_by: r.get(12)?,
        run_id: r.get(13)?,
    })
}

const BLOCKER_COLS: &str = "id, plan_id, step_id, kind, need, tried, answers, status, resolution, inbox_id, detail, pending, raised_by, run_id";

pub fn blocker_add(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    kind: &str,
    need: &str,
    tried: &str,
    answers: &[String],
) -> Res<Blocker> {
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_blockers (plan_id, step_id, kind, need, tried, answers, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open', ?7)",
        params![
            plan_id,
            step_id,
            kind,
            need,
            tried,
            json_list(answers),
            now()
        ],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {BLOCKER_COLS} FROM v2_blockers WHERE id = ?1"),
        [id],
        blocker_row,
    )
}

pub fn blocker_get(db: &Db, id: i64) -> Res<Blocker> {
    db.conn().query_row(
        &format!("SELECT {BLOCKER_COLS} FROM v2_blockers WHERE id = ?1"),
        [id],
        blocker_row,
    )
}

pub fn blockers_open(db: &Db, plan_id: i64) -> Res<Vec<Blocker>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {BLOCKER_COLS} FROM v2_blockers WHERE plan_id = ?1 AND status = 'open' ORDER BY id"
    ))?;
    let rows = q.query_map([plan_id], blocker_row)?;
    rows.collect()
}

pub fn blocker_set_inbox(db: &Db, id: i64, inbox_id: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_blockers SET inbox_id = ?2 WHERE id = ?1",
        params![id, inbox_id],
    )?;
    Ok(())
}

/// A typed blocker's detail, who raised it and in which run (`blockers::raise`).
pub fn blocker_set_detail(
    db: &Db,
    id: i64,
    detail: &Value,
    raised_by: &str,
    run_id: Option<&str>,
) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_blockers SET detail = ?2, raised_by = ?3, run_id = ?4 WHERE id = ?1",
        params![id, detail.to_string(), raised_by, run_id],
    )?;
    Ok(())
}

/// A blocker asked again (`blockers::raise`): what is needed now, what was tried and the answers it offers.
pub fn blocker_renew(db: &Db, id: i64, need: &str, tried: &str, answers: &[String]) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_blockers SET need = ?2, tried = ?3, answers = ?4 WHERE id = ?1",
        params![id, need, tried, json_list(answers)],
    )?;
    Ok(())
}

/// The resolution card waiting for the owner's confirm; Null clears it.
pub fn blocker_set_pending(db: &Db, id: i64, pending: &Value) -> Res<()> {
    let text = if pending.is_null() {
        String::new()
    } else {
        pending.to_string()
    };
    db.conn().execute(
        "UPDATE v2_blockers SET pending = ?2 WHERE id = ?1",
        params![id, text],
    )?;
    Ok(())
}

/// Every blocker of a plan, open or closed, oldest first.
pub fn blockers(db: &Db, plan_id: i64) -> Res<Vec<Blocker>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {BLOCKER_COLS} FROM v2_blockers WHERE plan_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map([plan_id], blocker_row)?;
    rows.collect()
}

/// Ends a blocker: `resolved` with what the owner's answer changed, or `dropped`.
pub fn blocker_close(db: &Db, id: i64, status: &str, resolution: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_blockers SET status = ?2, resolution = ?3, resolved_at = ?4 WHERE id = ?1",
        params![id, status, resolution, now()],
    )?;
    Ok(())
}

// --- handovers -----------------------------------------------------------------------------------------------------

pub fn handover_add(db: &Db, step_id: i64, session_id: &str, body: &Value) -> Res<i64> {
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_handovers (step_id, session_id, body, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![step_id, session_id, body.to_string(), now()],
    )?;
    Ok(c.last_insert_rowid())
}

/// The newest handover of a step: (session id, body).
pub fn handover_latest(db: &Db, step_id: i64) -> Res<Option<(String, Value)>> {
    db.conn()
        .query_row(
            "SELECT session_id, body FROM v2_handovers WHERE step_id = ?1 ORDER BY id DESC LIMIT 1",
            [step_id],
            |r| {
                let body: String = r.get(1)?;
                Ok((
                    r.get(0)?,
                    serde_json::from_str(&body).unwrap_or(Value::Null),
                ))
            },
        )
        .optional()
}

/// The newest handover of a step with its id: (id, session id, body).
pub fn handover_newest(db: &Db, step_id: i64) -> Res<Option<(i64, String, Value)>> {
    db.conn()
        .query_row(
            "SELECT id, session_id, body FROM v2_handovers WHERE step_id = ?1 ORDER BY id DESC LIMIT 1",
            [step_id],
            |r| {
                let body: String = r.get(2)?;
                Ok((r.get(0)?, r.get(1)?, serde_json::from_str(&body).unwrap_or(Value::Null)))
            },
        )
        .optional()
}

/// Replaces a handover's body (the runner adds what it knows for certain to the agent's parts).
/// Every handover of a step, oldest first: (id, session id, body).
pub fn handovers(db: &Db, step_id: i64) -> Res<Vec<(i64, String, Value)>> {
    let c = db.conn();
    let mut q =
        c.prepare("SELECT id, session_id, body FROM v2_handovers WHERE step_id = ?1 ORDER BY id")?;
    let rows = q.query_map([step_id], |r| {
        let body: String = r.get(2)?;
        Ok((
            r.get(0)?,
            r.get(1)?,
            serde_json::from_str(&body).unwrap_or(Value::Null),
        ))
    })?;
    rows.collect()
}

pub fn handover_set_body(db: &Db, id: i64, body: &Value) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_handovers SET body = ?2 WHERE id = ?1",
        params![id, body.to_string()],
    )?;
    Ok(())
}

// --- facts ---------------------------------------------------------------------------------------------------------

fn fact_row(r: &Row) -> Res<Fact> {
    Ok(Fact {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        step_id: r.get(2)?,
        kind: r.get(3)?,
        text: r.get(4)?,
        for_step: r.get(5)?,
        created_at: r.get(6)?,
    })
}

const FACT_COLS: &str = "id, plan_id, step_id, kind, text, for_step, created_at";

pub fn fact_add(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    kind: &str,
    text: &str,
    for_step: &str,
) -> Res<Fact> {
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_facts (plan_id, step_id, kind, text, for_step, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![plan_id, step_id, kind, text, for_step, now()],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {FACT_COLS} FROM v2_facts WHERE id = ?1"),
        [id],
        fact_row,
    )
}

pub fn facts(db: &Db, plan_id: i64) -> Res<Vec<Fact>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {FACT_COLS} FROM v2_facts WHERE plan_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map([plan_id], fact_row)?;
    rows.collect()
}

/// Facts whose text holds every word of the query (case-insensitive), newest first.
pub fn facts_search(db: &Db, plan_id: i64, query: &str) -> Res<Vec<Fact>> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    let mut all = facts(db, plan_id)?;
    all.retain(|f| {
        let t = f.text.to_lowercase();
        words.iter().all(|w| t.contains(w.as_str()))
    });
    all.reverse();
    Ok(all)
}

// --- timeline ------------------------------------------------------------------------------------------------------

fn event_row(r: &Row) -> Res<Event> {
    let data: String = r.get(8)?;
    Ok(Event {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        run_id: r.get(2)?,
        step_id: r.get(3)?,
        at: r.get(4)?,
        actor: r.get(5)?,
        event: r.get(6)?,
        reason: r.get(7)?,
        data: serde_json::from_str(&data).unwrap_or(Value::Null),
    })
}

const EVENT_COLS: &str = "id, plan_id, run_id, step_id, at, actor, event, reason, data";

/// One line of the timeline: every state change has one, with who did it and why.
#[allow(clippy::too_many_arguments)]
pub fn timeline_add(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    step_id: Option<i64>,
    actor: &str,
    event: &str,
    reason: &str,
    data: &Value,
) -> Res<i64> {
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_timeline (plan_id, run_id, step_id, at, actor, event, reason, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            plan_id,
            run_id,
            step_id,
            now(),
            actor,
            event,
            reason,
            data.to_string()
        ],
    )?;
    let id = c.last_insert_rowid();
    drop(c);
    if actor == "runner"
        && let Some(kind) = super::runjudge::record_kind(event)
    {
        let _ = super::runjudge::note(db, plan_id, run_id, step_id, kind, reason);
    }
    Ok(id)
}

/// The plan's timeline after event `after_id` (0 = from the start), oldest first.
pub fn timeline(db: &Db, plan_id: i64, after_id: i64) -> Res<Vec<Event>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {EVENT_COLS} FROM v2_timeline WHERE plan_id = ?1 AND id > ?2 ORDER BY id"
    ))?;
    let rows = q.query_map(params![plan_id, after_id], event_row)?;
    rows.collect()
}

/// The plan's timeline after event `after_id` and, with `before_id`, before it, oldest first.
pub fn timeline_between(
    db: &Db,
    plan_id: i64,
    after_id: i64,
    before_id: Option<i64>,
) -> Res<Vec<Event>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {EVENT_COLS} FROM v2_timeline WHERE plan_id = ?1 AND id > ?2 AND (?3 IS NULL OR id < ?3) ORDER BY id"
    ))?;
    let rows = q.query_map(params![plan_id, after_id, before_id], event_row)?;
    rows.collect()
}

pub fn timeline_of_run(db: &Db, run_id: &str) -> Res<Vec<Event>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {EVENT_COLS} FROM v2_timeline WHERE run_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map([run_id], event_row)?;
    rows.collect()
}

/// The lines named `event` of the plan's newest run (the run whose `run_started` line is the newest), oldest first.
pub fn newest_run_events(db: &Db, plan_id: i64, event: &str) -> Res<Vec<Event>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {EVENT_COLS} FROM v2_timeline WHERE plan_id = ?1 AND event = ?2 AND run_id = (SELECT run_id FROM \
         v2_timeline WHERE plan_id = ?1 AND event = 'run_started' ORDER BY id DESC LIMIT 1) ORDER BY id"
    ))?;
    let rows = q.query_map(params![plan_id, event], event_row)?;
    rows.collect()
}

// --- attempts ------------------------------------------------------------------------------------------------------

fn attempt_row(r: &Row) -> Res<Attempt> {
    Ok(Attempt {
        id: r.get(0)?,
        step_id: r.get(1)?,
        run_id: r.get(2)?,
        try_no: r.get(3)?,
        model: r.get(4)?,
        session_id: r.get(5)?,
        approach: r.get(6)?,
        fingerprint: r.get(7)?,
        checks_before: r.get(8)?,
        checks_after: r.get(9)?,
        cost: r.get(10)?,
        started_at: r.get(11)?,
        ended_at: r.get(12)?,
        outcome: r.get(13)?,
        usage: TurnUse {
            input_tokens: r.get(14)?,
            output_tokens: r.get(15)?,
            cache_read_tokens: r.get(16)?,
            seconds: r.get(17)?,
            start_tokens: r.get(18)?,
        },
        piece: r.get(19)?,
    })
}

const ATTEMPT_COLS: &str = "id, step_id, run_id, try_no, model, session_id, approach, fingerprint, checks_before, \
                            checks_after, cost, started_at, ended_at, outcome, input_tokens, output_tokens, \
                            cache_read_tokens, seconds, start_tokens, piece";

/// Starts an attempt; its try number follows the step's earlier attempts (a record, never a limit).
pub fn attempt_start(
    db: &Db,
    step_id: i64,
    run_id: &str,
    model: &str,
    session_id: &str,
    approach: &str,
    checks_before: i64,
) -> Res<Attempt> {
    let c = db.conn();
    let try_no: i64 = c.query_row(
        "SELECT COUNT(*) + 1 FROM v2_attempts WHERE step_id = ?1 AND piece = 0",
        [step_id],
        |r| r.get(0),
    )?;
    c.execute(
        "INSERT INTO v2_attempts (step_id, run_id, try_no, model, session_id, approach, checks_before, started_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![step_id, run_id, try_no, model, session_id, approach, checks_before, now()],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {ATTEMPT_COLS} FROM v2_attempts WHERE id = ?1"),
        [id],
        attempt_row,
    )
}

pub fn attempt_set_session(db: &Db, id: i64, session_id: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_attempts SET session_id = ?2 WHERE id = ?1",
        params![id, session_id],
    )?;
    Ok(())
}

/// The approach the attempt's session named (`approach_name`).
pub fn attempt_set_approach(db: &Db, id: i64, approach: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_attempts SET approach = ?2 WHERE id = ?1",
        params![id, approach],
    )?;
    Ok(())
}

pub fn attempt_finish(
    db: &Db,
    id: i64,
    outcome: &str,
    checks_after: i64,
    fingerprint: &str,
    cost: f64,
) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_attempts SET outcome = ?2, checks_after = ?3, fingerprint = ?4, cost = ?5, ended_at = ?6
         WHERE id = ?1",
        params![id, outcome, checks_after, fingerprint, cost, now()],
    )?;
    Ok(())
}

/// Starts the turn of a step's piece (lanes plan step 5): kept with the step, so its cost and tokens count toward the
/// step and the run, and marked with the piece's number; its try number counts that piece's turns only.
pub fn attempt_start_piece(
    db: &Db,
    step_id: i64,
    run_id: &str,
    model: &str,
    piece: i64,
    checks_before: i64,
) -> Res<Attempt> {
    let c = db.conn();
    let try_no: i64 = c.query_row(
        "SELECT COUNT(*) + 1 FROM v2_attempts WHERE step_id = ?1 AND piece = ?2",
        params![step_id, piece],
        |r| r.get(0),
    )?;
    c.execute(
        "INSERT INTO v2_attempts (step_id, run_id, try_no, model, session_id, approach, checks_before, started_at, piece)
         VALUES (?1, ?2, ?3, ?4, '', '', ?5, ?6, ?7)",
        params![step_id, run_id, try_no, model, checks_before, now(), piece],
    )?;
    let id = c.last_insert_rowid();
    c.query_row(
        &format!("SELECT {ATTEMPT_COLS} FROM v2_attempts WHERE id = ?1"),
        [id],
        attempt_row,
    )
}

/// Adds to an attempt's cost (the handover note its session wrote after the attempt ended, at a Pause or a Stop).
pub fn attempt_add_cost(db: &Db, id: i64, cost: f64) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_attempts SET cost = cost + ?2 WHERE id = ?1",
        params![id, cost],
    )?;
    Ok(())
}

/// What the attempt's turn used (its tokens, seconds and start-up size).
pub fn attempt_set_usage(db: &Db, id: i64, u: &TurnUse) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_attempts SET input_tokens = ?2, output_tokens = ?3, cache_read_tokens = ?4, seconds = ?5,
         start_tokens = ?6 WHERE id = ?1",
        params![
            id,
            u.input_tokens,
            u.output_tokens,
            u.cache_read_tokens,
            u.seconds,
            u.start_tokens
        ],
    )?;
    Ok(())
}

/// Every turn of a step, its pieces' turns too (lanes plan step 5: their cost and tokens count toward the step).
pub fn attempts(db: &Db, step_id: i64) -> Res<Vec<Attempt>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {ATTEMPT_COLS} FROM v2_attempts WHERE step_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map([step_id], attempt_row)?;
    rows.collect()
}

/// The step's own turns, its pieces' turns left out (what a step's session, its tries and its resume are read from).
pub fn own_attempts(db: &Db, step_id: i64) -> Res<Vec<Attempt>> {
    Ok(attempts(db, step_id)?
        .into_iter()
        .filter(|a| a.piece == 0)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(number: &str, title: &str) -> NewStep {
        NewStep {
            number: number.into(),
            title: title.into(),
            section: "A".into(),
            goal: format!("goal of {title}"),
            requirements: vec!["one".into(), "two".into()],
            needs: vec!["1".into()],
            model: "claude-sonnet-5-5".into(),
            ..Default::default()
        }
    }

    // A master that ended in a run (a crash, a restart) left it "running": the next start closes it, its try ends as
    // paused (no failed try), its step is open again, and a finished run is left as it was.
    #[test]
    fn a_run_cut_off_by_its_master_is_closed_at_the_next_start() {
        let db = Db::open_in_memory().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(&db, p.id, &step("1", "One")).unwrap();
        run_start(&db, p.id, "old").unwrap();
        run_end(&db, "old", "finished").unwrap();
        run_start(&db, p.id, "run1").unwrap();
        plan_set_status(&db, p.id, "running").unwrap();
        step_set_status(&db, s.id, Status::Working).unwrap();
        let a = attempt_start(&db, s.id, "run1", "m", "sess1", "", 0).unwrap();

        assert_eq!(close_cut_off(&db).unwrap(), 1);
        assert_eq!(run_status(&db, "run1").unwrap().as_deref(), Some("stopped"));
        assert_eq!(run_status(&db, "old").unwrap().as_deref(), Some("finished"));
        let tried = &attempts(&db, s.id).unwrap()[0];
        assert_eq!((tried.id, tried.outcome.as_str()), (a.id, "paused"));
        assert!(tried.ended_at.is_some());
        assert_eq!(step_get(&db, s.id).unwrap().status, Status::Open);
        assert_eq!(plan_get(&db, p.id).unwrap().status, "stopped");
        assert_eq!(close_cut_off(&db).unwrap(), 0, "nothing left to close");
    }

    #[test]
    fn a_plan_is_made_once_per_project_and_file_and_keeps_its_brief() {
        let db = Db::open_in_memory().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let again = plan_open(&db, "proj", "PLAN.md", "Other title").unwrap();
        assert_eq!(p.id, again.id);
        assert_eq!(again.title, "Plan");
        let brief = Brief {
            goal: "Release tool".into(),
            design: vec![Decision {
                text: "PHP under WNMP, no own server".into(),
                why: "owner tests PHP there".into(),
            }],
            ..Default::default()
        };
        plan_set_brief(&db, p.id, &brief).unwrap();
        assert_eq!(plan_get(&db, p.id).unwrap().brief, brief);
        assert!(plan_find(&db, "proj", "OTHER.md").unwrap().is_none());
    }

    #[test]
    fn steps_keep_plan_order_and_sub_steps_go_right_after_their_parent() {
        let db = Db::open_in_memory().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s1 = step_add(&db, p.id, &step("1", "first")).unwrap();
        let s2 = step_add(&db, p.id, &step("2", "second")).unwrap();
        let a = step_add_after(
            &db,
            p.id,
            s1.id,
            &NewStep {
                parent_id: Some(s1.id),
                ..step("1a", "sub a")
            },
        )
        .unwrap();
        step_add_after(
            &db,
            p.id,
            s1.id,
            &NewStep {
                parent_id: Some(s1.id),
                ..step("1b", "sub b")
            },
        )
        .unwrap();
        let order: Vec<String> = steps(&db, p.id)
            .unwrap()
            .into_iter()
            .map(|s| s.number)
            .collect();
        assert_eq!(order, vec!["1", "1a", "1b", "2"]);
        assert_eq!(a.parent_id, Some(s1.id));
        assert_eq!(a.requirements, vec!["one", "two"]);
        step_set_status(&db, s2.id, Status::SetAside).unwrap();
        assert_eq!(
            step_by_number(&db, p.id, "2").unwrap().unwrap().status,
            Status::SetAside
        );
    }

    #[test]
    fn checks_grants_blockers_facts_timeline_and_attempts_round_trip() {
        let db = Db::open_in_memory().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(&db, p.id, &step("1", "first")).unwrap();

        let c = check_add(
            &db,
            p.id,
            Some(s.id),
            "tests",
            &json!({"command": "cargo test", "min": 3}),
        )
        .unwrap();
        check_add(&db, p.id, None, "url", &json!({"url": "http://x.local"})).unwrap();
        check_set_result(&db, c.id, true, "3 passed").unwrap();
        let got = checks(&db, p.id, Some(s.id)).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].last_ok, Some(true));
        assert_eq!(checks(&db, p.id, None).unwrap().len(), 1);

        let g = NewGrant {
            step_id: None,
            target_kind: "host",
            target: "basevm376",
            action: "restart",
            granted_by: "owner",
            why: "start form",
        };
        grant_add(&db, p.id, &g).unwrap();
        grant_add(
            &db,
            p.id,
            &NewGrant {
                step_id: Some(s.id),
                action: "write",
                ..g
            },
        )
        .unwrap();
        assert_eq!(grants_for(&db, p.id, Some(s.id)).unwrap().len(), 2);
        assert_eq!(grants_for(&db, p.id, None).unwrap().len(), 1);

        let b = blocker_add(
            &db,
            p.id,
            Some(s.id),
            "secret",
            "SMTP password",
            "",
            &["enter it".into()],
        )
        .unwrap();
        assert_eq!(blockers_open(&db, p.id).unwrap().len(), 1);
        blocker_close(&db, b.id, "resolved", "stored in the credential store").unwrap();
        assert!(blockers_open(&db, p.id).unwrap().is_empty());

        fact_add(
            &db,
            p.id,
            Some(s.id),
            "finding",
            "The site admin is at /qadmin",
            "",
        )
        .unwrap();
        fact_add(&db, p.id, None, "promise", "Wire the button", "3").unwrap();
        assert_eq!(facts_search(&db, p.id, "ADMIN qadmin").unwrap().len(), 1);

        run_start(&db, p.id, "run1").unwrap();
        timeline_add(
            &db,
            p.id,
            Some("run1"),
            Some(s.id),
            "runner",
            "started",
            "first open step",
            &json!({}),
        )
        .unwrap();
        let last = timeline_add(
            &db,
            p.id,
            Some("run1"),
            None,
            "owner",
            "granted",
            "",
            &json!({"g": 1}),
        )
        .unwrap();
        assert_eq!(timeline_of_run(&db, "run1").unwrap().len(), 2);
        assert_eq!(
            timeline(&db, p.id, last - 1).unwrap()[0].data,
            json!({"g": 1})
        );
        run_end(&db, "run1", "finished").unwrap();
        assert_eq!(
            run_status(&db, "run1").unwrap().as_deref(),
            Some("finished")
        );

        let a1 = attempt_start(&db, s.id, "run1", "m", "", "first way", 0).unwrap();
        attempt_finish(&db, a1.id, "not_yet", 1, "fp", 0.2).unwrap();
        let a2 = attempt_start(&db, s.id, "run1", "m", "sess", "second way", 1).unwrap();
        assert_eq!(a2.try_no, 2);
        assert_eq!(attempts(&db, s.id).unwrap()[0].fingerprint, "fp");
        // What a turn used is kept with its attempt; a new attempt starts at nothing.
        assert_eq!(a2.usage, TurnUse::default());
        let used = TurnUse {
            input_tokens: 1200,
            output_tokens: 300,
            cache_read_tokens: 25_000,
            seconds: 42.5,
            start_tokens: 18_000,
        };
        attempt_set_usage(&db, a1.id, &used).unwrap();
        let tried = attempts(&db, s.id).unwrap();
        assert_eq!(tried[0].usage, used);
        assert_eq!(tried[0].usage.tokens(), 26_500);
        assert_eq!(tried[1].usage, TurnUse::default());

        handover_add(&db, s.id, "sess", &json!({"next_action": "write the form"})).unwrap();
        let (sess, body) = handover_latest(&db, s.id).unwrap().unwrap();
        assert_eq!(sess, "sess");
        assert_eq!(body["next_action"], "write the form");
    }

    #[test]
    fn deleting_a_plan_removes_its_rows() {
        let db = Db::open_in_memory().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(&db, p.id, &step("1", "first")).unwrap();
        check_add(&db, p.id, Some(s.id), "file", &json!({"path": "a"})).unwrap();
        db.conn()
            .execute("DELETE FROM v2_plans WHERE id = ?1", [p.id])
            .unwrap();
        let n: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM v2_checks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
