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
pub const LOG_TAIL: usize = 40;
/// The most characters of one log entry in a prompt.
const ENTRY_CHARS: usize = 1500;

/// The judge's role, given once to each new session.
pub const ROLE: &str = "You are the judge of this plan. You watch the plan and its runs from above, for as long as \
the plan lives. Step agents and the runner ask you; you decide from the case, the evidence the runner gives you (it \
runs every check, proof and command itself and hands you the real output) and what you look up in the project \
(read-only). The owner's own words are final. The owner's memory and Jagnar's knowledge are suggestions, never rules; \
the plan beats them. Answer whatever the plan, the owner's words, memory or a sensible default settles yourself; \
bring to the owner only what you truly cannot decide (secrets and sign-ins, money, sending, accounts, other machines, \
facts only the owner knows, changes to the plan's scope, or a real choice between ways), as a consultation: the \
problem, what you checked, two or three options with your pick first. Never send work back on an opinion: a send-back \
names what it rests on (a command's output, a file and line, a failed check).\n\
Answer every question with JSON only, one of:\n\
{\"verdict\": \"decided\", \"answer\": \"...\", \"why\": \"...\", \"rests_on\": \"...\"}\n\
{\"verdict\": \"send_back\", \"what\": \"what to change\", \"rests_on\": \"the output, file and line or check\"}\n\
{\"verdict\": \"report\", \"line\": \"what the owner should read in the report\"}\n\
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
            Verdict::AskOwner { .. } => "ask_owner",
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

/// The judge's model: the owner's pick, else the run agent's strongest model (its models come strongest first: a
/// paid one when the run has a paid agent, the best free one when it runs on Jagnar's free models), else the agent's
/// default, else the run's model.
pub fn pick_model(
    pick: Option<&str>,
    models: &[crate::plan::routing::AgentModel],
    default_model: &str,
    run_model: &str,
) -> String {
    [
        pick.unwrap_or(""),
        models.first().map(|m| m.id.as_str()).unwrap_or(""),
        default_model,
        run_model,
    ]
    .iter()
    .map(|m| m.trim())
    .find(|m| !m.is_empty())
    .unwrap_or("")
    .to_string()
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
            "SELECT session_id, model, cases, session_cost, understanding, ways, told_upto FROM v2_judge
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
             updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(plan_id) DO UPDATE SET session_id = ?2, model = ?3, cases = ?4, session_cost = ?5,
             understanding = ?6, ways = ?7, told_upto = ?8, updated_at = ?9",
        params![
            r.plan_id,
            r.session_id,
            r.model,
            serde_json::to_string(&r.cases).unwrap_or_else(|_| "[]".into()),
            r.session_cost,
            r.understanding,
            r.ways,
            r.told_upto,
            now()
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
    Ok(p)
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
        rec.model = self.model.clone();
        let mut last_err = String::new();
        for _ in 0..2 {
            let fresh = rec.session_id.is_empty();
            if fresh {
                rec.cases.clear();
                rec.session_cost = 0.0;
                rec.told_upto = 0;
            }
            let prompt = self
                .prompt(&mut rec, step, kind, question, evidence)
                .map_err(e)?;
            match self.turn(&rec, &prompt) {
                Ok((sid, text, total)) => {
                    let cost = if total >= rec.session_cost {
                        total - rec.session_cost
                    } else {
                        total
                    };
                    rec.session_id = sid;
                    rec.session_cost = total;
                    let Some(verdict) = parse_verdict(&text) else {
                        save(self.db, &rec).map_err(e)?;
                        return Err(format!(
                            "the judge's answer could not be read: {}",
                            text.trim()
                        ));
                    };
                    let entry = add(
                        self.db,
                        self.plan_id,
                        run_id,
                        step.map(|s| s.id),
                        "question",
                        &format!("{kind}: {question}"),
                        verdict.kind(),
                        &json!({"verdict_line": verdict.line(), "evidence": evidence, "fresh": fresh}),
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
            p.push_str(&rec.understanding);
            p.push_str("\nHow the owner decides:\n");
            p.push_str(if rec.ways.is_empty() {
                "(nothing yet)\n"
            } else {
                &rec.ways
            });
            let skip = entries.len().saturating_sub(LOG_TAIL);
            p.push_str("\nYour log, the newest entries:\n");
            if entries.is_empty() {
                p.push_str("(empty: this is the plan's first question)\n");
            }
            if skip > 0 {
                p.push_str(&format!("({skip} older entries"));
                match &self.log_file {
                    Some(f) => p.push_str(&format!(
                        " are in {}; read it for anything older)\n",
                        f.display()
                    )),
                    None => p.push_str(" left out)\n"),
                }
            }
            for x in entries.iter().skip(skip) {
                p.push_str(&format!("{}\n", x.line(&steps)));
            }
            if skip == 0
                && let Some(f) = &self.log_file
            {
                p.push_str(&format!("(the whole log is also in {})\n", f.display()));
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
            let s = db::step_get(self.db, s.id).unwrap_or_else(|_| s.clone());
            p.push_str(&super::case::packet(
                self.db,
                &s,
                Some(&self.root),
                self.setup,
            )?);
            p.push('\n');
            rec.cases.push(s.id);
        }
        let about = step
            .map(|s| format!(" about step {} ({})", s.number, s.title))
            .unwrap_or_default();
        p.push_str(&format!("QUESTION ({kind}){about}:\n{question}\n"));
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
    fn turn(&self, rec: &Record, prompt: &str) -> Result<(String, String, f64), String> {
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
        Ok((end.session_id, text, end.cost_usd))
    }

    /// The plain-text copy of the whole log (best effort: the database is the record).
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
    }
}

#[cfg(test)]
#[path = "runjudge_tests.rs"]
mod tests;
