//! The retro after each run (docs/RUNNER-V2.md section 10, "The retro after each run"; section 10b, "Decide, record,
//! go on"; PLAN-RUNNER-V2 step 28; V-19). A short pass reads one run's timeline and sorts what it finds into two groups:
//!
//! - **The project's:** a fact or a brief line that would have saved work. A fact goes to the plan's facts; a brief
//!   line (a lesson) is kept as a plan fact of kind "lesson" that every later session sees; it is never a plan
//!   change card and never asked (OWNER 2026-12-17: the owner is not asked what the runner can decide). Only a model can tell what is a project fact, so these come from the
//!   small model, and a model only suggests: a finding is taken only when it names real timeline lines of this run
//!   (`take`); an answer that cannot be read, or no model at all, keeps nothing.
//! - **The runner's own mistakes**, found by code wherever the timeline proves them (`mistakes`): the same question
//!   asked twice in a plan (V-19); a question an earlier grant or the signed start form already answered (V-13); a
//!   question of a kind that is not the owner's (only a secret, money, an action outside the plan's world that cannot
//!   be undone and a change to the agreed design are); a refusal the grants of that moment allowed; a check that had
//!   to be replaced. The model may name more (a handover that misled the next session), on the same terms as above.
//!   Each mistake becomes a **baseline scenario** (an id from what it is about, what happened with the timeline ids as
//!   evidence, what must hold instead), shown in the end report (`report.rs`) and kept in the retro's own timeline
//!   line, which is Jagnar's record. A runner mistake never goes into the user's project: the project's
//!   DEVELOPMENT-TASKLIST.md only gets the project's own follow-up work (`write_followups`).
//! - **Where each kind goes:** the model labels every project item as `fact`, `brief` or `followup`; a `followup` (a
//!   bug, a gap or work left in the project's own code) is the only thing written into the project's tasklist, never
//!   twice. A project item labelled `runner`, and any item with no or an unknown label, stays inside Jagnar
//!   (a runner scenario, or the retro's not-taken list); the user's file is never the default.
//!
//! The retro runs once per run: it is one timeline line (`RETRO_EVENT`) holding everything it found, and running it
//! again answers that line and writes nothing. The report reads it from there (`load`). No counters anywhere.

use super::blockers::{self, Inbox};
use super::change::{self, Change, Edit};
use super::commands::{Action, Kind, Op};
use super::db::{self, Blocker, Event, Res};
use super::grants::{self, Decision, Gate};
use super::interview::Interviewer;
use super::{checks, report, screen, startform};
use crate::store::Db;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The retro's one line in the run's timeline; its data is the whole retro.
pub const RETRO_EVENT: &str = "retro";

/// The title of the small model's read-only session for the retro.
pub const TITLE: &str = "Plan: the retro after the run";

/// The tasklist the project's follow-up findings are written into, in the project's folder.
pub const TASKLIST: &str = "DEVELOPMENT-TASKLIST.md";
/// The tasklist's section for the project's follow-up findings (made when missing).
pub const SECTION: &str = "## Follow-up from the retro";
/// Who proposes the retro's plan changes.
pub const PROPOSED_BY: &str = "retro";

/// How much of one timeline line the model is shown.
const LINE_TEXT: usize = 400;

/// The small model's role when it reads a run's timeline.
pub const SYSTEM: &str = "You read the timeline of one plan run after it ended, for its retro. Sort what would have \
saved work into two groups and label every item. The project's: a fact about the project (where something lives, how \
it is tested, which host, login or folder it uses, kind \"fact\"), a line the plan's brief should have had (kind \
\"brief\"), or a bug, gap or follow-up work you saw in the project's own code (kind \"followup\"). The runner's own \
mistakes, which are about how Jagnar worked and never go in the project's list: asking the owner something already \
answered or not the owner's to answer, refusing what it should have allowed, a wrong check, a handover that misled the \
next session, a judge, reviewer or step agent doing its job wrongly. Name the timeline lines (the numbers in brackets) \
that show each one; a finding that names none is not taken. Do not repeat a fact the plan already has or a mistake \
already found. Answer only with JSON: {\"project\": [{\"kind\": \"fact\" or \"brief\" or \"followup\", \"text\": \
the fact, the brief line or the follow-up, \"part\": for a brief line one of design, constraints, not_doing, \
done_when, \"steps\": the step numbers a brief line bears on, \"lanes\": true for a brief line about which steps may \
work at the same time or must be kept apart (for example two steps that change one file), \"why\": what it would have saved, \"evidence\": [line \
numbers]}], \"runner\": [{\"what\": what the runner did wrong, \"must_hold\": what must hold instead, \"evidence\": \
[line numbers]}]}. Never write a question or a choice for the owner: a brief line is a decision. Where the owner's \
words or the brief already say what to do, take their plain meaning (for example \"copy the old data\" means copy \
it as it was, every field) and do not ask how; a point nobody decided is not a brief line. Use empty lists when there is nothing. An item with no label is kept inside Jagnar, never written \
to the project.";

/// A project finding the retro kept: a fact added to the plan, or a brief line proposed as a plan change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFinding {
    /// fact / plan_change / followup (only a followup goes into the project's tasklist)
    pub kind: String,
    pub text: String,
    /// For a plan change: the brief part.
    #[serde(default)]
    pub part: String,
    pub why: String,
    /// The timeline lines that show it.
    pub evidence: Vec<i64>,
    /// The fact's id, or the plan change's.
    pub id: i64,
    /// Who found it (the model that read the timeline).
    pub by: String,
}

/// A runner mistake, as a baseline scenario for the runner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scenario {
    /// "RS-" and a hash of what it is about (`key`): the same mistake has the same id in every run.
    pub id: String,
    /// asked_twice / covered_by_grant / answered_in_start_form / not_owner_question / wrong_refusal / wrong_check /
    /// model
    pub kind: String,
    /// The step it happened in ("" for none).
    pub step: String,
    /// What happened, in plain words.
    pub happened: String,
    /// The timeline lines that prove it.
    pub evidence: Vec<i64>,
    /// What must hold instead.
    pub must_hold: String,
    /// What the mistake is about, compared by code.
    pub key: String,
    /// "code", or the model that named it.
    pub by: String,
}

/// The retro of one run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Retro {
    pub run_id: String,
    pub project: Vec<ProjectFinding>,
    pub scenarios: Vec<Scenario>,
    /// What a model suggested and was not taken, with why.
    pub not_taken: Vec<String>,
    /// Who read the timeline by meaning (or why no one did).
    pub read_by: String,
    /// What happened with the tasklist, in plain words.
    pub tasklist: String,
    /// The retro's timeline line.
    pub event_id: i64,
}

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

/// The retro of the run, when it has had one.
pub fn load(db: &Db, run_id: &str) -> Res<Option<Retro>> {
    Ok(db::timeline_of_run(db, run_id)?
        .into_iter()
        .rev()
        .find(|e| e.event == RETRO_EVENT)
        .and_then(|ev| {
            let mut r: Retro = serde_json::from_value(ev.data.clone()).ok()?;
            r.event_id = ev.id;
            Some(r)
        }))
}

fn ended(db: &Db, plan_id: i64, run_id: &str) -> Result<(), String> {
    let row: Option<(String, Option<i64>)> = db
        .conn()
        .query_row(
            "SELECT status, ended_at FROM v2_runs WHERE plan_id = ?1 AND id = ?2",
            params![plan_id, run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    match row {
        None => Err("This plan has no such run.".into()),
        Some((status, at)) if at.is_none() || status == "running" => {
            Err("The run is still at work; the retro comes when it ends.".into())
        }
        Some(_) => Ok(()),
    }
}

// --- what the code proves ----------------------------------------------------------------------------------------

fn norm(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_lowercase()
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().map(str::trim).unwrap_or_default().to_string()
}

/// What a question asks, compared by code: a grant by its target and action, a secret by its name, anything else by
/// its words.
pub fn question_key(b: &Blocker) -> String {
    match b.kind.as_str() {
        "grant" if !text(&b.detail, "target").is_empty() => format!(
            "grant|{}|{}|{}|{}",
            norm(&text(&b.detail, "target_kind")),
            norm(&text(&b.detail, "target")),
            norm(&text(&b.detail, "action")),
            norm(&text(&b.detail, "host"))
        ),
        "secret" if !text(&b.detail, "name").is_empty() => {
            format!("secret|{}", norm(&text(&b.detail, "name")))
        }
        k => format!("{k}|{}", norm(&b.need)),
    }
}

/// The scenario's id from what it is about (FNV-1a, stable across builds).
pub fn scenario_id(key: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("RS-{:012x}", h & 0xffff_ffff_ffff)
}

/// The timeline line that asked a blocker's question: the agent's request, else the Inbox item, else any line naming it.
fn asked_line(events: &[Event], blocker_id: i64) -> Option<&Event> {
    let of = |e: &&Event| e.data["blocker_id"].as_i64() == Some(blocker_id);
    events
        .iter()
        .filter(of)
        .find(|e| matches!(e.event.as_str(), "grant_requested" | "step_blocked"))
        .or_else(|| {
            events
                .iter()
                .filter(of)
                .find(|e| e.event == blockers::ASKED_EVENT)
        })
        .or_else(|| events.iter().find(of))
}

fn op_of(detail: &Value) -> Option<Op> {
    let kind = Kind::parse(&text(detail, "target_kind"))?;
    let action = Action::parse(&text(detail, "action"))?;
    let host = Some(text(detail, "host")).filter(|h| !h.is_empty());
    Some(Op {
        kind,
        target: text(detail, "target"),
        action,
        host,
    })
}

/// The gate of a step as it was at a moment: only the grants given before it.
fn gate_at(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    root: &Path,
    plan_file: &Path,
    at: i64,
) -> Res<Gate> {
    let before: Vec<i64> = {
        let c = db.conn();
        let mut q = c.prepare("SELECT id FROM v2_grants WHERE plan_id = ?1 AND created_at < ?2")?;
        let rows = q.query_map(params![plan_id, at], |r| r.get(0))?;
        rows.collect::<Res<Vec<i64>>>()?
    };
    let mut g = Gate::new(root, plan_file);
    g.grants = db::grants_for(db, plan_id, step_id)?
        .into_iter()
        .filter(|x| before.contains(&x.id))
        .collect();
    g.plan_hosts = grants::plan_hosts(db, plan_id)?;
    Ok(g)
}

/// The folder the run's gate worked in: its copy (copy-first runs), else the project.
fn gate_root(db: &Db, run_id: &str, root: &Path) -> Res<PathBuf> {
    Ok(report::copy_id(db, run_id)?
        .and_then(|id| crate::copy_first::load(&id))
        .map(|s| PathBuf::from(s.copy))
        .unwrap_or_else(|| root.to_path_buf()))
}

const FILE_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit", "Read"];

/// What a refusal line asked, and whether it was refused for a missing grant (not a never rule).
fn refused_request(e: &Event) -> Option<String> {
    if let Some(what) = e.data["what"].as_str() {
        return (e.data["refused"].as_str() == Some("need")).then(|| what.to_string());
    }
    let at = e.reason.find(": refused: no grant to ")?;
    Some(e.reason[..at].to_string())
}

fn mistake(
    kind: &str,
    step: &str,
    happened: String,
    evidence: Vec<i64>,
    must_hold: String,
    key: String,
) -> Scenario {
    Scenario {
        id: scenario_id(&key),
        kind: kind.into(),
        step: step.into(),
        happened,
        evidence,
        must_hold,
        key,
        by: "code".into(),
    }
}

/// The runner's mistakes the run's timeline proves, oldest first. `root` is the project folder.
pub fn mistakes(db: &Db, plan_id: i64, run_id: &str, root: &Path) -> Res<Vec<Scenario>> {
    let plan = db::plan_get(db, plan_id)?;
    let steps = db::steps(db, plan_id)?;
    let number = |id: Option<i64>| {
        id.and_then(|id| steps.iter().find(|s| s.id == id))
            .map(|s| s.number.clone())
            .unwrap_or_default()
    };
    let events = db::timeline(db, plan_id, 0)?;
    let groot = gate_root(db, run_id, root)?;
    let plan_file = groot.join(&plan.file);
    let mut out: Vec<Scenario> = Vec::new();

    // The questions: every blocker of the plan, in the order raised; those of this run are judged.
    let all = db::blockers(db, plan_id)?;
    for b in all.iter().filter(|b| b.run_id.as_deref() == Some(run_id)) {
        let Some(asked) = asked_line(&events, b.id) else {
            continue;
        };
        let step = number(b.step_id);
        let qkey = question_key(b);
        let words = format!("{} \"{}\"", blockers::kind_words(&b.kind), b.need.trim());

        // Asked twice (V-19): an earlier question of the plan asks the same thing.
        if let Some(first) = all.iter().find(|x| x.id < b.id && question_key(x) == qkey)
            && let Some(first_line) = asked_line(&events, first.id)
        {
            let answered = if first.status == "open" {
                "still open".to_string()
            } else {
                format!("{}: {}", first.status, first.resolution.trim())
            };
            out.push(mistake(
                "asked_twice",
                &step,
                format!(
                    "The owner was asked for {words} again (blocker {}, timeline {}) although blocker {} asked the same \
                     (timeline {}; {answered}).",
                    b.id, asked.id, first.id, first_line.id
                ),
                vec![first_line.id, asked.id],
                format!(
                    "The owner is never asked the same thing twice in a plan: a second request for {words} is answered \
                     from the first question and its answer, with no new question (V-13, V-19)."
                ),
                format!("asked_twice|{qkey}"),
            ));
            continue;
        }

        // Answered before it was asked: by a grant given earlier, or in the signed start form.
        if b.kind == "grant"
            && let Some(op) = op_of(&b.detail)
        {
            let mut gate = gate_at(db, plan_id, b.step_id, &groot, &plan_file, asked.at)?;
            if let Decision::Allow(w) = gate.ops(std::slice::from_ref(&op), &op.to_string()) {
                out.push(mistake(
                    "covered_by_grant",
                    &step,
                    format!("The owner was asked for a grant to {op} (blocker {}, timeline {}) although it was already allowed: {w}.", b.id, asked.id),
                    vec![asked.id],
                    format!("A request already covered ({w}) goes ahead with no question; a grant covers its whole kind for the whole plan (V-13)."),
                    format!("covered_by_grant|{qkey}"),
                ));
                continue;
            }
            if let Some(w) = startform::declined_grant(db, plan_id, &groot, &plan_file, &op)? {
                out.push(mistake(
                    "answered_in_start_form",
                    &step,
                    format!("The owner was asked for a grant to {op} (blocker {}, timeline {}) after saying no to it in the start form.", b.id, asked.id),
                    vec![asked.id],
                    format!("What the start form answered is never asked again; the step is answered from the form: {w}"),
                    format!("answered_in_start_form|{qkey}"),
                ));
                continue;
            }
        }
        if b.kind == "secret"
            && let Some(w) = startform::secret_answered(db, plan_id, &text(&b.detail, "name"))?
        {
            out.push(mistake(
                "answered_in_start_form",
                &step,
                format!("The owner was asked for {words} (blocker {}, timeline {}) although the start form answered it.", b.id, asked.id),
                vec![asked.id],
                format!("What the start form answered is never asked again; the step is answered from the form: {w}"),
                format!("answered_in_start_form|{qkey}"),
            ));
            continue;
        }

        // Not the owner's question: only the doctor asks about a stuck step or a decision.
        if !blockers::OWNER_KINDS.contains(&b.kind.as_str()) && b.raised_by == "agent" {
            out.push(mistake(
                "not_owner_question",
                &step,
                format!("A step asked the owner for {words} (blocker {}, timeline {}), which is not a question for the owner.", b.id, asked.id),
                vec![asked.id],
                "The owner is asked only for a secret, money, an action outside the plan's world that cannot be undone or \
                 a change to the agreed design; when a step asks for {kind}, it goes to the plan's judge \
                 (judge_asked), which answers in the step's session, or the step decides, records and goes on (section 10b, step 49)."
                    .replace("{kind}", blockers::kind_words(&b.kind)),
                format!("not_owner_question|{qkey}"),
            ));
        }
    }

    // Refusals the grants of that moment allowed.
    for ev in events
        .iter()
        .filter(|x| x.run_id.as_deref() == Some(run_id) && x.event == "gate_refused")
    {
        let Some(what) = refused_request(ev) else {
            continue;
        };
        let mut gate = gate_at(db, plan_id, ev.step_id, &groot, &plan_file, ev.at)?;
        let first = what.split_whitespace().next().unwrap_or("");
        let d = if FILE_TOOLS.contains(&first) {
            let path = what[first.len()..].trim();
            gate.tool(first, &json!({"file_path": path}), None)
        } else {
            gate.command(&what, None)
        };
        if let Decision::Allow(w) = d {
            out.push(mistake(
                "wrong_refusal",
                &number(ev.step_id),
                format!("The gate refused `{what}` (timeline {}) although the grants of that moment allowed it: {w}.", ev.id),
                vec![ev.id],
                format!("`{what}` goes ahead with no refusal: {w}."),
                format!("wrong_refusal|{}", norm(&what)),
            ));
        }
    }

    // Checks that had to be replaced: a check change proposed in this run and confirmed.
    for pc in change::all(db, plan_id)?
        .into_iter()
        .filter(|c| c.run_id.as_deref() == Some(run_id) && c.status == "applied")
    {
        let Change::Check { check_id, why, .. } = &pc.change else {
            continue;
        };
        let lines: Vec<i64> = events
            .iter()
            .filter(|x| {
                x.data["change_id"].as_i64() == Some(pc.id)
                    && (x.event == change::PROPOSED_EVENT || x.event == change::APPLIED_EVENT)
            })
            .map(|x| x.id)
            .collect();
        if lines.is_empty() {
            continue;
        }
        let step = number(pc.step_id);
        out.push(mistake(
            "wrong_check",
            &step,
            format!("Step {step}'s check {check_id} was wrong and had to be changed (plan change {}: {}): {}", pc.id, pc.card.replace('\n', "; "), why.trim()),
            lines,
            "A step's checks prove its goal before the step is worked: a check that cannot pass, or passes on the wrong \
             thing, is found when the plan is written (slices.rs), not by the doctor during the run."
                .into(),
            format!("wrong_check|{}|{}|{}", norm(&plan.file), step, norm(&pc.card)),
        ));
    }
    Ok(merged(out))
}

/// The same mistake found more than once in a run (a question asked a third time) is one scenario with all its lines.
fn merged(found: Vec<Scenario>) -> Vec<Scenario> {
    let mut out: Vec<Scenario> = Vec::new();
    for s in found {
        match out.iter_mut().find(|o| o.key == s.key) {
            Some(o) => {
                for id in s.evidence {
                    if !o.evidence.contains(&id) {
                        o.evidence.push(id);
                    }
                }
            }
            None => out.push(s),
        }
    }
    out
}

// --- what the model suggests -------------------------------------------------------------------------------------

fn line_words(e: &Event, steps: &[db::Step]) -> String {
    let step = e
        .step_id
        .and_then(|id| steps.iter().find(|s| s.id == id))
        .map(|s| format!(" step {}", s.number))
        .unwrap_or_default();
    let reason = screen::words(e);
    let reason = if reason.chars().count() > LINE_TEXT {
        format!("{}…", reason.chars().take(LINE_TEXT).collect::<String>())
    } else {
        reason
    };
    format!(
        "[{}]{step} {} {}: {}",
        e.id,
        e.actor,
        e.event,
        reason.replace('\n', " ")
    )
}

/// The small model's prompt: the plan, its facts, the run's timeline with line numbers and what the code found.
pub fn prompt(db: &Db, plan_id: i64, run_id: &str, found: &[Scenario]) -> Res<String> {
    let plan = db::plan_get(db, plan_id)?;
    let steps = db::steps(db, plan_id)?;
    let facts = db::facts(db, plan_id)?;
    let mut p = format!("The plan: {}\nIts goal: {}\n", plan.title, plan.brief.goal);
    let brief = brief_lines(&plan.brief);
    if !brief.is_empty() {
        p.push_str("Its brief:\n");
        for (part, line) in &brief {
            p.push_str(&format!("- {part}: {line}\n"));
        }
    }
    if !facts.is_empty() {
        p.push_str("The facts the plan already has:\n");
        for f in &facts {
            p.push_str(&format!("- {} {}: {}\n", f.kind, f.id, f.text));
        }
    }
    if !found.is_empty() {
        p.push_str("Runner mistakes already found (do not name them again):\n");
        for s in found {
            p.push_str(&format!("- {}\n", s.happened));
        }
    }
    p.push_str(&format!("\nThe run's timeline (run {run_id}):\n"));
    for ev in db::timeline_of_run(db, run_id)?
        .iter()
        .filter(|x| x.event != RETRO_EVENT)
    {
        p.push_str(&line_words(ev, &steps));
        p.push('\n');
    }
    Ok(p)
}

/// What the model suggests, as it answered.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Suggested {
    #[serde(default)]
    pub project: Vec<SuggestedProject>,
    #[serde(default)]
    pub runner: Vec<SuggestedMistake>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct SuggestedProject {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub part: String,
    #[serde(default, deserialize_with = "numbers")]
    pub steps: Vec<String>,
    /// A brief line about which steps may work side by side (keep apart, one file): taken only after a real clash.
    #[serde(default)]
    pub lanes: bool,
    #[serde(default)]
    pub why: String,
    #[serde(default, deserialize_with = "ids")]
    pub evidence: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct SuggestedMistake {
    #[serde(default)]
    pub what: String,
    #[serde(default)]
    pub must_hold: String,
    #[serde(default, deserialize_with = "ids")]
    pub evidence: Vec<i64>,
}

fn ids<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<i64>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.as_i64().or_else(|| {
                        x.as_str()
                            .and_then(|s| s.trim().trim_matches(['[', ']']).parse().ok())
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn numbers<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.trim().to_string()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default())
}

/// The model's answer, or None when it cannot be read.
pub fn parse(answer: &str) -> Option<Suggested> {
    let v = crate::plan::js::json_in(answer)?;
    if !v.is_object() || (v.get("project").is_none() && v.get("runner").is_none()) {
        return None;
    }
    serde_json::from_value(v).ok()
}

fn brief_lines(b: &db::Brief) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = b
        .design
        .iter()
        .map(|d| ("design", d.text.clone()))
        .collect();
    out.extend(b.constraints.iter().map(|l| ("constraints", l.clone())));
    out.extend(b.not_doing.iter().map(|l| ("not_doing", l.clone())));
    out.extend(b.done_when.iter().map(|l| ("done_when", l.clone())));
    out
}

/// Takes what the model suggested, by code: every finding must name lines of this run's timeline; a fact the plan
/// has, a brief line it has or a mistake the code already found is not taken again; a brief line must pass the plan
/// change's own checks (`change::problems`) and becomes a proposed plan change.
#[allow(clippy::too_many_arguments)]
fn take(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    s: Suggested,
    by: &str,
    found: &mut Vec<Scenario>,
    project: &mut Vec<ProjectFinding>,
    not_taken: &mut Vec<String>,
) -> Res<()> {
    let timeline = db::timeline_of_run(db, run_id)?;
    let run_ids: Vec<i64> = timeline
        .iter()
        .filter(|x| x.event != RETRO_EVENT)
        .map(|x| x.id)
        .collect();
    // Two lanes really changed one file in this run: only then may the retro ask to keep steps apart.
    let clashed = timeline
        .iter()
        .any(|x| x.event == super::run::lanerun::LANE_CLASH_EVENT);
    let proved = |ev: &[i64]| -> Result<(), String> {
        if ev.is_empty() {
            return Err("it names no timeline line".into());
        }
        let unknown: Vec<String> = ev
            .iter()
            .filter(|i| !run_ids.contains(i))
            .map(i64::to_string)
            .collect();
        if unknown.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "this run's timeline has no line {}",
                unknown.join(", ")
            ))
        }
    };
    // A project item the model labelled "runner" is a runner mistake: it stays inside Jagnar.
    let mut relabelled: Vec<SuggestedMistake> = Vec::new();
    for p in s.project {
        let what = if p.text.trim().is_empty() {
            "(no words)".to_string()
        } else {
            p.text.trim().to_string()
        };
        if let Err(why) = proved(&p.evidence) {
            not_taken.push(format!("{what}: {why} (by {by})"));
            continue;
        }
        if p.text.trim().is_empty() {
            not_taken.push(format!("a project finding with no words (by {by})"));
            continue;
        }
        match p.kind.as_str() {
            "fact" => {
                if db::facts(db, plan_id)?
                    .iter()
                    .any(|f| norm(&f.text) == norm(&p.text))
                {
                    not_taken.push(format!("{what}: the plan has this fact already (by {by})"));
                    continue;
                }
                let f = db::fact_add(db, plan_id, None, "finding", p.text.trim(), "")?;
                project.push(ProjectFinding {
                    kind: "fact".into(),
                    text: f.text,
                    part: String::new(),
                    why: p.why.trim().to_string(),
                    evidence: p.evidence,
                    id: f.id,
                    by: by.into(),
                });
            }
            "brief" => {
                let part = p.part.trim().to_string();
                if part == "goal" {
                    not_taken.push(format!(
                        "{what}: the retro does not change the plan's goal (by {by})"
                    ));
                    continue;
                }
                if p.lanes && !clashed {
                    not_taken.push(format!(
                        "{what}: no two lanes changed the same file in this run, so steps are not kept apart (by {by})"
                    ));
                    continue;
                }
                let brief = db::plan_get(db, plan_id)?.brief;
                if brief_lines(&brief)
                    .iter()
                    .any(|(pt, l)| *pt == part && norm(l) == norm(&p.text))
                {
                    not_taken.push(format!("{what}: the brief has this line already (by {by})"));
                    continue;
                }
                let edits = vec![Edit::Brief {
                    part: part.clone(),
                    add: p.text.trim().into(),
                    remove: String::new(),
                    why: p.why.trim().to_string(),
                    steps: p.steps.clone(),
                }];
                if let Some(problem) = change::problems(db, plan_id, &edits)? {
                    not_taken.push(format!("{what}: {problem} (by {by})"));
                    continue;
                }
                let left_to_run = db::steps(db, plan_id)?.iter().any(|s| {
                    !(matches!(s.status, db::Status::Done | db::Status::Dropped | db::Status::Skipped)
                        || s.archived)
                });
                if !left_to_run {
                    not_taken.push(format!(
                        "{what}: every step of the plan is done already (by {by})"
                    ));
                    continue;
                }
                // OWNER 2026-12-17: a lesson is the runner's own note, never a plan change card for the owner. It is
                // kept as a plan fact (every later session sees it); the plan and its brief stay as the owner agreed.
                let text = format!("Lesson ({}): {}", part.replace('_', " "), p.text.trim());
                if db::facts(db, plan_id)?.iter().any(|f| norm(&f.text) == norm(&text)) {
                    not_taken.push(format!("{what}: the plan has this lesson already (by {by})"));
                    continue;
                }
                let f = db::fact_add(db, plan_id, None, "lesson", &text, "")?;
                project.push(ProjectFinding {
                    kind: "fact".into(),
                    text: f.text,
                    part,
                    why: p.why.trim().to_string(),
                    evidence: p.evidence,
                    id: f.id,
                    by: by.into(),
                });
            }
            "followup" => {
                if project
                    .iter()
                    .any(|x| x.kind == "followup" && norm(&x.text) == norm(&p.text))
                {
                    continue;
                }
                project.push(ProjectFinding {
                    kind: "followup".into(),
                    text: p.text.trim().into(),
                    part: String::new(),
                    why: p.why.trim().to_string(),
                    evidence: p.evidence,
                    id: 0,
                    by: by.into(),
                });
            }
            "runner" => relabelled.push(SuggestedMistake {
                what: p.text.clone(),
                must_hold: p.why.clone(),
                evidence: p.evidence.clone(),
            }),
            k => not_taken.push(format!(
                "{what}: a project finding is a fact, a brief line or a follow-up (not \"{}\"), so it stays in Jagnar and is not written to the project (by {by})",
                if k.is_empty() { "no label" } else { k }
            )),
        }
    }
    for m in s.runner.into_iter().chain(relabelled) {
        let what = if m.what.trim().is_empty() {
            "(no words)".to_string()
        } else {
            m.what.trim().to_string()
        };
        if let Err(why) = proved(&m.evidence) {
            not_taken.push(format!("{what}: {why} (by {by})"));
            continue;
        }
        if m.what.trim().is_empty() || m.must_hold.trim().is_empty() {
            not_taken.push(format!(
                "{what}: a runner mistake names what happened and what must hold instead (by {by})"
            ));
            continue;
        }
        if found
            .iter()
            .any(|f| m.evidence.iter().all(|i| f.evidence.contains(i)))
        {
            not_taken.push(format!(
                "{what}: the code found this mistake already (by {by})"
            ));
            continue;
        }
        let key = format!("model|{}", norm(&m.what));
        if found.iter().any(|f| f.key == key) {
            continue;
        }
        let step = m
            .evidence
            .first()
            .and_then(|id| {
                db::timeline_of_run(db, run_id)
                    .ok()?
                    .into_iter()
                    .find(|x| x.id == *id)
            })
            .and_then(|x| x.step_id)
            .and_then(|sid| db::step_get(db, sid).ok())
            .map(|s| s.number)
            .unwrap_or_default();
        let mut sc = mistake(
            "model",
            &step,
            format!("{}.", m.what.trim().trim_end_matches('.')),
            m.evidence,
            m.must_hold.trim().into(),
            key,
        );
        sc.by = by.into();
        found.push(sc);
    }
    Ok(())
}

// --- the tasklist ------------------------------------------------------------------------------------------------

/// The id of a follow-up from its words ("RF-" and a hash, the same in every run).
pub fn followup_id(text: &str) -> String {
    scenario_id(&norm(text)).replacen("RS-", "RF-", 1)
}

/// One follow-up finding as a tasklist line.
pub fn followup_line(f: &ProjectFinding, run_id: &str, plan_title: &str) -> String {
    let ids: Vec<String> = f.evidence.iter().map(i64::to_string).collect();
    let why = if f.why.is_empty() {
        String::new()
    } else {
        format!(" Why: {}", f.why.trim())
    };
    format!(
        "- [ ] **{}** (plan \"{}\", run {run_id}): {}{why} Evidence: timeline {}.",
        followup_id(&f.text),
        plan_title,
        f.text.trim(),
        ids.join(", ")
    )
}

/// Writes the project's follow-up findings not in the tasklist yet into its section (made when missing); one whose id
/// is there already is not written again. Runner mistakes never come here. Answers what happened, in plain words.
pub fn write_followups(
    path: &Path,
    findings: &[ProjectFinding],
    run_id: &str,
    plan_title: &str,
) -> String {
    let followups: Vec<&ProjectFinding> =
        findings.iter().filter(|f| f.kind == "followup").collect();
    if followups.is_empty() {
        return "no follow-up for the project was found, so nothing was written to the tasklist; runner mistakes stay in Jagnar".into();
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| TASKLIST.into());
    let old = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return format!("{name} could not be read, so no follow-up was written: {err}"),
    };
    let mut new_lines = Vec::new();
    let mut there = Vec::new();
    for f in followups.iter() {
        let id = followup_id(&f.text);
        if old.contains(&format!("**{id}**"))
            || new_lines
                .iter()
                .any(|l: &String| l.contains(&format!("**{id}**")))
        {
            there.push(id);
        } else {
            new_lines.push(followup_line(f, run_id, plan_title));
        }
    }
    if new_lines.is_empty() {
        return format!(
            "every follow-up is in {name} already ({}); nothing was written",
            there.join(", ")
        );
    }
    let lines: Vec<&str> = old.lines().collect();
    let text = match lines.iter().position(|l| l.trim() == SECTION) {
        Some(head) => {
            // The end of the section: the next heading of the same or a higher level, else the end of the file.
            let end = lines
                .iter()
                .enumerate()
                .skip(head + 1)
                .find(|(_, l)| l.starts_with("## ") || l.starts_with("# "))
                .map(|(i, _)| i)
                .unwrap_or(lines.len());
            let mut at = end;
            while at > head + 1 && lines[at - 1].trim().is_empty() {
                at -= 1;
            }
            let mut out: Vec<String> = lines[..at].iter().map(|l| l.to_string()).collect();
            out.extend(new_lines.iter().cloned());
            if end < lines.len() {
                out.push(String::new());
            }
            out.extend(lines[end..].iter().map(|l| l.to_string()));
            let mut t = out.join("\n");
            t.push('\n');
            t
        }
        None => {
            let mut t = old.clone();
            if !t.is_empty() && !t.ends_with('\n') {
                t.push('\n');
            }
            if !t.is_empty() {
                t.push('\n');
            }
            t.push_str(SECTION);
            t.push_str(
                "\n\nEach line is a bug, gap or follow-up in this project that a run's retro found in the run's timeline.\n\n",
            );
            t.push_str(&new_lines.join("\n"));
            t.push('\n');
            t
        }
    };
    if let Err(err) = std::fs::write(path, text) {
        return format!("{name} could not be written, so no follow-up was written: {err}");
    }
    let written: Vec<String> = followups
        .iter()
        .map(|f| followup_id(&f.text))
        .filter(|id| !there.contains(id))
        .collect();
    let mut said = format!("written to {name}: {}", written.join(", "));
    if !there.is_empty() {
        said.push_str(&format!("; there already: {}", there.join(", ")));
    }
    said
}

/// Where the follow-ups are written: the same file inside the run's copy while that copy still holds the run's work
/// (not applied, not thrown away, not gone), else `tasklist` in the project. The bool says it is the copy.
fn tasklist_target(db: &Db, run_id: &str, root: &Path, tasklist: &Path) -> Res<(PathBuf, bool)> {
    let open = report::copy_id(db, run_id)?
        .and_then(|id| crate::copy_first::load(&id))
        .filter(|s| {
            matches!(s.status.as_str(), "working" | "kept")
                && Path::new(&s.copy).join(crate::copy_first::MARKER).is_file()
        });
    Ok(match open {
        Some(s) => {
            let rel = tasklist
                .strip_prefix(root)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| PathBuf::from(TASKLIST));
            (Path::new(&s.copy).join(rel), true)
        }
        None => (tasklist.to_path_buf(), false),
    })
}

// --- the retro ---------------------------------------------------------------------------------------------------

/// The retro of an ended run, with the model's answer as it came (None: no model answered; `by` says who answered,
/// or why no one did). Runs once per run: when the run has had its retro, that retro is answered and nothing is
/// written. `root` is the project folder; `tasklist` the file the project's follow-ups go into; a proposed plan change gets its
/// Inbox card through `inbox`.
#[allow(clippy::too_many_arguments)]
pub fn run(
    db: &Db,
    inbox: &dyn Inbox,
    plan_id: i64,
    run_id: &str,
    root: &Path,
    tasklist: &Path,
    answer: Option<&str>,
    by: &str,
) -> Result<Retro, String> {
    if let Some(r) = load(db, run_id).map_err(e)? {
        return Ok(r);
    }
    ended(db, plan_id, run_id)?;
    let mut scenarios = mistakes(db, plan_id, run_id, root).map_err(e)?;
    let mut project = Vec::new();
    let mut not_taken = Vec::new();
    let read_by = match answer.map(|a| (a, parse(a))) {
        Some((_, Some(s))) => {
            take(
                db,
                plan_id,
                run_id,
                s,
                by,
                &mut scenarios,
                &mut project,
                &mut not_taken,
            )
            .map_err(e)?;
            by.to_string()
        }
        Some((a, None)) => format!(
            "the answer of {by} could not be read, so nothing was kept from it ({})",
            checks::tail(a.trim(), 200).replace('\n', " ")
        ),
        None => format!("no model read the timeline ({by}); only what the code proves was kept"),
    };
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    // A run that worked on a copy still holding its work: the follow-ups go into the copy's tasklist, so Apply brings
    // them over and the owner's folder stays as it is until then.
    let (target, in_copy) = tasklist_target(db, run_id, root, tasklist).map_err(e)?;
    let mut tasklist_said = write_followups(&target, &project, run_id, &plan.title);
    if in_copy && tasklist_said.starts_with("written to ") {
        tasklist_said.push_str(" (in the run's copy; Apply the copy brings it into the project)");
    }
    if project.iter().any(|p| p.kind == "plan_change") {
        for p in change::sync(db, inbox, plan_id, Some(run_id)).map_err(e)? {
            db::timeline_add(
                db,
                plan_id,
                Some(run_id),
                None,
                "runner",
                "inbox_failed",
                &p,
                &json!({}),
            )
            .map_err(e)?;
        }
    }
    let mut retro = Retro {
        run_id: run_id.into(),
        project,
        scenarios,
        not_taken,
        read_by,
        tasklist: tasklist_said,
        event_id: 0,
    };
    let reason = format!(
        "retro: {} project finding(s), {} runner mistake(s) kept in Jagnar as baseline scenarios; {}",
        retro.project.len(),
        retro.scenarios.len(),
        retro.tasklist
    );
    let data = serde_json::to_value(&retro).unwrap_or(Value::Null);
    retro.event_id = db::timeline_add(
        db,
        plan_id,
        Some(run_id),
        None,
        "runner",
        RETRO_EVENT,
        &reason,
        &data,
    )
    .map_err(e)?;
    Ok(retro)
}

/// The retro with the small model on the run's agent (Jagnar core's free models when it cannot answer). A model that
/// cannot answer keeps nothing of its own; what the code proves is kept all the same.
pub fn retro(
    iv: &Interviewer,
    inbox: &dyn Inbox,
    plan_id: i64,
    run_id: &str,
    root: &Path,
    tasklist: &Path,
) -> Result<Retro, String> {
    if let Some(r) = load(iv.db, run_id).map_err(e)? {
        return Ok(r);
    }
    ended(iv.db, plan_id, run_id)?;
    let found = mistakes(iv.db, plan_id, run_id, root).map_err(e)?;
    let p = prompt(iv.db, plan_id, run_id, &found).map_err(e)?;
    match super::handover::ask_small(iv.env, iv.setup, iv.reader, SYSTEM, TITLE, &p) {
        Ok((by, text, _)) => run(
            iv.db,
            inbox,
            plan_id,
            run_id,
            root,
            tasklist,
            Some(&text),
            &by,
        ),
        Err(err) => run(
            iv.db,
            inbox,
            plan_id,
            run_id,
            root,
            tasklist,
            None,
            &format!("no model: {err}"),
        ),
    }
}

/// The prompt the window asks the small model with (as it asks for the start form), or None when the run has had its
/// retro already.
pub fn window_prompt(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    root: &Path,
) -> Result<Option<String>, String> {
    if load(db, run_id).map_err(e)?.is_some() {
        return Ok(None);
    }
    ended(db, plan_id, run_id)?;
    let found = mistakes(db, plan_id, run_id, root).map_err(e)?;
    Ok(Some(format!(
        "{SYSTEM}\n\n{}",
        prompt(db, plan_id, run_id, &found).map_err(e)?
    )))
}

#[cfg(test)]
#[path = "retro_tests.rs"]
mod tests;
