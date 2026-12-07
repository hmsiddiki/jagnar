//! Steps as slices with requirements and checks (docs/RUNNER-V2.md section 3, "The step contract", and section 10b;
//! PLAN-RUNNER-V2 step 24). After the brief is agreed (`interview.rs`), the planner writes the plan's steps within it.
//!
//! - **The planner's prompt** (`planner_prompt`) asks for the step contract: a Goal written as a numbered list of
//!   requirements (the spec review checks them item by item), Done-when checks the runner runs itself, Allowed and
//!   Design only when needed, Needs and Model. Steps are thin end-to-end slices (form + storage + test together), not
//!   layers ("all the forms", then "all the storage"). There is no limit on the number of steps; bigger work is split
//!   into sub-steps (12a, 12b) with their own checks.
//! - **The code checks what it can prove** (`problems`): every step has a number of its own, a Goal with numbered
//!   requirements, and at least one Done-when check the runner can run (a command, a test command, a URL, a file); a
//!   step whose only checks are "eyes" is allowed and goes to the review list (section 3). A Done-when line that names
//!   nothing runnable, and a Needs that names no earlier step, are named too.
//! - **Layers are read by meaning** (`read_layers`). Whether a step is a slice or a layer is read by a model, never by a
//!   word list. The model only suggests: a finding is taken only when it names steps that are in the plan, with the
//!   layer and why it cannot prove itself alone; otherwise the timeline says it was not taken. An answer that cannot
//!   be read, or no model at all, is never guessed: nothing is kept and nothing is shown.
//! - **Rewritten before it is shown** (`write`). A plan with any problem goes back to the planner with every point
//!   named, and the whole plan is written again, as often as it takes (no count). Only a plan with none is kept: its
//!   steps, checks and Allowed lines become rows, and only then can the view or the start form show it. A rewrite that
//!   is a plan already refused is no progress: nothing is kept and the timeline says so, never a count.

use super::change::CHECK_KINDS;
use super::checks;
use super::db::{self, NewStep, Status, Step};
use super::import::{self, check_from_words, text_hash};
use super::interview::{self, Interviewer};
use crate::plan::planner;
use crate::plan::routing::AgentModel;
use crate::store::Db;
use serde_json::{Value, json};

/// The planner's plan was not taken; it is asked to write it again, with every problem named.
pub const REWRITE_EVENT: &str = "plan_rewrite_asked";
/// A layer the model found and the code took (it names steps in the plan).
pub const LAYER_EVENT: &str = "plan_layer_found";
/// A layer finding naming no step of the plan, or no layer and reason: not taken.
pub const NOT_TAKEN_EVENT: &str = "plan_layer_not_taken";
/// The planner wrote a plan already refused: no progress, nothing kept.
pub const SAME_EVENT: &str = "plan_rewrite_same";
/// The plan's steps were checked and kept.
pub const WRITTEN_EVENT: &str = "plan_steps_written";
/// Who an Allowed line the planner wrote comes from: a proposal for the start form (`startform.rs`), never a grant
/// before the owner signs it.
pub const PROPOSED_BY: &str = "planner";

/// The model's role when it reads a plan's steps for layers.
pub const LAYERS_SYSTEM: &str = "You read a plan's steps for one thing, by their meaning: is each step a thin \
end-to-end slice (one working piece through every layer it needs, for example a form, its storage and its test \
together, that can prove itself with its own checks), or a layer (one layer across several features, for example \"all \
the forms\", then \"all the storage\", that cannot prove itself until a later step is built)? Answer with JSON only: \
{\"layers\": [{\"steps\": [\"<step number>\"], \"layer\": \"<the layer these steps build>\", \"why\": \"<why it cannot \
prove itself alone>\", \"slices\": \"<the thin end-to-end slices it should become>\"}]}, with an empty list when every \
step is a slice. Never guess: name a step only when it clearly builds a layer.";

const PLAN_TEXT: usize = 12000;

/// The planner's prompt for a plan's steps: the step contract, as thin end-to-end slices. `request` carries the
/// owner's request and the agreed brief (`interview::steps_prompt`).
pub fn planner_prompt(request: &str, models: &[AgentModel]) -> String {
    let ids = models
        .iter()
        .map(|m| m.id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    [
        "Plan the following work for this project. You are the planner: read the code as much as you need (read-only),".to_string(),
        "then answer with the plan only, as steps inside one ```tasklist block. Do not change any file.".into(),
        String::new(),
        "Request:".into(),
        request.trim().to_string(),
        String::new(),
        "Format of each step (Jagnar reads exactly this):".into(),
        "```tasklist".into(),
        "- [ ] **1. Short step title**".into(),
        "  - Goal: what the step must achieve, in one sentence.".into(),
        "    1. One requirement: one thing that is true when the step is done.".into(),
        "    2. The next requirement.".into(),
        "  - Done when: `<a command the runner runs>` passes with at least <n> tests".into(),
        "  - Done when: GET <url> contains \"<text>\"".into(),
        "  - Done when: file `<path>` exists".into(),
        "  - Design: <a design note for this step on top of the brief, only when needed>".into(),
        "  - Allowed: <something this step needs beyond the plan's grants, only when needed>".into(),
        "  - Needs: <numbers of the earlier steps it builds on>".into(),
        "  - Model: <model id>".into(),
        "```".into(),
        String::new(),
        "Rules:".into(),
        "- Thin end-to-end slices: each step is one working piece through every layer it needs (the form, its storage and \
         its test together), never a layer (\"all the forms\", then \"all the storage\"). A slice proves itself with its own \
         checks; a layer cannot until the last one is built."
            .into(),
        "- Each step's goal is a numbered list of requirements under its Goal line; each requirement is one thing a \
         review can check."
            .into(),
        "- Each step has at least one Done when line the runner runs itself: a command in backticks (a test command with \
         \"at least <n> tests\"), a URL (GET <url> contains \"<text>\") or file `<path>` exists. Only for what can only \
         be seen, add \"Done when: eyes: <what to look at>\"; a step with only eyes checks goes to the owner's review list."
            .into(),
        "- Size: one clear line of work per step. Split bigger work into sub-steps (12a, 12b), each with its own checks. \
         There is no limit on the number of steps."
            .into(),
        "- Each step leaves the project working; tests go in the same step as the code they test.".into(),
        "- Stay within the brief: its design is settled; do not ask about it or route around it.".into(),
        format!("- Choose a model per step from: {ids} (strongest first). Use the strongest for money, security and hard design; a mid model for normal coding; the smallest for docs and small edits."),
        "- Number the steps from 1, in order; Needs name earlier steps only.".into(),
    ]
    .join("\n")
}

/// A step as the planner proposed it, read from its answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proposed {
    pub number: String,
    pub title: String,
    pub note: String,
    pub goal: String,
    pub requirements: Vec<String>,
    pub design: Vec<String>,
    pub details: Vec<String>,
    /// The Done-when lines as checks: (kind, spec), the planner's words kept in `spec.text`.
    pub checks: Vec<(String, Value)>,
    /// Allowed lines in the planner's words (made into structured grants by the start form).
    pub allowed: Vec<String>,
    pub needs: Vec<String>,
    pub model: String,
}

/// A Done-when line as a check: "eyes: ..." goes to the review list; everything else is read as the import reads it.
pub fn check_of(words: &str) -> (String, Value) {
    let t = words.trim();
    let lower = t.to_lowercase();
    if let Some(rest) = lower.strip_prefix("eyes:")
        && !rest.trim().is_empty()
    {
        return ("eyes".into(), json!({"text": t}));
    }
    check_from_words(t)
}

/// The planner's answer as its steps block and the steps in it.
pub fn parse(answer: &str) -> (String, Vec<Proposed>) {
    let e = planner::extract_steps(answer);
    let steps = e
        .steps
        .iter()
        .map(|s| {
            let parts = import::split_details(&s.details);
            Proposed {
                number: s.number.clone().unwrap_or_default(),
                title: s.title.trim().to_string(),
                note: s.note.trim().to_string(),
                goal: parts.goal,
                requirements: parts.requirements,
                design: parts.design,
                details: parts
                    .details
                    .into_iter()
                    .filter(|d| !d.trim().is_empty())
                    .collect(),
                checks: parts.checks.iter().map(|c| check_of(c)).collect(),
                allowed: parts.allowed,
                needs: s.needs.clone(),
                model: s.model.clone().unwrap_or_default(),
            }
        })
        .collect();
    (e.block, steps)
}

fn runnable(kind: &str) -> bool {
    CHECK_KINDS.contains(&kind)
}

/// What the code can prove is wrong with the proposed steps, each point in plain words. Empty: nothing.
pub fn problems(steps: &[Proposed]) -> Vec<String> {
    let mut out = Vec::new();
    if steps.is_empty() {
        out.push("the answer has no steps in a ```tasklist block".to_string());
        return out;
    }
    let mut seen: Vec<&str> = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let name = if s.number.is_empty() {
            format!("step \"{}\"", s.title)
        } else {
            format!("step {}", s.number)
        };
        if s.number.is_empty() {
            out.push(format!("{name} has no number"));
        } else if seen.contains(&s.number.as_str()) {
            out.push(format!("{name} has the number of an earlier step"));
        }
        if s.goal.is_empty() {
            out.push(format!("{name} has no Goal line"));
        }
        if s.requirements.is_empty() {
            out.push(format!(
                "{name} has no numbered requirements (lines \"1. ...\", \"2. ...\" under its Goal)"
            ));
        }
        let kinds: Vec<&str> = s.checks.iter().map(|(k, _)| k.as_str()).collect();
        if !kinds.iter().any(|k| runnable(k) || *k == "eyes") {
            out.push(format!(
                "{name} has no Done when check the runner can run itself (a command in backticks, a test command with at \
                 least <n> tests, a URL or a file)"
            ));
        }
        for (k, spec) in &s.checks {
            if !runnable(k) && k != "eyes" {
                out.push(format!(
                    "{name}: \"Done when: {}\" names nothing the runner can run",
                    spec["text"].as_str().unwrap_or("")
                ));
            }
        }
        for n in &s.needs {
            let n = n.trim();
            if n == s.number {
                out.push(format!("{name} needs itself"));
            } else if !steps[..i].iter().any(|e| e.number == n) {
                out.push(format!(
                    "{name} needs {n}, which is not an earlier step of the plan"
                ));
            }
        }
        seen.push(&s.number);
    }
    out
}

/// One layer the model found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub steps: Vec<String>,
    pub layer: String,
    pub why: String,
    pub slices: String,
}

/// The model's reading of the steps for layers. None when it cannot be read.
pub fn parse_layers(answer: &str) -> Option<Vec<Layer>> {
    let v = crate::plan::js::json_in(answer)?;
    let list = v.get("layers")?.as_array()?;
    let text = |l: &Value, k: &str| {
        l[k].as_str()
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for l in list {
        let steps = match &l["steps"] {
            Value::Array(a) => a
                .iter()
                .filter_map(|n| match n {
                    Value::String(s) => Some(s.trim().to_string()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .filter(|n| !n.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        out.push(Layer {
            steps,
            layer: text(l, "layer"),
            why: text(l, "why"),
            slices: text(l, "slices"),
        });
    }
    Some(out)
}

fn note(db: &Db, plan_id: i64, event: &str, reason: &str, data: Value) -> Result<(), String> {
    db::timeline_add(db, plan_id, None, None, "runner", event, reason, &data)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Reads the steps for layers by meaning: each finding the code can tie to steps of the plan is a problem to fix;
/// one that names no step of the plan, or no layer and reason, is not taken. Err when no model could read them or its
/// answer cannot be read: never guessed.
pub fn read_layers(
    iv: &Interviewer,
    plan_id: i64,
    block: &str,
    steps: &[Proposed],
) -> Result<Vec<String>, String> {
    let prompt = format!(
        "The plan's steps:\n```tasklist\n{}\n```\n",
        checks::tail(block, PLAN_TEXT)
    );
    let (by, read) = match super::handover::ask_small(
        iv.env,
        iv.setup,
        iv.reader,
        LAYERS_SYSTEM,
        "Plan: reading the steps for slices",
        &prompt,
    ) {
        Ok((by, t, _)) => (by, parse_layers(&t)),
        Err(err) => (format!("no model ({err})"), None),
    };
    let Some(found) = read else {
        return Err(format!(
            "The plan's steps could not be read for slices (by {by}); nothing was kept and nothing is shown. Ask for the \
             steps again."
        ));
    };
    let mut out = Vec::new();
    for l in found {
        let unknown: Vec<&String> = l
            .steps
            .iter()
            .filter(|n| !steps.iter().any(|s| s.number == **n))
            .collect();
        if l.steps.is_empty() || !unknown.is_empty() || l.layer.is_empty() || l.why.is_empty() {
            let why = if l.steps.is_empty() {
                "it names no step".to_string()
            } else if !unknown.is_empty() {
                format!(
                    "the plan has no step {}",
                    unknown
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else {
                "it names no layer or no reason".to_string()
            };
            note(
                iv.db,
                plan_id,
                NOT_TAKEN_EVENT,
                &format!("a layer finding was not taken: {why} (by {by})"),
                json!({"steps": l.steps, "layer": l.layer, "why": l.why, "by": by}),
            )?;
            continue;
        }
        let which = if l.steps.len() == 1 {
            format!("step {} builds", l.steps[0])
        } else {
            format!("steps {} build", l.steps.join(", "))
        };
        let mut p = format!(
            "{which} a layer ({}), not a slice: {}",
            l.layer,
            l.why.trim_end_matches('.')
        );
        if !l.slices.is_empty() {
            p.push_str(&format!(
                "; write them as thin end-to-end slices instead: {}",
                l.slices
            ));
        }
        note(
            iv.db,
            plan_id,
            LAYER_EVENT,
            &p,
            json!({"steps": l.steps, "layer": l.layer, "why": l.why, "slices": l.slices, "by": by}),
        )?;
        out.push(p);
    }
    Ok(out)
}

/// The prompt for writing the plan again: the planner's prompt, the plan not taken and every point to fix.
pub fn rewrite_prompt(base: &str, block: &str, problems: &[String]) -> String {
    let list = problems
        .iter()
        .map(|p| format!("- {p}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{base}\n\nYour plan before was not taken:\n```tasklist\n{}\n```\nWhy it was not taken:\n{list}\n\nWrite the whole \
         plan again in the same format, fixing every point: thin end-to-end slices, a numbered list of requirements per \
         step, and at least one Done when check per step the runner runs itself.",
        checks::tail(block, PLAN_TEXT)
    )
}

fn fingerprint(block: &str) -> String {
    text_hash(
        &block
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
    )
}

/// Writes the plan's steps within its agreed brief: asks the planner (read-only), checks the steps (the code's
/// proof, then the layer reading), and asks again with every problem named until the plan has none, with no count.
/// Only then are the steps kept (with their checks and Allowed lines) and returned, for the view and the start form
/// to show. A planner or reader that cannot answer, or a rewrite already refused, keeps nothing.
pub fn write(iv: &Interviewer, plan_id: i64, models: &[AgentModel]) -> Result<Vec<Step>, String> {
    let db = iv.db;
    let base = interview::steps_prompt(db, plan_id, models)?;
    if !db::steps(db, plan_id)
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err(
            "The plan has steps already; a change to them goes through the plan's chat.".into(),
        );
    }
    let mut refused: Vec<String> = Vec::new();
    let mut prompt = base.clone();
    let mut title = "Plan: writing the steps";
    loop {
        let answer = interview::ask_plan_agent(iv, "", title, &prompt).map_err(|err| {
            format!("The planner could not write the steps: {err}; nothing was kept.")
        })?;
        let (block, steps) = parse(&answer);
        let fp = fingerprint(&block);
        if refused.contains(&fp) {
            note(
                db,
                plan_id,
                SAME_EVENT,
                "the planner wrote a plan already refused again: no progress; nothing was kept",
                json!({"block": block}),
            )?;
            return Err("The planner wrote a plan that was already refused again, so nothing was kept or shown. Ask for \
                        the steps again (another model may write them)."
                .into());
        }
        let mut found = problems(&steps);
        if !steps.is_empty() {
            found.extend(read_layers(iv, plan_id, &block, &steps)?);
        }
        if found.is_empty() {
            return keep(db, plan_id, &steps);
        }
        note(
            db,
            plan_id,
            REWRITE_EVENT,
            &format!(
                "the plan was not taken and is written again: {}",
                found.join("; ")
            ),
            json!({"problems": found, "block": block}),
        )?;
        refused.push(fp);
        prompt = rewrite_prompt(&base, &block, &found);
        title = "Plan: writing the steps again";
    }
}

/// Keeps the checked steps as rows: each with its goal and numbered requirements, its checks and its Allowed lines.
fn keep(db: &Db, plan_id: i64, steps: &[Proposed]) -> Result<Vec<Step>, String> {
    let e = |err: rusqlite::Error| err.to_string();
    let mut kept = Vec::new();
    for p in steps {
        let parent_id = match import::parent_number(&p.number) {
            Some(n) => db::step_by_number(db, plan_id, n).map_err(e)?.map(|s| s.id),
            None => None,
        };
        let step = db::step_add(
            db,
            plan_id,
            &NewStep {
                number: p.number.clone(),
                title: p.title.clone(),
                note: p.note.clone(),
                status: Some(Status::Open),
                goal: p.goal.clone(),
                requirements: p.requirements.clone(),
                design: p.design.join("\n"),
                details: p.details.clone(),
                model: p.model.clone(),
                needs: p.needs.iter().map(|n| n.trim().to_string()).collect(),
                parent_id,
                ..Default::default()
            },
        )
        .map_err(e)?;
        for (kind, spec) in &p.checks {
            db::check_add(db, plan_id, Some(step.id), kind, spec).map_err(e)?;
        }
        for words in &p.allowed {
            db::grant_add(
                db,
                plan_id,
                &db::NewGrant {
                    step_id: Some(step.id),
                    target_kind: "words",
                    target: words,
                    action: "",
                    granted_by: PROPOSED_BY,
                    why: "Allowed line the planner proposed",
                },
            )
            .map_err(e)?;
        }
        kept.push(step);
    }
    let numbers: Vec<&str> = kept.iter().map(|s| s.number.as_str()).collect();
    note(
        db,
        plan_id,
        WRITTEN_EVENT,
        &format!(
            "the plan's steps were checked and kept: {}",
            numbers.join(", ")
        ),
        json!({"steps": numbers}),
    )?;
    db::steps(db, plan_id).map_err(e)
}

#[cfg(test)]
#[path = "slices_tests.rs"]
mod tests;
