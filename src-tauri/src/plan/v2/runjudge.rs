//! PLAN-RUNNER-V2 step 47: the plan's judge. One judge per plan, living from the plan's first run to its end (days or
//! months), watching the plan and its runs from above. Step agents and the runner ask it; it answers with its reasons,
//! sends work back naming what it rests on, keeps things for the report, or brings what it cannot decide to the owner.
//!
//! Its record lives in the database and is written the moment anything happens, never at the end:
//!
//! 1. **The plan as the judge understands it**, kept current: the brief, every step with its status, what it is for
//!    and what happened in it (built from the plan's own records each time, so it reads as now, not day one);
//! 2. **the full log** (`v2_judge_log`): every question and verdict with what it rested on, the owner's answers and
//!    overturns (final), plan changes, model switches, new sessions; never cut or dropped, and also kept as a plain
//!    text file the judge can read;
//! 3. **how the owner decides** in this project: the owner's own final words in the plan and the remembered decisions.
//!
//! The judge's session is resumed for every question, across runs and days, so the prompt cache serves what it already
//! read. When it cannot be resumed (expired, a restart, an agent update, another machine) or the judge's model was
//! switched, a new session starts from parts 1 and 3 in full plus the newest log entries, and is pointed at the log
//! file for anything older: a six-month plan starts from the same size and loses nothing. When no judge answers at
//! all, `ask` fails and the caller falls back to the per-question judges, so a run never stops on the judge's silence.

use super::db::{self, Res, Step};
use crate::plan::env::{Flow, RunEnv, TurnRequest};
use crate::plan::turn::TurnSetup;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The newest log entries a new session reads in full (older ones are in the log file).
pub const LOG_TAIL: usize = 20;
/// The decisions the judge's index keeps (the newest; older ones are in the log file), so its size stays flat.
const INDEX_DECISIONS: usize = 25;
/// The open steps and lane-order lines the judge's index keeps.
const INDEX_LINES: usize = 30;
/// The most characters of one log entry in a prompt.
const ENTRY_CHARS: usize = 1500;
/// The most characters of one log or decision line in a new session's record (PLAN-SLIM step 7: the whole line is in
/// the log file and the index).
const RECORD_LINE_CHARS: usize = 300;

/// The most context (tokens) a judge session is resumed with; a bigger one is replaced by a new session that reads the
/// record (a few thousand tokens plus what it opens), since a resumed session re-reads all of its context each call.
pub const SESSION_LIMIT: u64 = 60_000;
/// A judge session idle longer than this (the prompt cache's life, one hour) starts anew instead of being resumed.
pub const IDLE_LIMIT_MS: i64 = 60 * 60 * 1000;

/// The time of a session's newest transcript line that has one (Claude Code's `timestamp`), in milliseconds.
fn last_at_ms(lines: &[String]) -> Option<i64> {
    lines.iter().rev().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        let t = v["timestamp"].as_str()?.parse::<jiff::Timestamp>().ok()?;
        Some(t.as_millisecond())
    })
}

/// The judge's role, given once to each new session.
pub const ROLE: &str = "You are the judge of this plan. You watch the plan and its runs from above, for as long as \
the plan lives. Step agents and the runner ask you; you decide from the case, the evidence the runner gives you (it \
runs every check, proof and command itself and hands you the real output) and what you look up in the project \
(read-only). The owner's own words are final. The owner's memory and Jagnar's knowledge are suggestions, never rules; \
the plan beats them. Answer whatever the plan, the owner's words, memory or a sensible default settles yourself; \
bring to the owner only what you truly cannot decide (secrets and sign-ins, money, sending, accounts, other machines, \
facts only the owner knows, changes to the plan's scope, or a real choice between ways), as a consultation: the \
problem, what you checked, two or three options with your pick first. Never send work back on an opinion: a send-back \
names what it rests on (a command's output, a file and line, a failed check). When the owner's memory, Jagnar's \
knowledge or a plan line settles a question, decide it yourself and say so in rests_on, starting with what it is: \"memory: <the entry's title>\", \"knowledge: <the note>\" or \"plan: <the \
line>\" (a plan that says otherwise beats memory, without a question).\n\
Answer every question with JSON only, one of:\n\
{\"verdict\": \"decided\", \"answer\": \"...\", \"why\": \"...\", \"rests_on\": \"...\"}\n\
{\"verdict\": \"send_back\", \"what\": \"what to change\", \"rests_on\": \"the output, file and line or check\"}\n\
{\"verdict\": \"report\", \"line\": \"what the owner should read in the report\"}\n\
{\"verdict\": \"leave_open\", \"line\": \"a step's verdict only: the owner chose to leave this step open\"}\n\
{\"verdict\": \"ask_owner\", \"problem\": \"...\", \"checked\": \"what you already checked\", \"options\": [\"...\", \
\"...\"], \"recommended\": 1}";

/// A judge's verdict.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Settled by the judge: the answer, why, and what it rests on.
    Decided {
        answer: String,
        why: String,
        rests_on: String,
    },
    /// The work goes back: what to change, and the evidence it rests on.
    SendBack { what: String, rests_on: String },
    /// Nothing holds; the owner reads it in the report.
    Report { line: String },
    /// The step's own work is kept, but the owner chose to do the rest (an owner step left open in the start
    /// form): the step is not done and waits for the owner.
    LeaveOpen { line: String },
    /// Only the owner can decide: a consultation. `recommended` is 1-based (0: none).
    AskOwner {
        problem: String,
        checked: String,
        options: Vec<String>,
        recommended: usize,
    },
}

impl Verdict {
    pub fn kind(&self) -> &'static str {
        match self {
            Verdict::Decided { .. } => "decided",
            Verdict::SendBack { .. } => "send_back",
            Verdict::Report { .. } => "report",
            Verdict::LeaveOpen { .. } => "leave_open",
            Verdict::AskOwner { .. } => "ask_owner",
        }
    }

    /// What the verdict rests on (empty for a report line or a consultation).
    pub fn rests_on(&self) -> &str {
        match self {
            Verdict::Decided { rests_on, .. } | Verdict::SendBack { rests_on, .. } => rests_on,
            _ => "",
        }
    }

    /// The verdict in a line (the log, the timeline).
    pub fn line(&self) -> String {
        match self {
            Verdict::Decided {
                answer,
                why,
                rests_on,
            } => {
                let mut l = format!("decided: {answer}");
                if !why.is_empty() {
                    l.push_str(&format!(" (why: {why})"));
                }
                if !rests_on.is_empty() {
                    l.push_str(&format!(" [rests on: {rests_on}]"));
                }
                l
            }
            Verdict::SendBack { what, rests_on } => {
                format!("send back: {what} [rests on: {rests_on}]")
            }
            Verdict::Report { line } => format!("for the report: {line}"),
            Verdict::LeaveOpen { line } => format!("left open for the owner: {line}"),
            Verdict::AskOwner {
                problem, options, ..
            } => format!(
                "ask the owner: {problem} (options: {})",
                options.join(" / ")
            ),
        }
    }
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

/// The judge's answer. A send-back that names nothing it rests on is only a report line: an opinion never sends work
/// back. None when it cannot be read.
pub fn parse_verdict(answer: &str) -> Option<Verdict> {
    let v = crate::plan::js::json_in(answer)?;
    let kind = text(&v, "verdict")
        .to_ascii_lowercase()
        .replace([' ', '-'], "_");
    Some(match kind.as_str() {
        "decided" | "decide" | "answer" => {
            let answer = text(&v, "answer");
            if answer.is_empty() {
                return None;
            }
            Verdict::Decided {
                answer,
                why: text(&v, "why"),
                rests_on: text(&v, "rests_on"),
            }
        }
        "send_back" | "sendback" => {
            let what = text(&v, "what");
            if what.is_empty() {
                return None;
            }
            let rests_on = text(&v, "rests_on");
            if rests_on.is_empty() {
                Verdict::Report { line: what }
            } else {
                Verdict::SendBack { what, rests_on }
            }
        }
        "leave_open" | "stay_open" | "leave_it_open" => {
            let line = text(&v, "line");
            if line.is_empty() {
                return None;
            }
            Verdict::LeaveOpen { line }
        }
        "report" => {
            let line = text(&v, "line");
            if line.is_empty() {
                return None;
            }
            Verdict::Report { line }
        }
        "ask_owner" | "owner" | "consult" => {
            let problem = text(&v, "problem");
            if problem.is_empty() {
                return None;
            }
            let options: Vec<String> = v["options"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|o| o.as_str().map(|s| s.trim().to_string()))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let recommended = v["recommended"]
                .as_u64()
                .map(|n| n as usize)
                .filter(|n| (1..=options.len()).contains(n))
                .unwrap_or(0);
            Verdict::AskOwner {
                problem,
                checked: text(&v, "checked"),
                options,
                recommended,
            }
        }
        _ => return None,
    })
}

/// What a verdict rests on, by its kind (step 51; the report's "Decided by the judge" shows it): `memory` (an entry of
/// the owner's memory), `knowledge` (Jagnar's knowledge), `plan` (a plan line), `owner` (the owner's own words), else
/// `evidence` (what the runner ran and saw, the project). Empty when it names nothing.
pub fn rests_from(rests_on: &str) -> &'static str {
    let r = rests_on.trim_start().to_lowercase();
    let starts = |w: &str| {
        r.strip_prefix(w)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', ' ', '\'', '’']))
    };
    if r.is_empty() {
        ""
    } else if starts("memory") || starts("the owner's memory") {
        "memory"
    } else if starts("knowledge") || starts("jagnar's knowledge") || starts("the brain") {
        "knowledge"
    } else if starts("plan") || starts("the plan") {
        "plan"
    } else if starts("owner") || starts("the owner") {
        "owner"
    } else {
        "evidence"
    }
}

/// The `still_open` list of a judge's answer (empty when it has none).
pub fn still_open_in(answer: &str) -> Vec<String> {
    crate::plan::js::json_in(answer)
        .and_then(|v| v["still_open"].as_array().cloned())
        .map(|a| {
            a.iter()
                .filter_map(|o| o.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The question of the plan's end, asked once every step is done: the judge's last verdict on the whole plan. It
/// folds in what the finishing pass was: the runner hands it the project's full checks and the run's whole diff.
pub const END_QUESTION: &str = "Every step of the plan is done. Give your last verdict on the whole plan. Look at \
the project's full checks and the run's whole diff below (read any file you need): leftovers, debug code, steps that \
do not fit together, Done notes the code does not bear out, anything the plan's goal still lacks. Decide yourself how \
deep to look from what happened in the plan. Answer \"decided\" when the plan is done as it is, \"send_back\" with \
what a worker session must fix and what it rests on, \"report\" for what the owner should only read, or \
\"ask_owner\". Add \"still_open\": [\"...\"] to any answer: what is left open after this plan, one line each (an \
empty list when nothing is).";

/// The judge's model: the owner's pick, else the run agent's Opus-tier model (slim runner 2026-12-16: a Fable judge
/// cost 30% of a run's spend; the strongest tier only when the owner picks it), else its strongest model (its models
/// come strongest first: a paid one when the run has a paid agent, the best free one on Jagnar's free models), else
/// the agent's default, else the run's model.
pub fn pick_model(
    pick: Option<&str>,
    models: &[crate::plan::routing::AgentModel],
    default_model: &str,
    run_model: &str,
) -> String {
    let opus = models
        .iter()
        .find(|m| m.id.to_ascii_lowercase().contains("opus"));
    [
        pick.unwrap_or(""),
        opus.or(models.first()).map(|m| m.id.as_str()).unwrap_or(""),
        default_model,
        run_model,
    ]
    .iter()
    .map(|m| m.trim())
    .find(|m| !m.is_empty())
    .unwrap_or("")
    .to_string()
}

/// The step reviews' model (claims, spec, quality): the owner's pick; else Sonnet on Claude Code (strong enough to
/// review, far less costly than Opus); else the agent's least costly listed model (its last); else empty (the step's
/// own model, as before).
pub fn pick_review_model(
    pick: Option<&str>,
    setup: &TurnSetup,
    models: &[crate::plan::routing::AgentModel],
) -> String {
    let pick = pick.unwrap_or("").trim();
    if !pick.is_empty() {
        return pick.to_string();
    }
    let agent = setup.agent_override.as_deref().unwrap_or(&setup.provider);
    if agent == "claude-code"
        && let Some(m) = models
            .iter()
            .map(|m| m.id.clone())
            .chain(crate::plan::prompts::claude_code_models())
            .find(|m| m.to_ascii_lowercase().contains("sonnet"))
    {
        return m;
    }
    if agent == "jagnar" {
        return String::new();
    }
    models.last().map(|m| m.id.clone()).unwrap_or_default()
}

/// The judge runs on a free model (Jagnar's own agent): it brings borderline questions to the owner more often, and
/// the report says so.
pub fn on_free(setup: &TurnSetup, model: &str) -> bool {
    crate::plan::runner::is_free(model) || setup.provider == "jagnar"
}

/// Told to a judge on a free model.
const FREE_NOTE: &str = "You run on a free model: on a borderline question (one a stronger model might settle \
alone), bring it to the owner rather than guess.";

// -------------------------------------------------------------------------------------------------------------------
// The record.
// -------------------------------------------------------------------------------------------------------------------

/// The judge's standing record for one plan (part 1 is kept here as last built, so the owner can read it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub plan_id: i64,
    /// The session resumed for every question; empty: a new one starts.
    pub session_id: String,
    /// The model the session runs on.
    pub model: String,
    /// The steps whose case this session has read.
    pub cases: Vec<i64>,
    /// The session's cost so far as the agent counts it (a turn's cost is the difference).
    pub session_cost: f64,
    /// Part 1, as last built.
    pub understanding: String,
    /// Part 3, as last built.
    pub ways: String,
    /// The last log entry this session knows of.
    pub told_upto: i64,
    /// The last log entry the judge's index (`index.md`) covers (lanes plan step 9).
    pub index_upto: i64,
    /// The session's token totals and working time so far, as JSON (a turn's use is the difference; lanes plan 11b).
    pub session_use: String,
}

/// A session's totals as the record keeps them.
fn use_of(json: &str) -> db::TurnUse {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    db::TurnUse {
        input_tokens: v["i"].as_i64().unwrap_or(0),
        output_tokens: v["o"].as_i64().unwrap_or(0),
        cache_read_tokens: v["c"].as_i64().unwrap_or(0),
        seconds: v["s"].as_f64().unwrap_or(0.0),
        start_tokens: 0,
    }
}

fn use_json(u: &db::TurnUse) -> String {
    json!({"i": u.input_tokens, "o": u.output_tokens, "c": u.cache_read_tokens, "s": u.seconds})
        .to_string()
}

/// What a turn used: the session's totals less what the record held before (the whole when the session is new).
fn use_delta(total: &db::TurnUse, before: &db::TurnUse) -> db::TurnUse {
    let sub = |t: i64, b: i64| if t >= b { t - b } else { t };
    db::TurnUse {
        input_tokens: sub(total.input_tokens, before.input_tokens),
        output_tokens: sub(total.output_tokens, before.output_tokens),
        cache_read_tokens: sub(total.cache_read_tokens, before.cache_read_tokens),
        seconds: if total.seconds >= before.seconds {
            total.seconds - before.seconds
        } else {
            total.seconds
        },
        start_tokens: 0,
    }
}

/// The model of the plan's judge as last known outside a run (the Inbox, step 49b): its record's, else the one the
/// last run's end named. Empty when the plan has had no judge yet.
pub fn known_model(db: &Db, plan_id: i64) -> String {
    let m = record(db, plan_id).map(|r| r.model).unwrap_or_default();
    if !m.trim().is_empty() {
        return m;
    }
    db::timeline(db, plan_id, 0)
        .unwrap_or_default()
        .iter()
        .rev()
        .find_map(|e| {
            e.data["judge_model"]
                .as_str()
                .filter(|m| !m.trim().is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// The judge's record of a plan (a blank one when it has none yet).
pub fn record(db: &Db, plan_id: i64) -> Res<Record> {
    let c = db.conn();
    let r = c
        .query_row(
            "SELECT session_id, model, cases, session_cost, understanding, ways, told_upto, index_upto, session_use FROM v2_judge
             WHERE plan_id = ?1",
            params![plan_id],
            |r| {
                Ok(Record {
                    plan_id,
                    session_id: r.get(0)?,
                    model: r.get(1)?,
                    cases: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                    session_cost: r.get(3)?,
                    understanding: r.get(4)?,
                    ways: r.get(5)?,
                    told_upto: r.get(6)?,
                    index_upto: r.get(7)?,
                    session_use: r.get(8)?,
                })
            },
        )
        .optional()?;
    Ok(r.unwrap_or(Record {
        plan_id,
        ..Default::default()
    }))
}

fn save(db: &Db, r: &Record) -> Res<()> {
    db.conn().execute(
        "INSERT INTO v2_judge (plan_id, session_id, model, cases, session_cost, understanding, ways, told_upto,
             index_upto, session_use, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?11, ?10)
         ON CONFLICT(plan_id) DO UPDATE SET session_id = ?2, model = ?3, cases = ?4, session_cost = ?5,
             understanding = ?6, ways = ?7, told_upto = ?8, index_upto = ?9, session_use = ?11, updated_at = ?10",
        params![
            r.plan_id,
            r.session_id,
            r.model,
            serde_json::to_string(&r.cases).unwrap_or_else(|_| "[]".into()),
            r.session_cost,
            r.understanding,
            r.ways,
            r.told_upto,
            r.index_upto,
            now(),
            r.session_use
        ],
    )?;
    Ok(())
}

/// One entry of the judge's log.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub at: i64,
    pub run_id: Option<String>,
    pub step_id: Option<i64>,
    /// `question` (with its verdict), `event` (what happened in the plan), `owner` (the owner's own words, final),
    /// `plan_change`, `model_switch`, `session` (a new session started).
    pub kind: String,
    pub text: String,
    /// For a question: the verdict's kind (`decided`, `send_back`, `report`, `ask_owner`).
    pub verdict: String,
    pub data: Value,
    pub by: String,
    pub cost: f64,
}

impl Entry {
    /// The entry in a line, as the judge and the log file read it.
    pub fn line(&self, steps: &[Step]) -> String {
        let step = self
            .step_id
            .and_then(|id| steps.iter().find(|s| s.id == id))
            .map(|s| format!(" step {}", s.number))
            .unwrap_or_default();
        let mut l = format!(
            "#{} [{}{step}] {}",
            self.id,
            self.kind,
            self.text.replace('\n', " ")
        );
        if self.kind == "owner" {
            l.push_str(" (FINAL, the owner's own words)");
        }
        if let Some(v) = self.data["verdict_line"].as_str() {
            l.push_str(&format!(" -> {v}"));
        }
        l.chars().take(ENTRY_CHARS).collect()
    }
}

const ENTRY_COLS: &str = "id, at, run_id, step_id, kind, text, verdict, data, by, cost";

fn entry_row(r: &rusqlite::Row) -> Res<Entry> {
    Ok(Entry {
        id: r.get(0)?,
        at: r.get(1)?,
        run_id: r.get(2)?,
        step_id: r.get(3)?,
        kind: r.get(4)?,
        text: r.get(5)?,
        verdict: r.get(6)?,
        data: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or(Value::Null),
        by: r.get(8)?,
        cost: r.get(9)?,
    })
}

/// The whole log of a plan's judge, oldest first.
pub fn log(db: &Db, plan_id: i64) -> Res<Vec<Entry>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {ENTRY_COLS} FROM v2_judge_log WHERE plan_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map(params![plan_id], entry_row)?;
    rows.collect()
}

#[allow(clippy::too_many_arguments)]
fn add(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    step_id: Option<i64>,
    kind: &str,
    text: &str,
    verdict: &str,
    data: &Value,
    by: &str,
    cost: f64,
) -> Res<i64> {
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_judge_log (plan_id, at, run_id, step_id, kind, text, verdict, data, by, cost)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![plan_id, now(), run_id, step_id, kind, text, verdict, data.to_string(), by, cost],
    )?;
    Ok(c.last_insert_rowid())
}

/// Tells the judge what happened (a step done or sent back, the owner's words, a plan change): written at once, and
/// read by the judge with its next question. `kind`: `event`, `owner`, `plan_change`.
pub fn note(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    step_id: Option<i64>,
    kind: &str,
    text: &str,
) -> Res<i64> {
    add(
        db,
        plan_id,
        run_id,
        step_id,
        kind,
        text,
        "",
        &json!({}),
        "",
        0.0,
    )
}

/// The judge's log kind for a timeline event of the reviewers (`review`), the doctor (`doctor`) or fresh eyes
/// (`fresh_eyes`): these are copied into the log as they happen, so the judge reads them with its next question.
pub fn record_kind(event: &str) -> Option<&'static str> {
    use super::{doctor, loopguard, review};
    match event {
        review::SPEC_EVENT
        | review::MISSING_EVENT
        | review::DRIFT_EVENT
        | review::QUALITY_EVENT
        | review::CONFIRMED_EVENT
        | review::NOT_CONFIRMED_EVENT => Some("review"),
        doctor::CALLED_EVENT | doctor::DIAGNOSIS_EVENT | doctor::REJECTED_EVENT => Some("doctor"),
        loopguard::FRESH_EYES_EVENT => Some("fresh_eyes"),
        _ => None,
    }
}

/// Tells the judge the plan changed (a confirmed plan change): a `plan_change` entry it reads with its next question,
/// and the touched steps' cases are read again by its session the next time each is asked about.
pub fn plan_changed(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    touched: &[i64],
    text: &str,
) -> Res<i64> {
    let id = note(db, plan_id, run_id, None, "plan_change", text)?;
    let mut rec = record(db, plan_id)?;
    if rec.session_id.is_empty() && rec.cases.is_empty() {
        return Ok(id);
    }
    rec.cases.retain(|c| !touched.contains(c));
    save(db, &rec)?;
    Ok(id)
}

/// Part 1: the plan as the judge understands it, built from the plan's own records so it always reads as now.
pub fn understanding(db: &Db, plan_id: i64) -> Res<String> {
    let plan = db::plan_get(db, plan_id)?;
    let steps = db::steps(db, plan_id)?;
    let entries = log(db, plan_id)?;
    let b = &plan.brief;
    let mut p = format!("The plan ({}):\n", plan.file);
    if !b.goal.is_empty() {
        p.push_str(&format!("Goal: {}\n", b.goal));
    }
    for d in &b.design {
        if d.why.is_empty() {
            p.push_str(&format!("Design: {}\n", d.text));
        } else {
            p.push_str(&format!("Design: {} (why: {})\n", d.text, d.why));
        }
    }
    for d in &b.not_doing {
        p.push_str(&format!("Not doing: {d}\n"));
    }
    for d in &b.constraints {
        p.push_str(&format!("Constraint: {d}\n"));
    }
    for d in &b.done_when {
        p.push_str(&format!("Done when: {d}\n"));
    }
    p.push_str("\nThe steps:\n");
    for s in &steps {
        p.push_str(&format!(
            "{} {} [{}]\n",
            s.number,
            s.title,
            s.status.as_str()
        ));
        let what = if !s.goal.is_empty() {
            s.goal.clone()
        } else {
            s.details
                .iter()
                .map(|d| d.trim().trim_start_matches(['-', '*']).trim())
                .find(|d| !d.is_empty())
                .unwrap_or("")
                .to_string()
        };
        if !what.is_empty() {
            p.push_str(&format!("  for: {what}\n"));
        }
        if !s.done_note.is_empty() {
            let n: String = s.done_note.chars().take(300).collect();
            p.push_str(&format!("  done: {}\n", n.replace('\n', " ")));
        }
        if let Some(last) = entries
            .iter()
            .rev()
            .find(|e| e.step_id == Some(s.id) && e.kind == "question")
        {
            p.push_str(&format!("  your last verdict: {}\n", last.line(&steps)));
        }
    }
    Ok(p)
}

/// Part 3: how the owner decides: the owner's own final words in this plan and the project's remembered decisions.
pub fn ways(db: &Db, plan_id: i64) -> Res<String> {
    let mut p = String::new();
    for f in db::facts(db, plan_id)? {
        if super::blockers::owner_said(&f) {
            p.push_str(&format!("FINAL, the owner's own words: {}\n", f.text));
        }
    }
    let project = db::plan_project(db, plan_id)?;
    let remembered = db::decision_lines(&db::decisions_of_project(db, &project)?);
    if !remembered.trim().is_empty() {
        p.push_str(&format!(
            "The owner's remembered decisions:\n{remembered}\n"
        ));
    }
    let learned = super::ways::lines(db, &project)?;
    if !learned.is_empty() {
        p.push_str(
            "How the owner decided the same thing in this project's plans (learned from their answers; a kept one is \
             in their memory: pass it through without asking):\n",
        );
        p.push_str(&learned);
    }
    Ok(p)
}

/// The most characters of the owner's memory in a new session's record.
const MEMORY_CHARS: usize = 3000;
/// The most characters of one memory entry's text.
const MEMORY_ENTRY: usize = 400;
/// The memory entries read with each question.
const MEMORY_HITS: usize = 5;

fn part_words(e: &crate::memory::Entry) -> &'static str {
    match e.part() {
        "me" => "About me",
        "tools" => "Tools and models",
        _ => "This project",
    }
}

fn memory_line(e: &crate::memory::Entry) -> String {
    let body: String = e.body.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = if body.chars().count() > MEMORY_ENTRY {
        format!("{}…", body.chars().take(MEMORY_ENTRY).collect::<String>())
    } else {
        body
    };
    let head = format!("- [{}, {}] {}", part_words(e), e.kind, e.title);
    if body.is_empty() {
        head
    } else {
        format!("{head}: {body}")
    }
}

/// The owner's memory as the judge reads it (step 51): About me, Tools and models and This project, rules and style
/// first, then what bears most on the plan, within `MEMORY_CHARS`. Suggestions, never rules.
pub fn memory_part(db: &Db, plan_id: i64) -> Res<String> {
    let project = db::plan_project(db, plan_id)?;
    let plan = db::plan_get(db, plan_id)?;
    let mut all = crate::memory::list(db, Some(&project), false).unwrap_or_default();
    all.retain(|e| e.kind != "skill");
    let mut query = plan.brief.goal.clone();
    for s in db::steps(db, plan_id)? {
        query.push(' ');
        query.push_str(&s.title);
    }
    let mut order: Vec<&crate::memory::Entry> = all
        .iter()
        .filter(|e| e.kind == "rule" || e.kind == "style")
        .collect();
    for (e, _) in crate::memory::rank(&all, &query) {
        if !order.iter().any(|o| o.id == e.id) {
            order.push(e);
        }
    }
    for e in &all {
        if !order.iter().any(|o| o.id == e.id) {
            order.push(e);
        }
    }
    let mut p = String::new();
    let mut left = 0;
    for e in order {
        let l = memory_line(e);
        if p.chars().count() + l.chars().count() + 1 > MEMORY_CHARS {
            left += 1;
            continue;
        }
        p.push_str(&l);
        p.push('\n');
    }
    if left > 0 {
        p.push_str(&format!(
            "({left} more entries; the memory_search tool finds them)\n"
        ));
    }
    Ok(p)
}

/// The owner's memory entries that bear on one question (read with each question, so a resumed session gets them too).
pub fn memory_hits(db: &Db, plan_id: i64, text: &str) -> Res<String> {
    let project = db::plan_project(db, plan_id)?;
    let hits = crate::memory::search(db, Some(&project), text, MEMORY_HITS).unwrap_or_default();
    Ok(hits
        .iter()
        .filter(|e| e.kind != "skill")
        .map(|e| format!("{}\n", memory_line(e)))
        .collect())
}

/// Whether a knowledge note's model name (a trailing `*` matches any ending) names this model.
fn names_model(note: &str, model: &str) -> bool {
    let (note, model) = (note.to_lowercase(), model.to_lowercase());
    if model.is_empty() || note.is_empty() {
        return false;
    }
    let short = model.rsplit('/').next().unwrap_or(&model);
    match note.strip_suffix('*') {
        Some(prefix) => model.starts_with(prefix) || short.starts_with(prefix),
        None => model == note || short == note,
    }
}

/// Jagnar's knowledge for the job (step 51): what the knowledge release says should and should not be done with the
/// models this plan uses (its steps' models and the judge's own). Suggestions, never rules. Empty without a release.
pub fn knowledge_part(db: &Db, plan_id: i64, judge_model: &str) -> Res<String> {
    let Some(pack) = crate::knowledge_pack::kept(db) else {
        return Ok(String::new());
    };
    knowledge_for(db, plan_id, judge_model, &pack)
}

/// `knowledge_part` with the release given.
pub fn knowledge_for(
    db: &Db,
    plan_id: i64,
    judge_model: &str,
    pack: &crate::knowledge_pack::Pack,
) -> Res<String> {
    let mut models: Vec<String> = db::steps(db, plan_id)?
        .into_iter()
        .map(|s| s.model)
        .filter(|m| !m.trim().is_empty())
        .collect();
    models.push(judge_model.to_string());
    let items = pack
        .parts
        .get("modelNotes")
        .and_then(|p| p["items"].as_array().cloned())
        .unwrap_or_default();
    let mut p = String::new();
    for it in &items {
        let name = text(it, "model");
        if !models.iter().any(|m| names_model(&name, m)) {
            continue;
        }
        let mut l = format!("- model {name}:");
        for (k, words) in [
            ("good", "good at"),
            ("problems", "watch for"),
            ("tools", "tool calls"),
        ] {
            let v = text(it, k);
            if !v.is_empty() {
                l.push_str(&format!(" {words}: {v};"));
            }
        }
        p.push_str(l.trim_end_matches(';'));
        p.push('\n');
    }
    Ok(p)
}

/// The owner's settled answer in the judge's log (step 50), kept with the question and the answer apart so the judge
/// can learn how the owner decides (step 51).
pub fn owner_word(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    step_id: Option<i64>,
    need: &str,
    word: &str,
) -> Res<i64> {
    add(
        db,
        plan_id,
        run_id,
        step_id,
        "owner",
        &format!("the owner settled \"{need}\": {word}"),
        "",
        &json!({"need": need, "word": word}),
        "",
        0.0,
    )
}

/// A question's log data: the verdict in a line and in its parts (the report's "Decided by the judge", step 52), what
/// it rests on and where from (step 51), and the question in the owner's words.
fn entry_data(verdict: &Verdict, kind: &str, about: &str, evidence: &str, fresh: bool) -> Value {
    let mut d = json!({"verdict_line": verdict.line(), "evidence": evidence, "fresh": fresh,
                       "from": rests_from(verdict.rests_on()), "asked": kind, "about": about});
    if let Verdict::Decided {
        answer,
        why,
        rests_on,
    } = verdict
    {
        d["answer"] = json!(answer);
        d["why"] = json!(why);
        d["rests_on"] = json!(rests_on);
    }
    d
}

/// Questions whose "decided" is not a question settled for the owner: the step's and the plan's verdicts (the report
/// has them as the steps and the judge's last verdict), the judge's own reading for learning, and its answers to the
/// owner's questions back (the owner still picks).
const NOT_SETTLED_ALONE: &[&str] = &[
    "step_verdict",
    "plan_end",
    "learn",
    "consultation",
    "owner_chat",
    "same_cause",
];

/// A question the plan's judge settled alone (step 52): shown in the report and the run screen, and the owner may
/// overturn it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Judged {
    /// The judge's log entry (what an overturn names).
    pub entry: i64,
    pub at: i64,
    /// The step's number ("" for the plan).
    pub step: String,
    /// The question's kind (`agent_question`, `reply`, `grant_program`, ...).
    pub kind: String,
    /// The question, in the owner's words.
    pub about: String,
    pub answer: String,
    pub why: String,
    pub rests_on: String,
    /// Where what it rests on comes from: evidence, memory, knowledge, plan, owner ("" when it names nothing).
    pub from: String,
    pub by: String,
    /// The owner's own word that overturned it ("" while it stands).
    pub overturned: String,
}

/// What a question is about, for an entry written before `about` was kept: the agent's question when the evidence
/// starts with it, else the question's own words.
fn about_of(e: &Entry, question: &str) -> String {
    let about = text(&e.data, "about");
    if !about.is_empty() {
        return about;
    }
    let ev = e.data["evidence"].as_str().unwrap_or("");
    let first = ev.lines().next().unwrap_or("");
    let q = first
        .strip_prefix("The question: ")
        .or_else(|| first.strip_prefix("The command part: "))
        .unwrap_or(question);
    q.chars().take(300).collect()
}

/// Every question the plan's judge settled alone, oldest first; with `run_id`, only that run's. Each carries the
/// owner's overturn when there is one (the newest wins).
pub fn judged(db: &Db, plan_id: i64, run_id: Option<&str>) -> Res<Vec<Judged>> {
    let entries = log(db, plan_id)?;
    let steps = db::steps(db, plan_id)?;
    let mut out = Vec::new();
    for e in &entries {
        if e.kind != "question" || e.verdict != "decided" {
            continue;
        }
        if run_id.is_some() && e.run_id.as_deref() != run_id {
            continue;
        }
        let (kind, question) = match e.data["asked"].as_str() {
            Some(k) => (
                k.to_string(),
                e.text
                    .strip_prefix(&format!("{k}: "))
                    .unwrap_or(&e.text)
                    .to_string(),
            ),
            None => e
                .text
                .split_once(": ")
                .map(|(k, q)| (k.to_string(), q.to_string()))
                .unwrap_or_default(),
        };
        if NOT_SETTLED_ALONE.contains(&kind.as_str()) {
            continue;
        }
        let answer = match e.data["answer"].as_str() {
            Some(a) => a.to_string(),
            None => e.data["verdict_line"]
                .as_str()
                .unwrap_or("")
                .trim_start_matches("decided: ")
                .to_string(),
        };
        let overturned = entries
            .iter()
            .rev()
            .find(|o| {
                (o.kind == "owner" || o.data["chat"] == true)
                    && o.data["overturns"].as_i64() == Some(e.id)
            })
            .map(|o| text(&o.data, "word"))
            .unwrap_or_default();
        out.push(Judged {
            entry: e.id,
            at: e.at,
            step: e
                .step_id
                .and_then(|id| steps.iter().find(|s| s.id == id))
                .map(|s| s.number.clone())
                .unwrap_or_default(),
            about: about_of(e, &question),
            kind,
            answer,
            why: text(&e.data, "why"),
            rests_on: text(&e.data, "rests_on"),
            from: text(&e.data, "from"),
            by: e.by.clone(),
            overturned,
        });
    }
    Ok(out)
}

/// The timeline line of an owner's overturn.
pub const OVERTURN_EVENT: &str = "judge_overturned";

/// What an overturn did.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overturned {
    /// The instruction the step's session gets.
    pub instruction: String,
    /// The step was at work and its session was told at once (else its next session reads it from the judge's log
    /// and the step's facts).
    pub told: bool,
}

/// The owner overturns a question the judge settled alone (step 52): the owner's own word becomes the final word in
/// the judge's log (read with its next question, and learned from as the owner's way, step 51), a fact of the step,
/// and a timeline line; a step at work hears it at once through the run's controls.
pub fn overturn(
    db: &Db,
    plan_id: i64,
    entry: i64,
    word: &str,
    controls: Option<&crate::plan::turn::Controls>,
) -> Result<Overturned, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let word = word.trim();
    if word.is_empty() {
        return Err("Say what the answer should be instead.".into());
    }
    let j = judged(db, plan_id, None)
        .map_err(e)?
        .into_iter()
        .find(|j| j.entry == entry)
        .ok_or_else(|| format!("The judge settled no question {entry} in this plan."))?;
    let at = log(db, plan_id)
        .map_err(e)?
        .into_iter()
        .find(|x| x.id == entry)
        .ok_or_else(|| format!("No judge entry {entry}."))?;
    let step = match at.step_id {
        Some(id) => Some(db::step_get(db, id).map_err(e)?),
        None => None,
    };
    add(
        db,
        plan_id,
        at.run_id.as_deref(),
        at.step_id,
        "owner",
        &format!(
            "the owner overturned your answer #{entry} to \"{}\" ({}): {word}",
            j.about, j.answer
        ),
        "",
        &json!({"need": j.about, "word": word, "overturns": entry}),
        "",
        0.0,
    )
    .map_err(e)?;
    let instruction = format!(
        "The owner overturned the plan's judge's answer to \"{}\" (it was: {}). The owner's final word: {word}. \
         Follow it from here; when work you already did went by the judge's answer, change it to fit.",
        j.about, j.answer
    );
    let mut told = false;
    if let Some(s) = &step {
        db::fact_add(
            db,
            plan_id,
            Some(s.id),
            "promise",
            &format!("The owner's answer: {}: {word}", j.about),
            &s.number,
        )
        .map_err(e)?;
        if s.status == db::Status::Working
            && let Some(c) = controls
        {
            c.tell_agent(&format!(
                "(Jagnar: {instruction} If you are not working on step {}, ignore this.)",
                s.number
            ));
            told = true;
        }
    }
    db::timeline_add(
        db,
        plan_id,
        at.run_id.as_deref(),
        at.step_id,
        "owner",
        OVERTURN_EVENT,
        &format!(
            "{}the owner overturned the judge's answer to \"{}\": {word}",
            step.as_ref()
                .map(|s| format!("step {}: ", s.number))
                .unwrap_or_default(),
            j.about
        ),
        &json!({"entry": entry, "instruction": instruction, "told": told}),
    )
    .map_err(e)?;
    Ok(Overturned { instruction, told })
}

/// The fact kind of the owner's words the judge passes on to the plan's other steps (step 52a): every step's case reads
/// it as the owner's final word for the whole plan.
pub const OWNER_FACT: &str = "owner";
/// The timeline line when the judge passes the owner's chat words on to the plan's other steps.
pub const PASSED_ON_EVENT: &str = "judge_passed_on";
/// The timeline line when the judge read the owner's chat words (or could not).
pub const CHAT_READ_EVENT: &str = "judge_read_chat";

/// The judge's question about the owner's words in the run chat (step 52a).
pub const CHAT_QUESTION: &str = "The owner said this in the run chat while the plan ran; the steps at work are listed \
below, with whether their agent already has the words. It is the owner's own word, final. Answer \"decided\" with: \
\"answer\" (what it means for the plan, in a line), \"overturns\" (the ids of your earlier answers below that it goes \
against, else []), and \"pass_on\" (what the plan's other steps must follow from now on, in the owner's sense and as \
one clear line; \"\" when it only concerns a step at work), \"tell\" (a list of {\"step\": the number of a step at \
work below, \"words\": what its agent must hear, in the owner's sense, as one clear instruction}, for words about a \
step at work whose agent has not got them, whether the owner names the step or plainly means it from what it does; \
[] when none), \"which\" (when the words are for a step at work but you cannot tell which one: one short question \
asking the owner which step; else \"\"), and \"plan_change\" (true when the words ask to change the plan itself: add, \
change, split or drop a step, or change the brief; or when they answer a plan change card that waits, listed below; \
else false). A plan change is not made by you or by the step at work: the plan agent shows the owner its card and it \
takes effect only on the owner's confirm, so \"pass_on\" never says the plan has it. Never guess: when the words are \
unclear, take only what is clear, and ask the owner when one of your later questions needs more.";

/// What the judge did with the owner's chat words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatTaken {
    /// The judge's answers the words overturned (log entries).
    pub overturned: Vec<i64>,
    /// What the plan's other steps follow from now on ("" when nothing).
    pub pass_on: String,
    /// The words ask a plan change or answer a waiting card: they go to the plan agent (`change::say`).
    pub plan_change: bool,
    /// PLAN-JUDGE-CHAT step 2: the owner's words for steps at work, as the judge put them: (step number, words).
    pub tell: Vec<(String, String)>,
    /// The judge's question to the owner when it cannot tell which step at work the words are for ("" when none).
    pub which: String,
    pub cost: f64,
}

/// PLAN-JUDGE-CHAT step 2: a step at work when the judge reads the owner's words, and the controls that reach its
/// live session (with lanes, the lane running it).
pub struct AtWork<'a> {
    pub step: Step,
    pub lane: Option<usize>,
    pub controls: &'a crate::plan::turn::Controls,
}

/// The timeline line when the judge passed the owner's words to a step at work ("Told step N: ...").
pub const TOLD_STEP_EVENT: &str = "judge_told_step";
/// The timeline line with the told step's next reply, in short ("Step N: ...").
pub const STEP_DID_EVENT: &str = "judge_step_did";
/// The timeline line when the judge asks the owner which step their words are for.
pub const ASKS_WHICH_EVENT: &str = "judge_asks_which_step";
/// How long the told step's reply line may be.
const DID_CHARS: usize = 200;

/// Step 52a: the owner's words in the run chat reach the plan's judge. Each is the owner's final word in the judge's
/// log at once (read with its next question, and learned from as the owner's way). `had`: the agent of `step`, at work,
/// already has the words (a turn took them, or the step's own verdict reads them).
pub fn chat_record(
    j: &Judge,
    run_id: Option<&str>,
    step: &Step,
    words: &[String],
    had: bool,
) -> Res<()> {
    let need = format!(
        "what the owner said in the run chat during step {}",
        step.number
    );
    for w in words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        add(
            j.db,
            j.plan_id,
            run_id,
            Some(step.id),
            "owner",
            &format!(
                "the owner said in the run chat during step {}: {w}",
                step.number
            ),
            "",
            &json!({"need": need, "word": w, "chat": true, "had": had}),
            "",
            0.0,
        )?;
    }
    Ok(())
}

/// Step 52b: the owner's chat words the judge has not read yet (after the last `chat_read_upto` mark), oldest first.
/// Words left unread by a stop or pause are read with the next turn's.
pub fn chat_unread(db: &Db, plan_id: i64) -> Res<Vec<Entry>> {
    let all = log(db, plan_id)?;
    let upto = all
        .iter()
        .filter_map(|e| e.data["chat_read_upto"].as_i64())
        .max()
        .unwrap_or(0);
    Ok(all
        .into_iter()
        .filter(|e| e.id > upto && e.kind == "owner" && e.data["chat"] == true)
        .collect())
}

/// The judge's question about unread chat words: what it reads and its earlier answers they may overturn.
#[derive(Clone, Debug, Default)]
pub struct ChatAsk {
    /// The last owner entry this question reads.
    pub upto: i64,
    /// The owner's words, one a line.
    pub said: String,
    pub evidence: String,
    standing: Vec<Judged>,
    /// The steps whose agent already has the words (a word recorded with the step at work, taken by it).
    had: Vec<i64>,
}

pub fn chat_ask(db: &Db, plan_id: i64, unread: &[Entry], at_work: &[AtWork]) -> Res<ChatAsk> {
    let steps = db::steps(db, plan_id)?;
    let said = unread
        .iter()
        .filter_map(|e| e.data["word"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let standing: Vec<Judged> = judged(db, plan_id, None)?
        .into_iter()
        .filter(|d| d.overturned.is_empty())
        .collect();
    let mut evidence = String::from("The owner's words:\n");
    for e in unread {
        let step = e
            .step_id
            .and_then(|id| steps.iter().find(|s| s.id == id))
            .map(|s| format!("step {} was at work", s.number))
            .unwrap_or_else(|| "no step at work".into());
        evidence.push_str(&format!(
            "({step}) {}\n",
            e.data["word"].as_str().unwrap_or(&e.text)
        ));
    }
    let had: Vec<i64> = unread
        .iter()
        .filter(|e| e.data["had"] == true)
        .filter_map(|e| e.step_id)
        .collect();
    evidence.push_str(
        "\nSteps at work now (a step's agent hears what you \"tell\" it at its next turn):\n",
    );
    if at_work.is_empty() {
        evidence.push_str("none (no step is at work: tell no step)\n");
    }
    for a in at_work {
        let lane = a.lane.map(|n| format!(" (lane {n})")).unwrap_or_default();
        let has = if had.contains(&a.step.id) {
            "its agent already has the words of this step above"
        } else {
            "its agent has not got these words"
        };
        evidence.push_str(&format!(
            "step {}{lane}: {}; {has}\n",
            a.step.number, a.step.title
        ));
    }
    evidence.push_str("\nYour earlier answers that stand (id, step, question: answer):\n");
    if standing.is_empty() {
        evidence.push_str("none\n");
    }
    for d in &standing {
        evidence.push_str(&format!(
            "#{} step {}: \"{}\": {}\n",
            d.entry,
            if d.step.is_empty() { "-" } else { &d.step },
            d.about,
            d.answer
        ));
    }
    evidence.push_str("\nPlan change cards waiting for the owner's confirm:\n");
    let cards = super::change::pending(db, plan_id)?;
    if cards.is_empty() {
        evidence.push_str("none\n");
    }
    for c in &cards {
        evidence.push_str(&format!(
            "change {}: {}\n",
            c.id,
            c.card.replace('\n', "; ")
        ));
    }
    Ok(ChatAsk {
        upto: unread.iter().map(|e| e.id).max().unwrap_or(0),
        said,
        evidence,
        standing,
        had,
    })
}

/// Applies the judge's answer to the chat words: earlier answers of its own they go against are overturned (shown in
/// "Decided by the judge"), and what the plan's other steps must follow becomes a fact every step's case reads. The
/// words are marked read either way (an answer other than "decided" takes nothing from them).
pub fn chat_apply(
    j: &Judge,
    run_id: Option<&str>,
    step: &Step,
    ask: &ChatAsk,
    a: &Asked,
) -> Res<ChatTaken> {
    let said = &ask.said;
    let mut taken = ChatTaken {
        cost: a.cost,
        ..Default::default()
    };
    let decided = matches!(a.verdict, Verdict::Decided { .. });
    let ids: Vec<i64> = if decided {
        a.raw["overturns"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|x| {
                        x.as_i64().or_else(|| {
                            x.as_str()
                                .and_then(|s| s.trim_start_matches('#').parse().ok())
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for d in ask.standing.iter().filter(|d| ids.contains(&d.entry)) {
        let at = log(j.db, j.plan_id)?.into_iter().find(|x| x.id == d.entry);
        let (run, step_id) = at.map(|x| (x.run_id, x.step_id)).unwrap_or((None, None));
        add(
            j.db,
            j.plan_id,
            run.as_deref(),
            step_id,
            "event",
            &format!(
                "the owner's chat words overturn your answer #{} to \"{}\" ({}): {said}",
                d.entry, d.about, d.answer
            ),
            "",
            &json!({"word": said, "overturns": d.entry, "chat": true}),
            "",
            0.0,
        )?;
        db::timeline_add(
            j.db,
            j.plan_id,
            run_id,
            Some(step.id),
            "judge",
            OVERTURN_EVENT,
            &format!(
                "the owner's words in the run chat overturn the judge's answer to \"{}\": {said}",
                d.about
            ),
            &json!({"entry": d.entry, "chat": true, "told": true}),
        )?;
        taken.overturned.push(d.entry);
    }
    let pass_on = if decided {
        text(&a.raw, "pass_on")
    } else {
        String::new()
    };
    if !pass_on.is_empty() {
        db::fact_add(j.db, j.plan_id, None, OWNER_FACT, &pass_on, "")?;
        db::timeline_add(
            j.db,
            j.plan_id,
            run_id,
            Some(step.id),
            "judge",
            PASSED_ON_EVENT,
            &format!("{}{pass_on}", super::change::SAVED_LEAD),
            &json!({"pass_on": pass_on, "said": said}),
        )?;
        taken.pass_on = pass_on;
    }
    taken.plan_change = decided && a.raw["plan_change"].as_bool() == Some(true);
    if decided {
        taken.tell = a.raw["tell"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|t| {
                        let n = match &t["step"] {
                            Value::String(s) => s.clone(),
                            Value::Number(n) => n.to_string(),
                            _ => return None,
                        };
                        let words = text(t, "words");
                        (!n.trim().is_empty() && !words.is_empty())
                            .then(|| (n.trim().to_string(), words))
                    })
                    .collect()
            })
            .unwrap_or_default();
        taken.which = text(&a.raw, "which");
    }
    add(
        j.db,
        j.plan_id,
        run_id,
        Some(step.id),
        "event",
        "the judge read the owner's chat words",
        "",
        &json!({"chat_read_upto": ask.upto}),
        "",
        0.0,
    )?;
    Ok(taken)
}

/// PLAN-JUDGE-CHAT step 2: the judge passes the owner's words to the steps at work they are about. Each step's live
/// session hears them through its controls at its next turn, and the step goes on (it is not stopped); the timeline
/// and the judge's log get "Told step N: <words>". Words the step's agent already has are not sent again, and a step
/// not at work is told nothing. When the judge cannot tell which step is meant, its question to the owner is a
/// timeline line, and the owner's next words are read with it. Answers the steps told.
pub fn tell_steps(
    j: &Judge,
    run_id: Option<&str>,
    step: &Step,
    ask: &ChatAsk,
    taken: &ChatTaken,
    at_work: &[AtWork],
) -> Res<Vec<String>> {
    let told = tell_at_work(
        j.db,
        j.plan_id,
        run_id,
        &ask.said,
        &ask.had,
        &taken.tell,
        at_work,
    )?;
    if !taken.which.is_empty() {
        db::timeline_add(
            j.db,
            j.plan_id,
            run_id,
            Some(step.id),
            "judge",
            ASKS_WHICH_EVENT,
            &format!("The judge asks: {}", taken.which),
            &json!({"which": taken.which, "said": ask.said}),
        )?;
        add(
            j.db,
            j.plan_id,
            run_id,
            Some(step.id),
            "event",
            &format!(
                "you asked the owner which step their words are for: {}",
                taken.which
            ),
            "",
            &json!({"which": taken.which}),
            "",
            0.0,
        )?;
    }
    Ok(told)
}

/// PLAN-JUDGE-CHAT steps 2 and 5: the owner's words for steps at work, as the judge put them (`tells`: step number,
/// words), sent to each step's live session through its controls (heard at its next turn; the step is not stopped),
/// with a "Told step N: <words>" line in the timeline and the judge's log. A step not at work, or whose agent already
/// has the words (`had`: step ids), is told nothing. `said`: the owner's own words. Answers the step numbers told.
pub fn tell_at_work(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    said: &str,
    had: &[i64],
    tells: &[(String, String)],
    at_work: &[AtWork],
) -> Res<Vec<String>> {
    // "3" or "step 3".
    let bare = |n: &str| {
        let n = n.trim();
        n.get(..4)
            .filter(|p| p.eq_ignore_ascii_case("step"))
            .map_or(n, |_| n[4..].trim())
            .to_string()
    };
    let mut told: Vec<String> = Vec::new();
    for (number, words) in tells {
        let number = bare(number);
        let Some(a) = at_work
            .iter()
            .find(|a| a.step.number.eq_ignore_ascii_case(&number))
        else {
            continue;
        };
        if had.contains(&a.step.id) || told.contains(&a.step.number) {
            continue;
        }
        let n = &a.step.number;
        // Sent before the lines are written, so a turn that ends right after taking the words finds its line.
        a.controls.tell_agent(&format!(
            "(Jagnar: the owner's words for step {n}, passed on by the plan's judge while you work (the owner's own \
             word: act on it from here without stopping the step, and change work you already did that goes against \
             it): {words} If you are not working on step {n}, ignore this.)"
        ));
        db::timeline_add(
            db,
            plan_id,
            run_id,
            Some(a.step.id),
            "judge",
            TOLD_STEP_EVENT,
            &format!("Told step {n}: {words}"),
            &json!({"words": words, "lane": a.lane, "said": said}),
        )?;
        add(
            db,
            plan_id,
            run_id,
            Some(a.step.id),
            "event",
            &format!("you told step {n}'s agent the owner's words while it worked: {words}"),
            "",
            &json!({"told_step": a.step.id, "words": words}),
            "",
            0.0,
        )?;
        told.push(n.clone());
    }
    Ok(told)
}

/// PLAN-JUDGE-CHAT step 2: a step's turn ended. When the judge told it the owner's words since its last reply line, the
/// agent's reply, in short, is the next line ("Step N: <what it did>"), once. Answers whether a line was written.
/// The caller asks only once the words were taken (none waiting in the step's controls).
pub fn told_reply(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    step: &Step,
    reply: &str,
) -> Res<bool> {
    let last: Option<String> = db
        .conn()
        .query_row(
            "SELECT event FROM v2_timeline WHERE plan_id = ?1 AND step_id = ?2 AND event IN (?3, ?4)
             ORDER BY id DESC LIMIT 1",
            params![plan_id, step.id, TOLD_STEP_EVENT, STEP_DID_EVENT],
            |r| r.get(0),
        )
        .optional()?;
    if last.as_deref() != Some(TOLD_STEP_EVENT) {
        return Ok(false);
    }
    // The first line that says something: a reply can open with a bare status left from its last turn ("Handed
    // over", live proof 2026-12-30), so a line of three words or more comes first.
    let lines: Vec<&str> = reply
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let first = lines
        .iter()
        .find(|l| l.split_whitespace().count() >= 3)
        .or(lines.first())
        .copied()
        .unwrap_or("(its reply had no words)");
    let did = cut_line(first, DID_CHARS);
    db::timeline_add(
        db,
        plan_id,
        run_id,
        Some(step.id),
        "judge",
        STEP_DID_EVENT,
        &format!("Step {}: {did}", step.number),
        &json!({"reply": checks_tail(reply)}),
    )?;
    add(
        db,
        plan_id,
        run_id,
        Some(step.id),
        "event",
        &format!(
            "step {}'s agent answered the owner's words you passed on: {did}",
            step.number
        ),
        "",
        &json!({"told_reply": step.id}),
        "",
        0.0,
    )?;
    Ok(true)
}

/// The end of a reply kept with its line (the whole reply is in the step's session).
fn checks_tail(reply: &str) -> String {
    super::checks::tail(reply, 2000)
}

/// The last owner entry of the plan's judge log already learned from (step 51).
pub fn learned_upto(db: &Db, plan_id: i64) -> Res<i64> {
    Ok(db
        .conn()
        .query_row(
            "SELECT learned_upto FROM v2_judge WHERE plan_id = ?1",
            [plan_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub fn set_learned_upto(db: &Db, plan_id: i64, upto: i64) -> Res<()> {
    db.conn().execute(
        "INSERT INTO v2_judge (plan_id, learned_upto, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(plan_id) DO UPDATE SET learned_upto = ?2, updated_at = ?3",
        params![plan_id, upto, now()],
    )?;
    Ok(())
}

// -------------------------------------------------------------------------------------------------------------------
// Asking the judge.
// -------------------------------------------------------------------------------------------------------------------

/// The judge of one plan, as a run uses it.
pub struct Judge<'a> {
    pub db: &'a Db,
    pub env: &'a dyn RunEnv,
    pub setup: &'a TurnSetup,
    pub plan_id: i64,
    /// The judge's model (the owner's choice, else the best available).
    pub model: String,
    pub root: PathBuf,
    /// The plain-text copy of the whole log, which the judge reads for anything older than its newest entries.
    pub log_file: Option<PathBuf>,
}

/// A verdict and what it cost.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub verdict: Verdict,
    /// The model that answered.
    pub by: String,
    pub cost: f64,
    /// The log entry of this question.
    pub entry: i64,
    /// What the judge says is still open (its answer's `still_open`, asked for at the plan's end).
    pub still_open: Vec<String>,
    /// The whole JSON answer, for a question that asks for more than the verdict (the learning of step 51).
    pub raw: Value,
}

impl Judge<'_> {
    /// Asks the judge. `kind` names the question ("step_done", "blocked", "reply", ...); `evidence` is what the runner
    /// ran and saw. Err when no judge answered: the caller falls back to the per-question judges.
    pub fn ask(
        &self,
        run_id: Option<&str>,
        step: Option<&Step>,
        kind: &str,
        question: &str,
        evidence: &str,
    ) -> Result<Asked, String> {
        self.ask_about(run_id, step, kind, question, evidence, "")
    }

    /// As `ask`, with `about`: the question in the owner's words (what an agent asked, which command may run, which
    /// reply was read), shown in the report's "Decided by the judge" (step 52).
    pub fn ask_about(
        &self,
        run_id: Option<&str>,
        step: Option<&Step>,
        kind: &str,
        question: &str,
        evidence: &str,
        about: &str,
    ) -> Result<Asked, String> {
        let e = |x: rusqlite::Error| x.to_string();
        let mut rec = record(self.db, self.plan_id).map_err(e)?;
        if !rec.session_id.is_empty() && !rec.model.is_empty() && rec.model != self.model {
            note(
                self.db,
                self.plan_id,
                run_id,
                None,
                "model_switch",
                &format!(
                    "the judge's model changed from {} to {}",
                    rec.model, self.model
                ),
            )
            .map_err(e)?;
            rec.session_id.clear();
        }
        // dirova 2026-12-17: the judge lives as long as the plan, so its session only grows; resumed at 154k tokens,
        // every question re-read all of it. Past the limit a new session starts from the record (the whole log, index
        // and notes stay in their files; the old session's transcript is kept as it is).
        // Idle past the prompt cache's life, a resume writes the whole context to the cache again: a new session
        // reading the record costs less.
        if !rec.session_id.is_empty() {
            let lines = self.env.session_lines(&rec.session_id);
            let size = crate::plan::guidance::context_size(&lines);
            let idle = last_at_ms(&lines).map(|at| self.env.now_ms() - at);
            let why = if size > SESSION_LIMIT {
                Some(format!(
                    "the judge's session reached {}k tokens (limit {}k)",
                    size / 1000,
                    SESSION_LIMIT / 1000
                ))
            } else if size > 0 && idle.is_some_and(|ms| ms > IDLE_LIMIT_MS) {
                Some(format!(
                    "the judge's session was idle {} minutes (its cache has gone cold)",
                    idle.unwrap_or(0) / 60_000
                ))
            } else {
                None
            };
            if let Some(why) = why {
                note(
                    self.db,
                    self.plan_id,
                    run_id,
                    None,
                    "session",
                    &format!("{why}; a new one reads the record"),
                )
                .map_err(e)?;
                rec.session_id.clear();
            }
        }
        rec.model = self.model.clone();
        let mut last_err = String::new();
        for _ in 0..2 {
            let fresh = rec.session_id.is_empty();
            if fresh {
                rec.cases.clear();
                rec.session_cost = 0.0;
                rec.session_use.clear();
                rec.told_upto = 0;
            }
            let prompt = self
                .prompt(&mut rec, step, kind, question, evidence)
                .map_err(e)?;
            match self.turn(&rec, &prompt) {
                Ok((sid, text, total, used)) => {
                    let cost = if total >= rec.session_cost {
                        total - rec.session_cost
                    } else {
                        total
                    };
                    super::audit::meter(
                        super::audit::JUDGE,
                        use_delta(&used, &use_of(&rec.session_use)),
                        cost,
                        &sid,
                    );
                    rec.session_id = sid;
                    rec.session_cost = total;
                    rec.session_use = use_json(&used);
                    let Some(verdict) = parse_verdict(&text) else {
                        last_err = format!("the judge's answer could not be read: {}", text.trim());
                        if !fresh {
                            // The same judge in a new session built from its record and everything logged since.
                            note(
                                self.db,
                                self.plan_id,
                                run_id,
                                None,
                                "session",
                                &format!("{last_err}; a new session reads the record"),
                            )
                            .map_err(e)?;
                            rec.session_id.clear();
                            continue;
                        }
                        save(self.db, &rec).map_err(e)?;
                        return Err(last_err);
                    };
                    let entry = add(
                        self.db,
                        self.plan_id,
                        run_id,
                        step.map(|s| s.id),
                        "question",
                        &format!("{kind}: {question}"),
                        verdict.kind(),
                        &entry_data(&verdict, kind, about, evidence, fresh),
                        &self.model,
                        cost,
                    )
                    .map_err(e)?;
                    rec.told_upto = entry;
                    save(self.db, &rec).map_err(e)?;
                    self.write_log_file();
                    return Ok(Asked {
                        verdict,
                        by: self.model.clone(),
                        cost,
                        entry,
                        still_open: still_open_in(&text),
                        raw: crate::plan::js::json_in(&text).unwrap_or(Value::Null),
                    });
                }
                Err(err) if !fresh => {
                    // The session could not be resumed: a new one is built from the record.
                    note(
                        self.db,
                        self.plan_id,
                        run_id,
                        None,
                        "session",
                        &format!("the judge's session could not be resumed ({err}); a new one reads the record"),
                    )
                    .map_err(e)?;
                    rec.session_id.clear();
                    last_err = err;
                }
                Err(err) => {
                    last_err = err;
                    break;
                }
            }
        }
        save(self.db, &rec).map_err(e)?;
        Err(format!("no judge answered: {last_err}"))
    }

    /// The question as this session needs it: a new session first reads its role and the record (parts 1 and 3 in
    /// full, the newest log entries, where the rest is); a resumed one what happened since its last answer. A step's
    /// case comes once per session, the first time the step is asked about.
    fn prompt(
        &self,
        rec: &mut Record,
        step: Option<&Step>,
        kind: &str,
        question: &str,
        evidence: &str,
    ) -> Res<String> {
        let steps = db::steps(self.db, self.plan_id)?;
        let entries = log(self.db, self.plan_id)?;
        rec.understanding = understanding(self.db, self.plan_id)?;
        rec.ways = ways(self.db, self.plan_id)?;
        let mut p = String::new();
        if rec.session_id.is_empty() {
            p.push_str(ROLE);
            if on_free(self.setup, &self.model) {
                p.push('\n');
                p.push_str(FREE_NOTE);
            }
            p.push_str("\n\nYOUR RECORD (you may be a new session of the same judge: this is everything so far)\n\n");
            p.push_str(&understanding_and_ways(
                &understanding_short(self.db, self.plan_id)?,
                &rec.ways,
            ));
            let memory = memory_part(self.db, self.plan_id)?;
            if !memory.is_empty() {
                p.push_str(
                    "\nThe owner's memory (suggestions, never rules; the plan beats them; cite an entry you use as \
                     \"memory: <title>\"):\n",
                );
                p.push_str(&memory);
            }
            let known = knowledge_part(self.db, self.plan_id, &self.model)?;
            if !known.is_empty() {
                p.push_str(
                    "\nJagnar's knowledge for this plan's models (suggestions, never rules; cite a note you use as \
                     \"knowledge: <the note>\"):\n",
                );
                p.push_str(&known);
            }
            // A restart reads the judge's index (rewritten at each answer) and only the log since it was written.
            p.push_str("\nYOUR INDEX, rewritten at each of your answers:\n\n");
            p.push_str(&decisions_and_cases(
                self.db,
                self.plan_id,
                RECORD_LINE_CHARS,
            )?);
            let since: Vec<&Entry> = entries.iter().filter(|x| x.id > rec.index_upto).collect();
            let skip = since.len().saturating_sub(LOG_TAIL);
            p.push_str(&format!(
                "\nYour log since the index was written (after #{}):\n",
                rec.index_upto
            ));
            if since.is_empty() {
                p.push_str(if entries.is_empty() {
                    "(empty: this is the plan's first question)\n"
                } else {
                    "(nothing: the index is up to date)\n"
                });
            }
            if skip > 0 {
                p.push_str(&format!("({skip} older entries left out)\n"));
            }
            for x in since.iter().skip(skip) {
                p.push_str(&format!(
                    "{}\n",
                    cut_line(&x.line(&steps), RECORD_LINE_CHARS)
                ));
            }
            if let Some(f) = &self.log_file {
                p.push_str(&format!(
                    "(the whole log is in {}, the index in {}: every line whole, each step's goal, done note and your \
                     last verdict; read them for anything older or cut short)\n",
                    f.display(),
                    index_file(f).display()
                ));
            }
            if let Ok(plan) = db::plan_get(self.db, self.plan_id) {
                p.push_str(&format!(
                    "(the plan's notes folder {}/ holds every step's history, decisions, owner answers and handovers: \
                     INDEX.md first, then a step's steps/<n>.index.md and .details.md)\n",
                    super::notes::dir(&plan.file)
                ));
            }
            p.push_str("END OF YOUR RECORD\n\n");
        } else {
            let since: Vec<String> = entries
                .iter()
                .filter(|x| x.id > rec.told_upto && x.kind != "question")
                .map(|x| x.line(&steps))
                .collect();
            if !since.is_empty() {
                p.push_str("Since your last answer:\n");
                for l in since {
                    p.push_str(&format!("{l}\n"));
                }
                p.push('\n');
            }
        }
        if let Some(s) = step
            && !rec.cases.contains(&s.id)
        {
            // PLAN-SLIM step 7: a short case; the judge reads the rest (the whole history, facts, handovers, the plan
            // around the step, the project) itself, through the files it names and the read-only tools.
            let s = db::step_get(self.db, s.id).unwrap_or_else(|_| s.clone());
            p.push_str(&super::case::for_judge(self.db, &s)?);
            p.push_str(&format!("{}\n\n", super::case::LOOK_FIRST));
            rec.cases.push(s.id);
        }
        let about = step
            .map(|s| format!(" about step {} ({})", s.number, s.title))
            .unwrap_or_default();
        p.push_str(&format!("QUESTION ({kind}){about}:\n{question}\n"));
        let hits = memory_hits(
            self.db,
            self.plan_id,
            &format!(
                "{question} {}",
                evidence.chars().take(2000).collect::<String>()
            ),
        )?;
        if !hits.is_empty() {
            p.push_str(&format!(
                "\nThe owner's memory that may bear on it (suggestions):\n{hits}"
            ));
        }
        if !evidence.trim().is_empty() {
            p.push_str(&format!(
                "\nWhat the runner ran and saw:\n{}\n",
                evidence.trim()
            ));
        }
        p.push_str("\nAnswer with JSON only.");
        Ok(p)
    }

    /// One turn of the judge's session (resumed when it has one), read-only; the session is let go afterwards and
    /// resumed by its id next time. Answers the session id, the text and the session's cost so far.
    fn turn(
        &self,
        rec: &Record,
        prompt: &str,
    ) -> Result<(String, String, f64, db::TurnUse), String> {
        let (agent, agent_model) = self.setup.route(&self.model);
        let plan = db::plan_get(self.db, self.plan_id)
            .map(|p| p.file)
            .unwrap_or_default();
        let req = TurnRequest {
            session_id: (!rec.session_id.is_empty()).then(|| rec.session_id.clone()),
            prompt: prompt.to_string(),
            model: agent_model,
            mode: "plan".into(),
            agent: agent.clone(),
            base_url: self.setup.base_url.clone(),
            effort: None,
            lean: true,
            index_tools: true,
            browser_tools: false,
            context: None,
            setup: self.setup.setups.get(&agent).cloned(),
            title: Some(format!("Judge: {plan}")),
            ruled: false,
            plan_rules: None,
            mcp_servers: Vec::new(),
        };
        let end = self.env.agent_turn(&req, &mut |_| Flow::Go);
        if let Ok(e) = &end {
            self.env.agent_stop(&e.session_id);
        }
        let end = end?;
        let text = end.result.clone().unwrap_or_default();
        if end.is_error {
            return Err(if text.is_empty() {
                "the judge's session stopped with an error".into()
            } else {
                text
            });
        }
        if text.trim().is_empty() {
            return Err("the judge did not answer".into());
        }
        let used = db::TurnUse {
            input_tokens: end.input_tokens,
            output_tokens: end.output_tokens,
            cache_read_tokens: end.cache_read_tokens,
            seconds: end.duration_ms as f64 / 1000.0,
            start_tokens: 0,
        };
        Ok((end.session_id, text, end.cost_usd, used))
    }

    /// The plain-text copy of the whole log and the judge's index beside it (best effort: the database is the
    /// record). The index covers the log up to its newest entry, which is kept in the record.
    fn write_log_file(&self) {
        let Some(f) = &self.log_file else { return };
        let (Ok(steps), Ok(entries)) =
            (db::steps(self.db, self.plan_id), log(self.db, self.plan_id))
        else {
            return;
        };
        let text: String = entries
            .iter()
            .map(|x| format!("{}\n", x.line(&steps)))
            .collect();
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, text);
        let upto = entries.last().map(|x| x.id).unwrap_or(0);
        let _ = self.db.conn().execute(
            "UPDATE v2_judge SET index_upto = ?2 WHERE plan_id = ?1",
            params![self.plan_id, upto],
        );
        if let (Ok(u), Ok(w), Ok(rest)) = (
            understanding(self.db, self.plan_id),
            ways(self.db, self.plan_id),
            decisions_and_cases(self.db, self.plan_id, ENTRY_CHARS),
        ) {
            let _ = std::fs::write(
                index_file(f),
                format!(
                    "# The judge's index\n\nWritten by the runner after each answer of the plan's judge; read-only. \
                     It covers the log up to #{upto}; the whole log is log.txt beside it.\n\n{}{rest}",
                    understanding_and_ways(&u, &w)
                ),
            );
        }
    }
}

/// Where the judge's index sits: beside its log file.
pub fn index_file(log_file: &std::path::Path) -> PathBuf {
    log_file.with_file_name("index.md")
}

/// `line` cut to `max` characters (a cut one says so).
fn cut_line(line: &str, max: usize) -> String {
    if line.chars().count() <= max {
        return line.to_string();
    }
    format!("{}... (cut)", line.chars().take(max).collect::<String>())
}

/// PLAN-SLIM step 7: part 1 as a new session reads it: the brief (each line cut short) and one line per step. Each
/// step's goal, done note and last verdict are in the judge's index (`understanding` in full).
fn understanding_short(db: &Db, plan_id: i64) -> Res<String> {
    let plan = db::plan_get(db, plan_id)?;
    let b = &plan.brief;
    let mut p = format!("The plan ({}):\n", plan.file);
    let mut line = |l: String| {
        p.push_str(&cut_line(&l, RECORD_LINE_CHARS));
        p.push('\n');
    };
    if !b.goal.is_empty() {
        line(format!("Goal: {}", b.goal));
    }
    for d in &b.design {
        line(format!("Design: {}", d.text));
    }
    for d in &b.not_doing {
        line(format!("Not doing: {d}"));
    }
    for d in &b.constraints {
        line(format!("Constraint: {d}"));
    }
    for d in &b.done_when {
        line(format!("Done when: {d}"));
    }
    p.push_str(
        "\nThe steps (each one's goal, done note and your last verdict are in your index):\n",
    );
    for s in db::steps(db, plan_id)? {
        p.push_str(&format!(
            "{} {} [{}]\n",
            s.number,
            s.title,
            s.status.as_str()
        ));
    }
    Ok(p)
}

fn understanding_and_ways(understanding: &str, ways: &str) -> String {
    format!(
        "{understanding}\nHow the owner decides:\n{}",
        if ways.is_empty() {
            "(nothing yet)\n"
        } else {
            ways
        }
    )
}

/// The decisions with their reasons (the newest ones), the open cases and the lane order, as the judge's index
/// shows them. Its size is bounded, so a long plan does not grow a long restart.
fn decisions_and_cases(db: &Db, plan_id: i64, line_chars: usize) -> Res<String> {
    use super::db::Status;
    let steps = db::steps(db, plan_id)?;
    let decided: Vec<String> = log(db, plan_id)?
        .iter()
        .filter(|x| match x.kind.as_str() {
            "question" => matches!(x.verdict.as_str(), "decided" | "send_back"),
            "owner" | "plan_change" => true,
            _ => false,
        })
        .map(|x| {
            let mut l = x.line(&steps);
            if let Some(w) = x.data["why"].as_str().filter(|w| !l.contains(w)) {
                l.push_str(&format!(" (because {w})"));
            }
            l
        })
        .collect();
    let mut out = String::from("\nDecisions, with their reasons:\n");
    if decided.is_empty() {
        out.push_str("(none yet)\n");
    }
    let skip = decided.len().saturating_sub(INDEX_DECISIONS);
    if skip > 0 {
        out.push_str(&format!("({skip} older ones are in the log)\n"));
    }
    for l in decided.iter().skip(skip) {
        out.push_str(&format!("{}\n", cut_line(l, line_chars)));
    }
    out.push_str("\nOpen cases (steps not done yet):\n");
    let open: Vec<String> = steps
        .iter()
        .filter(|s| {
            !s.archived && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
        })
        .map(|s| format!("- {}. {} [{}]", s.number, s.title, s.status.as_str()))
        .collect();
    if open.is_empty() {
        out.push_str("(none)\n");
    }
    for l in open.iter().take(INDEX_LINES) {
        out.push_str(&format!("{l}\n"));
    }
    if open.len() > INDEX_LINES {
        out.push_str(&format!("(and {} more)\n", open.len() - INDEX_LINES));
    }
    out.push_str("\nLane order (which open steps may not run side by side):\n");
    let lanes = super::index::get(db, plan_id, "lanes", "").unwrap_or_default();
    for l in lanes.lines().skip(1).take(INDEX_LINES) {
        out.push_str(&format!("{l}\n"));
    }
    Ok(out)
}

/// Lanes plan step 8: the judge orders the plan's open steps for lanes, from their Needs and the files each touches
/// (the plan index): two steps where one needs the other, or that touch the same file, may not run beside each other.
/// The order goes into the plan index (its "Lane order" section) and the judge's log; the runner only carries it out.
/// Answers the order by step id.
pub fn order_lanes(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
) -> Result<std::collections::BTreeMap<i64, Vec<super::index::Apart>>, String> {
    use super::db::Status;
    let e = |x: rusqlite::Error| x.to_string();
    let steps = db::steps(db, plan_id).map_err(e)?;
    let _held = super::index::update_lock();
    let mut ix = super::index::load(db, plan_id)
        .map_err(e)?
        .unwrap_or_default();
    let open: Vec<&Step> = steps
        .iter()
        .filter(|s| {
            !s.archived && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
        })
        .collect();
    let mut apart: std::collections::BTreeMap<i64, Vec<super::index::Apart>> = Default::default();
    for a in &open {
        let fa = ix.files_of(a.id);
        for b in &open {
            if a.id == b.id {
                continue;
            }
            let why = if a.needs.contains(&b.number) {
                Some(format!("needs step {}", b.number))
            } else if b.needs.contains(&a.number) {
                Some(format!("step {} needs it", b.number))
            } else {
                let fb = ix.files_of(b.id);
                fa.iter()
                    .find(|f| fb.contains(f))
                    .map(|f| format!("both touch {f}"))
            };
            if let Some(why) = why {
                apart
                    .entry(a.id)
                    .or_default()
                    .push(super::index::Apart { step_id: b.id, why });
            }
        }
    }
    ix.ordered = true;
    ix.apart = apart.clone();
    super::index::save(db, plan_id, &ix).map_err(e)?;
    super::index::render(db, plan_id, &ix)?;
    let pairs: usize = apart.values().map(Vec::len).sum::<usize>() / 2;
    note(
        db,
        plan_id,
        run_id,
        None,
        "event",
        &format!(
            "lane order written into the plan index: {} open steps, {pairs} pairs that may not run beside each other",
            open.len()
        ),
    )
    .map_err(e)?;
    Ok(apart)
}

#[cfg(test)]
#[path = "runjudge_tests.rs"]
mod tests;
