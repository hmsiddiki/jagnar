//! The start form (docs/RUNNER-V2.md section 9, "Granted (asked once, in the start form)", and section 3; PLAN-RUNNER-V2
//! step 25). The check before the run (`preflight.rs`, kept for v1) for a v2 plan: it reads the brief and every open
//! step and proposes what the run will need from the owner, so the owner answers **one form, once**, and the run then
//! goes on alone.
//!
//! - **Proposed** (`propose`, or `prompt` + `take` when the window asks the agent itself). The plan agent (a read-only
//!   planner session) proposes structured grants (target + action: paths outside the project, hosts with write access,
//!   services to restart, databases, deploys), logins and secrets the steps cannot run without, and a real check for
//!   each step that has none the runner can run (a v1 `Validate:` line that could not be read). The steps' own Allowed
//!   lines (kept as the planner's words by `slices.rs`) are read into structured grants by code too. The code decides
//!   what is shown: the gate reads every proposed grant first, and what it already allows is not asked (reading,
//!   writing inside the project, read-only checks to the plan's hosts); what no grant can open during a run is shown
//!   as such, never as a question; a secret or login the project already has is not asked; a check must be one the
//!   runner can run, for a step that has none. An answer that cannot be read, or no model, keeps nothing (never
//!   guessed). The proposals are rows in `v2_start_items`, never grants before the owner signs.
//! - **Talked about before signing** (`chat_prompt` + `chat_take`, step 66). The owner talks about the items in a chat
//!   on the card; the plan agent answers and proposes changes (reword, drop, add, change an item's answers), which are
//!   held until the model judges that the owner agreed in the chat.
//! - **Signed once** (`sign`). Every item has the owner's answer (yes or no; a login or secret given or skipped) or
//!   nothing is written. Then every answer is a row: a grant in `v2_grants` (for the whole plan: an answer covers its
//!   whole kind for the whole plan), a check in `v2_checks`, a secret's name as a `secret-ref` fact. A secret's value
//!   goes to the credential store only (`put`), never the database, the timeline or a model. The form is signed once:
//!   a change after that goes through the plan's chat.
//! - **Nothing in it is asked again** (`answered_before`). A grant the owner said no to, or a secret given or skipped
//!   in the form, is answered from the form when a step asks for it again (`grant_request`, `step_blocked`): no
//!   Inbox question, the timeline says so. A proposed form that is not signed yet holds the run (`waits`).
//!
//! No counters anywhere.

use super::change::CHECK_KINDS;
use super::commands::{Action, Kind, Op};
use super::db::{self, Grant, NewGrant, Res, Status, Step};
use super::grants::{Decision, Gate, grants_from_words};
use super::import;
use super::interview::{self, Interviewer};
use super::slices;
use super::view;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The form was proposed (its items written, waiting for the owner).
pub const PROPOSED_EVENT: &str = "start_form_proposed";
/// A proposal the code did not take (an unknown step, a check the runner cannot run, a bad name), with why.
pub const NOT_TAKEN_EVENT: &str = "start_form_not_taken";
/// A proposed grant the gate already allows: not asked.
pub const ALLOWED_EVENT: &str = "start_form_already_allowed";
/// A secret or login the project already has: not asked.
pub const KNOWN_EVENT: &str = "start_form_known";
/// The plan agent's answer could not be read (or no model answered): nothing kept.
pub const UNREADABLE_EVENT: &str = "start_form_unreadable";
/// The owner signed the form.
pub const SIGNED_EVENT: &str = "start_form_signed";
/// A step asked again for something the form answered: answered from the form, no question.
pub const ANSWERED_BEFORE_EVENT: &str = "start_form_answered_before";
/// The run waits until the proposed form is signed.
pub const WAITS_EVENT: &str = "run_waits_for_start_form";

/// The kinds of item in the form. `never` is shown, never asked: no grant can open it during a run.
pub const KINDS: &[&str] = &["grant", "login", "secret", "choice", "check", "never"];

/// The plan agent's role when it proposes the start form (tests find its question by these words).
pub const SYSTEM: &str = "You are the plan agent. Before an unattended run of a plan, read its brief and every open \
step below (and the files they will change, read-only; change nothing) and propose what the run will need from the \
owner, so the owner answers one start form once and is never asked again during the run. Propose: grants for what the \
steps must do beyond the project folder (a path outside the project, a host they write to or deploy to, a service they \
restart, a database they change, a program outside the project they run), each as a target and an action; logins and \
secrets the steps cannot run without (a secret is only a credential, token or key, never a plain choice); choices, \
each a plain question only the owner can settle that is not secret, with the options when there are a few. Sort every \
choice in two: a design detail any builder could pick and that is easy to change later (the currency sign, which date \
format, sample or placeholder content, which file holds the data, where a contact form sends in a test, names, colours, \
layout) is left to the steps: give it left_to_steps true and a default, the one answer the step will use, so the owner \
sees it and may still answer; ask a real question (left_to_steps false, no default) only for what is hard to undo or \
what only the owner can know (accounts, money, sending to real people, real-world facts, a contradiction between the \
plan and its tests); and one real check for each step listed as having no check the runner can run, and one for each Done when line \
listed in plain words that a command, a URL or a file can prove (\"the webhook answered 200 to one real post\" is a \
command that posts once and prints the answer code, with contains 200 and sends true), with replaces: that line. \
For a step only the owner can do, propose exactly one choice with owner_step true, the step in steps, and the three \
ways as options (leave it open after the run's prep, skip it, do it) with their modes. Not a grant (always allowed): reading anything, writing inside the project, the project's own tests, builds and \
scripts, read-only checks to hosts the plan names, starting a test server inside the project on a free port \
and stopping it, stopping any process the run started itself (the run works on its own copy of the project and \
database and stops the servers a step leaves running). Never propose anything about servers the run starts or \
processes it stops. A secret or login the project already has (listed below) is not \
asked. A value the project already holds in its files (a key in a theme or config file, a site URL in config) is \
proposed with found_in, the file that holds it, so the owner can pick that one; never copy the value itself. Never \
guess: name only what a step clearly needs, and say why in plain words (what the step does with it). Answer with JSON only: \
{\"grants\": [{\"step\": \"<the step number, or empty for the whole plan>\", \"kind\": \"path | host | url | service | \
database | repo | container | process | package | program\", \"target\": \"<the path, host, service, ...>\", \"host\": \
\"<the machine it is on, when not this one>\", \"action\": \"read | run | write | restart | stop | deploy | delete\", \
\"why\": \"...\"}], \"logins\": [{\"name\": \"<an environment name, for example SHOP_ADMIN>\", \"site\": \"<where it \
signs in>\", \"what\": \"<what it is, in plain words>\", \"steps\": [\"<step number>\"], \"why\": \"...\", \"found_in\": \"<the project file that already holds it, or empty>\"}], \"secrets\": \
[{\"name\": \"<ENV_NAME>\", \"what\": \"<what it is, in plain words>\", \"example\": \"<an example, never a real value>\", \
\"steps\": [\"<step number>\"], \"why\": \"...\", \"found_in\": \"<the project file that already holds it, or empty>\"}], \"choices\": [{\"question\": \"<the plain \
question for the owner>\", \"options\": [\"<an offered answer>\"], \"steps\": [\"<step number>\"], \"why\": \"...\", \
\"left_to_steps\": <true for an easy-to-change design detail a step may decide>, \"default\": \"<for a left_to_steps \
choice, the answer the step will use>\", \"owner_step\": <true only for a step that only the owner can do (a live test, an account, a signature)>, \"modes\": [\"<for \
an owner_step choice, one for each option, what that option means: leave_open (the run does the prep the owner \
named, then the step waits for the owner), skip (the run does not touch the step) or do_it (the run does the whole step); \
empty for an option that is none of these>\"]}], \
\"checks\": [{\"step\": \"<step number>\", \"check\": \"<one Done when \
line: a command in backticks (a test command with at least <n> tests), GET <url> contains \\\"<text>\\\", or file \
`<path>` exists; a command line may end with: contains \\\"<text its output must have>\\\">\", \"replaces\": \"<the plain-words \
Done when line it makes runnable, exactly as listed; empty for a new check>\", \"sends\": <true when every run of the check sends or posts something real outside the \
project (a message, an email, an order), so the runner runs it once>, \"why\": \"...\"}]}, with empty lists when \
nothing is needed.";

const MEMORY_TEXT: usize = 6000;

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

/// What is known when the form is proposed.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// The project folder (or the copy): the gate reads every proposed grant against it.
    pub root: PathBuf,
    /// The names of the project's secrets (never their values).
    pub secrets: Vec<String>,
    /// The project memory, one line per entry.
    pub memory: Vec<String>,
}

/// One item of the form, as the window shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    /// grant / login / secret / check / never
    pub kind: String,
    /// The step it was proposed for ("" for the whole plan).
    pub step: String,
    /// Every step that needs it.
    pub steps: Vec<String>,
    /// What it is, in plain words.
    pub words: String,
    pub why: String,
    /// allowed (the step's Allowed line) / planner
    pub source: String,
    pub body: Value,
    /// The secret names the form asks a value for (a login: its user and password).
    pub secrets: Vec<String>,
    /// The owner's answer once signed: yes / no, given / skip ("" before; a never item has none).
    pub answer: String,
    #[serde(skip)]
    pub step_id: Option<i64>,
}

/// A step as the form shows it: the parts the planner proposed (section 3).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepView {
    pub number: String,
    pub title: String,
    pub goal: String,
    pub requirements: Vec<String>,
    pub design: String,
    pub checks: Vec<String>,
    pub allowed: Vec<String>,
    /// Whether the step has a check the runner runs itself (else only eyes, or none yet).
    pub runnable: bool,
}

/// The plan's start form.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub plan_id: i64,
    /// proposed / signed
    pub status: String,
    pub signed_at: Option<i64>,
    pub items: Vec<Item>,
    pub steps: Vec<StepView>,
    /// Step 66: the chat about the form since it was proposed, oldest first.
    pub chat: Vec<ChatLine>,
    /// The changes the plan agent proposed in the chat that wait for the owner's yes there, in plain words.
    pub held: Vec<String>,
    /// F26: the items still unanswered whose steps are all outside the run's chosen steps ("For later steps"): they
    /// need no answer now and are not counted as answered or skipped.
    pub later: Vec<i64>,
}

/// The steps the run is limited to (the window's "Steps" range or "Only this one step"). Empty: the whole plan. A
/// sub-step goes with its parent, as in the runner (`RunConfig::covers`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope {
    pub ranges: Vec<(u64, u64)>,
    /// Only this step number (an empty one: no step, so nothing is chosen).
    pub only_step: Option<String>,
}

impl Scope {
    /// From the window's range text ("1-2, 5") and the start step of an "Only this one step" run.
    pub fn new(ranges: Option<&str>, only_step: Option<&str>) -> Scope {
        Scope {
            ranges: crate::plan::runner::parse_ranges(ranges).ranges,
            only_step: only_step.map(str::to_string),
        }
    }

    fn limited(&self) -> bool {
        self.only_step.is_some() || !self.ranges.is_empty()
    }

    fn covers_number(&self, number: &str, steps: &[Step]) -> bool {
        if !self.limited() {
            return true;
        }
        let chosen = |n: &str| match &self.only_step {
            Some(one) => n == one,
            None => crate::plan::runner::in_ranges(Some(n), &self.ranges),
        };
        let parent = steps
            .iter()
            .find(|s| s.number == number)
            .and_then(|s| s.parent_id)
            .and_then(|p| steps.iter().find(|s| s.id == p));
        chosen(number) || parent.is_some_and(|p| chosen(&p.number))
    }

    /// Whether the run reaches the item: it has no step, or at least one of its steps is chosen.
    fn reaches(&self, item: &Item, steps: &[Step]) -> bool {
        let mut numbers: Vec<&String> = item.steps.iter().collect();
        if numbers.is_empty() && !item.step.is_empty() {
            numbers.push(&item.step);
        }
        numbers.is_empty() || numbers.iter().any(|n| self.covers_number(n, steps))
    }
}

/// Items the owner answers: a "never" item is only shown, an answered one is never asked again.
fn unanswered(i: &Item) -> bool {
    i.kind != "never" && i.answer.is_empty() && !left_to_steps(i)
}

/// A choice the owner may leave to the steps: it never blocks the form, and its default goes to the steps as a decision.
pub fn left_to_steps(i: &Item) -> bool {
    i.kind == "choice"
        && i.body["left_to_steps"].as_bool() == Some(true)
        && !i.body["default"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .is_empty()
}

/// One line of the start form's chat.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLine {
    /// owner / agent
    pub who: String,
    pub words: String,
}

/// The owner's answer to one item. `values` holds a given secret's value by its name, only on its way to the
/// credential store (no Debug, so it is never printed).
#[derive(Clone, Default, Deserialize)]
pub struct Answer {
    pub id: i64,
    pub answer: String,
    /// An owner-step choice's meaning for the run (leave_open / skip / do_it), when the window already has it: from the
    /// option picked, or from the reader of the owner's own words (`mode_prompt`, `mode_take`).
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

// --- reading the plan ------------------------------------------------------------------------------------------------

/// The steps the run may still work (not done, dropped or archived), in the plan's order.
fn open_steps(db: &Db, plan_id: i64) -> Res<Vec<Step>> {
    Ok(db::steps(db, plan_id)?
        .into_iter()
        .filter(|s| {
            !s.archived && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
        })
        .collect())
}

/// The step's Allowed lines the planner proposed (words, waiting for the form).
fn allowed_words(db: &Db, plan_id: i64, step: &Step) -> Res<Vec<String>> {
    Ok(db::grants_for(db, plan_id, Some(step.id))?
        .into_iter()
        .filter(|g| g.step_id == Some(step.id) && g.target_kind == "words")
        .map(|g| g.target)
        .collect())
}

/// Whether a step has a check the runner runs itself, or eyes only (the review list): either needs no new check.
fn has_check(db: &Db, plan_id: i64, step: &Step) -> Res<(bool, bool)> {
    let checks = db::checks(db, plan_id, Some(step.id))?;
    let runnable = checks
        .iter()
        .any(|c| CHECK_KINDS.contains(&c.kind.as_str()));
    let eyes = checks.iter().any(|c| c.kind == "eyes");
    Ok((runnable, eyes))
}

fn step_views(db: &Db, plan_id: i64) -> Res<Vec<StepView>> {
    let mut out = Vec::new();
    for s in open_steps(db, plan_id)? {
        let checks = db::checks(db, plan_id, Some(s.id))?;
        out.push(StepView {
            number: s.number.clone(),
            title: s.title.clone(),
            goal: s.goal.clone(),
            requirements: s.requirements.clone(),
            design: s.design.clone(),
            checks: checks.iter().map(view::check_words).collect(),
            allowed: allowed_words(db, plan_id, &s)?,
            runnable: checks
                .iter()
                .any(|c| CHECK_KINDS.contains(&c.kind.as_str())),
        });
    }
    Ok(out)
}

// --- the form's rows -------------------------------------------------------------------------------------------------

fn status(db: &Db, plan_id: i64) -> Res<Option<(String, Option<i64>)>> {
    db.conn()
        .query_row(
            "SELECT status, signed_at FROM v2_start_forms WHERE plan_id = ?1",
            [plan_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
}

/// Whether the plan's start form was signed.
pub fn signed(db: &Db, plan_id: i64) -> Res<bool> {
    Ok(status(db, plan_id)?.is_some_and(|(s, _)| s == "signed"))
}

fn names_of(body: &Value) -> Vec<String> {
    body["names"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// One row of `v2_start_items`: id, step id, kind, body, why, source, answer.
type ItemRow = (i64, Option<i64>, String, String, String, String, String);

fn items(db: &Db, plan_id: i64) -> Res<Vec<Item>> {
    let rows: Vec<ItemRow> = {
        let c = db.conn();
        let mut st = c.prepare(
            "SELECT id, step_id, kind, body, why, source, answer FROM v2_start_items WHERE plan_id = ?1 ORDER BY id",
        )?;
        st.query_map([plan_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<Res<Vec<_>>>()?
    };
    let steps = db::steps(db, plan_id)?;
    Ok(rows
        .into_iter()
        .map(|(id, step_id, kind, body, why, source, answer)| {
            let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let number = |sid: Option<i64>| {
                steps
                    .iter()
                    .find(|s| Some(s.id) == sid)
                    .map(|s| s.number.clone())
                    .unwrap_or_default()
            };
            let all: Vec<String> = body["steps"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|n| n.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Item {
                id,
                step: number(step_id),
                steps: all,
                words: body["words"].as_str().unwrap_or_default().to_string(),
                why,
                source,
                secrets: names_of(&body),
                kind,
                body,
                answer,
                step_id,
            }
        })
        .collect())
}

/// The plan's start form, when one was proposed (for the whole plan).
pub fn form(db: &Db, plan_id: i64) -> Res<Option<Form>> {
    form_scoped(db, plan_id, &Scope::default())
}

/// The form for a run limited to `scope`: items only for later steps are listed in `later`; a signed form that still
/// has an unanswered item the run reaches reads as proposed again (the window shows only the unanswered ones).
pub fn form_scoped(db: &Db, plan_id: i64, scope: &Scope) -> Res<Option<Form>> {
    let Some((mut status, signed_at)) = status(db, plan_id)? else {
        return Ok(None);
    };
    let items = items(db, plan_id)?;
    let steps = db::steps(db, plan_id)?;
    let later: Vec<i64> = items
        .iter()
        .filter(|i| i.answer.is_empty() && !scope.reaches(i, &steps))
        .map(|i| i.id)
        .collect();
    if status == "signed"
        && items
            .iter()
            .any(|i| unanswered(i) && !later.contains(&i.id))
    {
        status = "proposed".into();
    }
    Ok(Some(Form {
        plan_id,
        status,
        signed_at,
        later,
        items,
        steps: step_views(db, plan_id)?,
        chat: chat_lines(db, plan_id)?
            .into_iter()
            .map(|(line, _)| line)
            .collect(),
        held: held(db, plan_id)?.iter().map(|c| text(c, "said")).collect(),
    }))
}

fn note(
    db: &Db,
    plan_id: i64,
    actor: &str,
    event: &str,
    reason: &str,
    data: Value,
) -> Result<(), String> {
    db::timeline_add(db, plan_id, None, None, actor, event, reason, &data)
        .map(|_| ())
        .map_err(e)
}

// --- proposing -------------------------------------------------------------------------------------------------------

/// The plan agent's question: the brief, every open step with its parts, the steps that need a check, the secrets the
/// project has (names only) and its memory. A signed form is not proposed again.
pub fn prompt(db: &Db, plan_id: i64, known: &Known) -> Result<String, String> {
    if signed(db, plan_id).map_err(e)? {
        return Err("The start form was signed; nothing in it is asked again. A change goes through the plan's chat.".into());
    }
    Ok(format!(
        "{SYSTEM}\n\n{}",
        plan_lines(db, plan_id, known)?.join("\n")
    ))
}

/// What the plan agent reads about the plan: the brief, every open step with its parts, the steps that need a check,
/// the secrets the project has (names only) and its memory.
fn plan_lines(db: &Db, plan_id: i64, known: &Known) -> Result<Vec<String>, String> {
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    let steps = open_steps(db, plan_id).map_err(e)?;
    if steps.is_empty() {
        return Err("The plan has no open steps, so there is nothing for a start form.".into());
    }
    let brief = if plan.brief == db::Brief::default() {
        "(none was agreed: the plan was imported)".to_string()
    } else {
        interview::brief_text(&plan.brief)
    };
    let mut lines = vec![
        format!("The plan: {} ({})", plan.title, plan.file),
        String::new(),
        "The brief:".into(),
        brief,
    ];
    lines.extend([String::new(), "The open steps:".into()]);
    let mut no_check = Vec::new();
    let mut words_lines: Vec<String> = Vec::new();
    for s in &steps {
        lines.push(format!("- {}. {}", s.number, s.title));
        if !s.goal.is_empty() {
            lines.push(format!("  Goal: {}", s.goal));
        }
        for (i, r) in s.requirements.iter().enumerate() {
            lines.push(format!("    {}. {r}", i + 1));
        }
        if !s.design.is_empty() {
            lines.push(format!("  Design: {}", s.design));
        }
        for c in db::checks(db, plan_id, Some(s.id)).map_err(e)? {
            lines.push(format!("  Done when: {}", view::check_words(&c)));
            if c.kind == "words" {
                words_lines.push(format!("step {}: \"{}\"", s.number, view::check_words(&c)));
            }
        }
        for a in allowed_words(db, plan_id, s).map_err(e)? {
            lines.push(format!("  Allowed: {a}"));
        }
        lines.extend(s.details.iter().map(|d| format!("  {d}")));
        if !s.needs.is_empty() {
            lines.push(format!("  Needs: {}", s.needs.join(", ")));
        }
        let (runnable, eyes) = has_check(db, plan_id, s).map_err(e)?;
        if !runnable && !eyes {
            no_check.push(s.number.clone());
        }
    }
    lines.push(String::new());
    // Step (6): a Done when line in plain words is made runnable when something the runner can run proves it.
    lines.push(if words_lines.is_empty() {
        "Done when lines in plain words the runner cannot run yet: none.".to_string()
    } else {
        format!(
            "Done when lines in plain words the runner cannot run yet (propose a check for each one a command, a URL \
             or a file can prove, with replaces: the line as written here; leave out a line nothing can prove): {}.",
            words_lines.join("; ")
        )
    });
    lines.push(if no_check.is_empty() {
        "Steps with no check the runner can run: none.".to_string()
    } else {
        format!(
            "Steps with no check the runner can run (propose one real check each): {}.",
            no_check.join(", ")
        )
    });
    lines.push(if known.secrets.is_empty() {
        "Secrets and logins the project already has: none.".to_string()
    } else {
        format!(
            "Secrets and logins the project already has (names only; never asked again): {}.",
            known.secrets.join(", ")
        )
    });
    if known.memory.is_empty() {
        lines.push("The project memory is empty.".into());
    } else {
        let all = known
            .memory
            .iter()
            .map(|l| format!("- {}", l.trim()))
            .collect::<Vec<_>>()
            .join("\n");
        lines.push(format!(
            "The project memory:\n{}",
            super::checks::tail(&all, MEMORY_TEXT)
        ));
    }
    Ok(lines)
}

fn text(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn list(v: &Value, k: &str) -> Vec<String> {
    match &v[k] {
        Value::Array(a) => a
            .iter()
            .filter_map(|n| match n {
                Value::String(s) => Some(s.trim().to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .filter(|n| !n.is_empty())
            .collect(),
        Value::String(s) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => Vec::new(),
    }
}

/// The plan agent's answer as its four lists. None when it cannot be read (no JSON object, or none of the lists).
/// The default of a choice the model sorted as left to the steps; None for a real question (no flag, or no default).
fn left_default(q: &Value) -> Option<String> {
    let flag = q["left_to_steps"].as_bool() == Some(true)
        || q["left_to_steps"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let d = text(q, "default");
    (flag && !d.trim().is_empty()).then(|| d.trim().to_string())
}

pub fn parse(answer: &str) -> Option<Value> {
    let v = crate::plan::js::json_in(answer)?;
    let lists = ["grants", "logins", "secrets", "checks"];
    if !v.is_object() || !lists.iter().any(|k| v[*k].is_array()) {
        return None;
    }
    Some(v)
}

/// One proposal the code took, before it is written.
struct New {
    kind: &'static str,
    step_id: Option<i64>,
    body: Value,
    why: String,
    source: &'static str,
}

/// "target on host" as the target and the host.
fn split_on(t: &str) -> (String, Option<String>) {
    match t.rsplit_once(" on ") {
        Some((a, h)) if !a.trim().is_empty() && !h.trim().is_empty() => {
            (a.trim().to_string(), Some(h.trim().to_string()))
        }
        _ => (t.trim().to_string(), None),
    }
}

fn op_words(o: &Op) -> String {
    o.to_string()
}

/// Adds a proposal, or the step to one that is already there (the same grant, login or secret).
fn add(out: &mut Vec<New>, n: New, number: &str) {
    let same = |a: &Value, b: &Value| a["key"] == b["key"];
    if let Some(x) = out
        .iter_mut()
        .find(|x| x.kind == n.kind && same(&x.body, &n.body))
    {
        if !number.is_empty() {
            let steps = x.body["steps"].as_array_mut();
            if let Some(steps) = steps
                && !steps.iter().any(|s| s == number)
            {
                steps.push(json!(number));
            }
        }
        return;
    }
    out.push(n);
}

struct Taking<'a> {
    db: &'a Db,
    plan_id: i64,
    known: &'a Known,
    plan_file: PathBuf,
    steps: Vec<Step>,
    out: Vec<New>,
    /// The owner asked for this change in the start form's chat: a step that has a check already may get another.
    owner_asked: bool,
}

impl Taking<'_> {
    fn step(&self, number: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.number == number)
    }

    fn not_taken(&self, what: &str, why: &str, data: Value) -> Result<(), String> {
        note(
            self.db,
            self.plan_id,
            "runner",
            NOT_TAKEN_EVENT,
            &format!("{what} was not taken: {why}"),
            data,
        )
    }

    /// A grant read from the step's Allowed words or proposed by the plan agent: the gate reads it first.
    fn grant(
        &mut self,
        op: Op,
        number: &str,
        why: &str,
        source: &'static str,
    ) -> Result<(), String> {
        let step_id = if number.is_empty() {
            None
        } else {
            self.step(number).map(|s| s.id)
        };
        let words = op_words(&op);
        let mut gate = Gate::for_step(
            self.db,
            self.plan_id,
            step_id,
            &self.known.root,
            &self.plan_file,
        )
        .map_err(e)?;
        let steps = if number.is_empty() {
            json!([])
        } else {
            json!([number])
        };
        match gate.ops(std::slice::from_ref(&op), &words) {
            Decision::Allow(w) => note(
                self.db,
                self.plan_id,
                "runner",
                ALLOWED_EVENT,
                &format!("{words}: already allowed ({w}); not asked"),
                json!({"words": words, "step": number}),
            ),
            Decision::Never(w) => {
                let body = json!({"key": format!("never:{words}"), "words": format!("{words}: never during a run ({w}); you do it yourself"), "steps": steps});
                add(
                    &mut self.out,
                    New {
                        kind: "never",
                        step_id,
                        body,
                        why: why.to_string(),
                        source,
                    },
                    number,
                );
                Ok(())
            }
            Decision::Wait(_) => Ok(()),
            Decision::Need(n) => {
                let host = n.host.clone().unwrap_or_default();
                let key = format!(
                    "{}|{}|{}|{}",
                    n.kind,
                    n.target,
                    n.action,
                    host.to_lowercase()
                );
                let body = json!({
                    "key": key, "words": n.words(), "steps": steps,
                    "target_kind": n.kind, "target": n.target, "action": n.action, "host": host,
                });
                add(
                    &mut self.out,
                    New {
                        kind: "grant",
                        step_id,
                        body,
                        why: why.to_string(),
                        source,
                    },
                    number,
                );
                Ok(())
            }
        }
    }

    /// The step numbers a login or secret names: those in the plan. Err (with the unknown ones) when it names steps
    /// and none of them is open.
    fn numbers(&self, given: &[String]) -> Result<Vec<String>, String> {
        let known: Vec<String> = given
            .iter()
            .filter(|n| self.step(n).is_some())
            .cloned()
            .collect();
        if !given.is_empty() && known.is_empty() {
            return Err(format!("the plan has no open step {}", given.join(", ")));
        }
        Ok(known)
    }

    fn secret_item(
        &mut self,
        kind: &'static str,
        names: Vec<String>,
        words: String,
        extra: Value,
        steps: Vec<String>,
        why: &str,
    ) {
        let missing: Vec<String> = names
            .iter()
            .filter(|n| !self.known.secrets.contains(n))
            .cloned()
            .collect();
        let step_id = steps.first().and_then(|n| self.step(n)).map(|s| s.id);
        let mut body = json!({"key": format!("{kind}:{}", names.join(",")), "words": words, "steps": steps, "names": missing});
        if let (Some(b), Some(x)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in x {
                b.insert(k.clone(), v.clone());
            }
        }
        let first = steps.first().cloned().unwrap_or_default();
        add(
            &mut self.out,
            New {
                kind,
                step_id,
                body,
                why: why.to_string(),
                source: "planner",
            },
            &first,
        );
    }
}

/// Reads the plan agent's answer and writes the form's proposals (the steps' own Allowed lines read by code too),
/// replacing a form not yet signed. An answer that cannot be read keeps nothing.
/// Step 65: the project file the plan agent says already holds a secret or login (`found_in`), when it is a file
/// inside the project; else empty. Only the file is kept, never the value.
fn found_in(root: &Path, v: &Value) -> String {
    let f = text(v, "found_in");
    if f.is_empty() {
        return String::new();
    }
    let p = Path::new(&f);
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    };
    match (std::fs::canonicalize(&full), std::fs::canonicalize(root)) {
        (Ok(c), Ok(r)) if c.is_file() && c.starts_with(&r) => c
            .strip_prefix(&r)
            .map(|x| x.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The file a form item's value was found in ("" when none).
fn item_found_in(i: &Item) -> String {
    i.body["found_in"].as_str().unwrap_or_default().to_string()
}

/// Step 64: a proposed grant for what the run does by itself (a test server in the project, stopping a process it
/// started) is never put to the owner. A real service (nginx, a system database) stays a grant.
fn run_does_it(kind: Option<Kind>, action: Option<Action>, target: &str, why: &str) -> bool {
    let words = format!("{target} {why}").to_lowercase();
    let test_server = [
        "php -s",
        "built-in server",
        "test server",
        "dev server",
        "development server",
        "http.server",
        "localhost",
        "127.0.0.1",
        "own server",
        "started by the run",
        "the step started",
        "it started",
    ]
    .iter()
    .any(|w| words.contains(w));
    test_server
        && matches!(
            kind,
            Some(Kind::Process | Kind::Service | Kind::Program | Kind::Url)
        )
        && matches!(
            action,
            Some(Action::Run | Action::Restart | Action::Stop | Action::Read | Action::Write)
        )
}

pub fn take(db: &Db, plan_id: i64, known: &Known, answer: &str) -> Result<Form, String> {
    if signed(db, plan_id).map_err(e)? {
        return Err("The start form was signed; nothing in it is asked again. A change goes through the plan's chat.".into());
    }
    let Some(raw) = parse(answer) else {
        note(
            db,
            plan_id,
            "runner",
            UNREADABLE_EVENT,
            "the plan agent's answer for the start form could not be read; nothing was kept",
            json!({}),
        )?;
        return Err("The plan agent's answer for the start form could not be read, so nothing was kept or shown. Ask \
                    for the start form again."
            .into());
    };
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    let mut t = Taking {
        db,
        plan_id,
        known,
        plan_file: known.root.join(&plan.file),
        steps: open_steps(db, plan_id).map_err(e)?,
        out: Vec::new(),
        owner_asked: false,
    };

    // The steps' own Allowed lines, read by code; what it cannot read the plan agent was shown and proposes.
    for s in t.steps.clone() {
        for words in allowed_words(db, plan_id, &s).map_err(e)? {
            for (kind, target, action) in grants_from_words(&words) {
                let (target, host) = split_on(&target);
                let (Some(kind), Some(action)) = (Kind::parse(&kind), Action::parse(&action))
                else {
                    continue;
                };
                t.grant(
                    Op {
                        kind,
                        target,
                        action,
                        host,
                    },
                    &s.number,
                    &format!("step {} Allowed: {words}", s.number),
                    "allowed",
                )?;
            }
        }
    }
    proposals(&mut t, &raw)?;

    // Written in one go, in place of a form not yet signed.
    let out = t.out;
    {
        let c = db.conn();
        c.execute("DELETE FROM v2_start_items WHERE plan_id = ?1", [plan_id])
            .map_err(e)?;
        let at = now();
        drop(c);
        for n in &out {
            insert(db, plan_id, n)?;
        }
        let c = db.conn();
        c.execute(
            "INSERT INTO v2_start_forms (plan_id, status, proposed_at, signed_at) VALUES (?1, 'proposed', ?2, NULL)
             ON CONFLICT (plan_id) DO UPDATE SET status = 'proposed', proposed_at = ?2, signed_at = NULL",
            params![plan_id, at],
        )
        .map_err(e)?;
    }
    let said: Vec<String> = out
        .iter()
        .map(|n| format!("{}: {}", n.kind, n.body["words"].as_str().unwrap_or("")))
        .collect();
    note(
        db,
        plan_id,
        "runner",
        PROPOSED_EVENT,
        &if said.is_empty() {
            "the start form was proposed: nothing to ask; sign it to start".to_string()
        } else {
            format!("the start form was proposed: {}", said.join("; "))
        },
        json!({"items": said}),
    )?;
    form(db, plan_id)
        .map_err(e)?
        .ok_or_else(|| "The start form was not kept.".to_string())
}

/// The plan agent's proposals (its four lists) as the form's items, read by code: what the code cannot take is noted
/// with why. Used when the form is proposed and when the chat adds an item.
fn proposals(t: &mut Taking, raw: &Value) -> Result<(), String> {
    let (db, plan_id, known) = (t.db, t.plan_id, t.known);
    for g in raw["grants"].as_array().into_iter().flatten() {
        let number = text(g, "step");
        let what = format!(
            "the grant \"{} {} {}\"",
            text(g, "action"),
            text(g, "kind"),
            text(g, "target")
        );
        let kind = Kind::parse(&text(g, "kind"));
        let action = Action::parse(&text(g, "action"));
        let target = text(g, "target");
        let why = text(g, "why");
        let problem = if kind.is_none() {
            Some("its kind is none the gate knows".to_string())
        } else if action.is_none() {
            Some("its action is none the gate knows".to_string())
        } else if target.is_empty() {
            Some("it names no target".to_string())
        } else if !number.is_empty() && t.step(&number).is_none() {
            Some(format!("the plan has no open step {number}"))
        } else if run_does_it(kind, action, &target, &why) {
            Some(
                "the run does this itself: it starts test servers in its own copy and stops what it started"
                    .to_string(),
            )
        } else {
            None
        };
        if let Some(p) = problem {
            t.not_taken(&what, &p, g.clone())?;
            continue;
        }
        let host = Some(text(g, "host")).filter(|h| !h.is_empty());
        let (target, host) = match host {
            Some(h) => (target, Some(h)),
            None => split_on(&target),
        };
        t.grant(
            Op {
                kind: kind.unwrap(),
                target,
                action: action.unwrap(),
                host,
            },
            &number,
            &why,
            "planner",
        )?;
    }

    for l in raw["logins"].as_array().into_iter().flatten() {
        let name = text(l, "name").to_uppercase();
        let what = format!("the login {name}");
        let names = vec![format!("{name}_USER"), format!("{name}_PASSWORD")];
        if name.is_empty() || !names.iter().all(|n| crate::secrets::valid_name(n)) {
            t.not_taken(
                &what,
                "it has no name that can be kept as a secret",
                l.clone(),
            )?;
            continue;
        }
        let steps = match t.numbers(&list(l, "steps")) {
            Ok(s) => s,
            Err(p) => {
                t.not_taken(&what, &p, l.clone())?;
                continue;
            }
        };
        if names.iter().all(|n| known.secrets.contains(n)) {
            note(
                db,
                plan_id,
                "runner",
                KNOWN_EVENT,
                &format!("{what}: the project has it already; not asked"),
                json!({"names": names}),
            )?;
            continue;
        }
        let site = text(l, "site");
        let words = if site.is_empty() {
            format!("a login ({})", text(l, "what"))
        } else {
            format!("a login for {site}")
        };
        t.secret_item(
            "login",
            names,
            words,
            json!({"name": name, "site": site, "what": text(l, "what"), "found_in": found_in(&known.root, l)}),
            steps,
            &text(l, "why"),
        );
    }

    for s in raw["secrets"].as_array().into_iter().flatten() {
        let name = text(s, "name");
        let what = format!("the secret {name}");
        if !crate::secrets::valid_name(&name) {
            t.not_taken(&what, "its name cannot be kept as a secret", s.clone())?;
            continue;
        }
        let steps = match t.numbers(&list(s, "steps")) {
            Ok(x) => x,
            Err(p) => {
                t.not_taken(&what, &p, s.clone())?;
                continue;
            }
        };
        if known.secrets.contains(&name) {
            note(
                db,
                plan_id,
                "runner",
                KNOWN_EVENT,
                &format!("{what}: the project has it already; not asked"),
                json!({"names": [name]}),
            )?;
            continue;
        }
        let about = text(s, "what");
        let words = if about.is_empty() {
            name.clone()
        } else {
            format!("{name}: {about}")
        };
        t.secret_item(
            "secret",
            vec![name.clone()],
            words,
            json!({"name": name, "what": about, "example": text(s, "example"), "found_in": found_in(&known.root, s)}),
            steps,
            &text(s, "why"),
        );
    }

    for q in raw["choices"].as_array().into_iter().flatten() {
        let question = text(q, "question");
        let what = format!("the question \"{question}\"");
        if question.is_empty() {
            t.not_taken(&what, "it has no question", q.clone())?;
            continue;
        }
        let steps = match t.numbers(&list(q, "steps")) {
            Ok(x) => x,
            Err(p) => {
                t.not_taken(&what, &p, q.clone())?;
                continue;
            }
        };
        let first = steps.first().cloned().unwrap_or_default();
        let step_id = t.step(&first).map(|s| s.id);
        let options = list(q, "options");
        // An owner step's options each carry what they mean for the run (leave_open / skip / do_it, else empty): the
        // signed choice is read from this, never from the words.
        let owner_step = q["owner_step"].as_bool().unwrap_or(false)
            || q["owner_step"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let modes: Vec<String> = (0..options.len())
            .map(|n| {
                list(q, "modes")
                    .get(n)
                    .filter(|m| db::OwnerMode::parse(m).is_some())
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        let mut body = json!({
            "key": format!("choice:{}", question.to_lowercase()),
            "words": question,
            "options": options,
            "steps": steps,
            "names": [],
        });
        if owner_step {
            body["owner_step"] = json!(true);
            body["modes"] = json!(modes);
        } else if let Some(d) = left_default(q) {
            // An easy-to-change detail: named in the form as left to the steps, with the default they will use.
            body["left_to_steps"] = json!(true);
            body["default"] = json!(d);
        }
        add(
            &mut t.out,
            New {
                kind: "choice",
                step_id,
                body,
                why: text(q, "why"),
                source: "planner",
            },
            &first,
        );
    }

    // F50: a check line is the words without the "Done when:" label the form adds; a line that names two commands is
    // one check for each, each showing its own command (they showed as two identical lines).
    let mut proposals: Vec<(&Value, String, bool)> = Vec::new();
    for c in raw["checks"].as_array().into_iter().flatten() {
        let line = import::strip_check_label(&text(c, "check")).to_string();
        let spans = import::command_spans(&line);
        if spans.len() > 1 {
            for (n, span) in spans.into_iter().enumerate() {
                proposals.push((c, format!("`{span}`"), n > 0));
            }
        } else {
            proposals.push((c, line, false));
        }
    }
    for (c, words, extra) in proposals {
        let number = text(c, "step");
        let what = format!("the check \"{words}\" for step {number}");
        let Some(step) = t.step(&number).cloned() else {
            t.not_taken(
                &what,
                &format!("the plan has no open step {number}"),
                c.clone(),
            )?;
            continue;
        };
        // Step (6): a check that makes one of the step's plain-words Done when lines runnable takes that line's
        // place; it is wanted even when the step has a runnable check already.
        let replaces = if extra {
            String::new()
        } else {
            text(c, "replaces")
        };
        let replaced = if replaces.is_empty() {
            None
        } else {
            let wanted = replaces.trim().trim_matches('"').trim();
            let found = db::checks(db, plan_id, Some(step.id))
                .map_err(e)?
                .into_iter()
                .find(|x| x.kind == "words" && view::check_words(x).trim() == wanted);
            if found.is_none() {
                t.not_taken(
                    &what,
                    &format!("step {number} has no Done when line in plain words \"{wanted}\""),
                    c.clone(),
                )?;
                continue;
            }
            found
        };
        let (runnable, eyes) = has_check(db, plan_id, &step).map_err(e)?;
        if replaced.is_none() && !extra && (runnable || eyes) && !t.owner_asked {
            t.not_taken(
                &what,
                &format!("step {number} has a check already"),
                c.clone(),
            )?;
            continue;
        }
        let (mut kind, mut spec) = slices::check_of(&words);
        // A check proposed on its own is one Done when line: a plain shell command without backticks (as the agent
        // writes it in the chat) is that command, not words (live 2026-12-10, Mac: two agreed checks were refused).
        let mut words = words;
        if kind == "words"
            && let Some(command) = import::plain_command(&words)
        {
            words = format!("`{command}`");
            (kind, spec) = slices::check_of(&words);
        }
        if !CHECK_KINDS.contains(&kind.as_str()) {
            t.not_taken(&what, "it names nothing the runner can run", c.clone())?;
            continue;
        }
        // A check that sends something real on every run is run once in a run (`checks::run_check`).
        if c["sends"].as_bool() == Some(true) {
            spec["once"] = json!(true);
        }
        let mut body = json!({"key": format!("check:{number}:{words}"), "words": format!("step {number}: Done when {words}"), "steps": [number], "check_kind": kind, "spec": spec});
        if let Some(r) = &replaced {
            let line = view::check_words(r);
            body["replaces_check_id"] = json!(r.id);
            body["replaces"] = json!(line);
            body["words"] = json!(format!("step {number}: Done when {line}, run as {words}"));
        }
        add(
            &mut t.out,
            New {
                kind: "check",
                step_id: Some(step.id),
                body,
                why: text(c, "why"),
                source: "planner",
            },
            &number,
        );
    }
    Ok(())
}

/// Proposes the start form: the plan agent (read-only) reads the brief and every open step; `take` keeps what the code
/// can take. No model, or an answer that cannot be read, keeps nothing.
pub fn propose(iv: &Interviewer, plan_id: i64, known: &Known) -> Result<Form, String> {
    let p = prompt(iv.db, plan_id, known)?;
    match interview::ask_plan_agent(iv, "", "Plan: the start form", &p) {
        Ok(answer) => take(iv.db, plan_id, known, &answer),
        Err(err) => {
            note(
                iv.db,
                plan_id,
                "runner",
                UNREADABLE_EVENT,
                &format!("no model answered for the start form ({err}); nothing was kept"),
                json!({}),
            )?;
            Err(format!(
                "The plan agent could not propose the start form: {err}; nothing was kept."
            ))
        }
    }
}

// --- the chat on the form (step 66) ----------------------------------------------------------------------------------
//
// The owner talks about the items; the plan agent answers what it can settle, says which items the owner should pick
// and why, and proposes changes to the form (reword, drop, add, change an item's answers) as structured JSON. Its
// changes are held; the model judges the owner's next message (by meaning, in any language: never by word lists)
// and only when it says the owner agreed are the held changes made in the form. Unclear: they stay held and the agent
// asks again. The chat lives in the timeline (`CHAT_EVENT`), from the form's latest proposal on.

/// A line of the start form's chat: the owner's words, or the plan agent's reply (with the changes it holds).
pub const CHAT_EVENT: &str = "start_form_chat";
/// The changes from the chat the owner agreed to, made in the form.
pub const CHANGED_EVENT: &str = "start_form_changed";

/// The plan agent's role in the start form's chat (tests find its question by these words).
pub const CHAT_SYSTEM: &str = "You are the plan agent, talking with the owner about the start form of an unattended \
run of the plan below (read the project's files read-only if it helps; change nothing). Answer what you can settle \
yourself from the plan and the project; say which items the owner should pick themselves and why, in plain words. You \
may change the form, but only by proposing changes: reword an item, drop one that is not needed, add one, or change \
its answers (the answer the form picks for the owner, or the project file that already holds a login's or secret's \
value). A change is made only after the owner agrees in this chat: never say it was made before that. Read the \
owner's words by their meaning, in any language. When changes wait for the owner's yes, judge whether the owner's new \
message agrees to exactly those: agreed is yes or no only when the message clearly says so; otherwise it is unclear \
and your reply asks again, plainly. Answer with JSON only: {\"reply\": \"<what you say to the owner>\", \"agreed\": \
\"yes | no | unclear (about the changes that wait; none when nothing waits)\", \"changes\": [{\"op\": \"reword\", \
\"id\": <item id>, \"words\": \"<the new words>\", \"why\": \"<the new why, or empty to keep it>\"}, {\"op\": \"drop\", \
\"id\": <item id>}, {\"op\": \"add\", \"item\": \"grant | login | secret | choice | check\", ...the fields the start form's \
proposal of that kind has (a grant: step, kind, target, host, action, why; a login: name, site, what, steps, why, \
found_in; a secret (a credential, token or key only): name, what, example, steps, why, found_in; a choice (a plain \
question for the owner that is not secret): question, options, steps, why, and for a step only the owner can do owner_step \
true with modes (leave_open | skip | do_it for each option); a check: step, check, why, where check is one Done \
when line: a command in backticks (a test command with at least <n> tests), GET <url> contains \\\"<text>\\\", or file \
`<path>` exists)}, {\"op\": \"answers\", \
\"id\": <item id>, \"pick\": \"<the answer the form picks for the owner: yes | no for a grant or check, given | skip | \
found for a login or secret; empty for none>\", \"found_in\": \"<a login or secret only: the project file that holds \
its value, empty to offer none; leave it out to keep it>\"}, {\"op\": \"decision\", \"text\": \"<the owner's choice in one \
line, as he settled it>\", \"steps\": [\"<the step numbers it bears on>\"], \"why\": \"<why, in a line>\"}]}. A choice the \
owner settles in this chat (which way, which format, what old tests should expect) is a decision: it goes into the \
plan's brief as a Design line, his final word for every step; never record a choice as a grant, login, secret or check \
(a grant is only for what the gate must allow: a path, host, service, database or program). changes lists only the new changes you propose now (they \
replace any that wait) and is empty when you propose none.";

/// The chat lines since the form was last proposed, each with its data (an agent line: the changes it holds).
fn chat_lines(db: &Db, plan_id: i64) -> Res<Vec<(ChatLine, Value)>> {
    let rows: Vec<(String, String, String, String)> = {
        let c = db.conn();
        let mut st = c.prepare(
            "SELECT event, actor, reason, data FROM v2_timeline WHERE plan_id = ?1 AND event IN (?2, ?3) ORDER BY id",
        )?;
        st.query_map(params![plan_id, PROPOSED_EVENT, CHAT_EVENT], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Res<Vec<_>>>()?
    };
    let mut out = Vec::new();
    for (event, who, words, data) in rows {
        if event == PROPOSED_EVENT {
            out.clear();
            continue;
        }
        let data = serde_json::from_str(&data).unwrap_or(Value::Null);
        out.push((ChatLine { who, words }, data));
    }
    Ok(out)
}

/// The changes waiting for the owner's yes: those the plan agent's latest chat line holds.
fn held(db: &Db, plan_id: i64) -> Res<Vec<Value>> {
    Ok(chat_lines(db, plan_id)?
        .into_iter()
        .rev()
        .find(|(l, _)| l.who == "agent")
        .and_then(|(_, d)| d["held"].as_array().cloned())
        .unwrap_or_default())
}

/// The answers an item offers, with the words the form shows for them.
fn offered(kind: &str, found: &str) -> Vec<(&'static str, String)> {
    match kind {
        "grant" => vec![("yes", "Allow".into()), ("no", "No".into())],
        "check" => vec![("yes", "Use this check".into()), ("no", "No".into())],
        "login" | "secret" => {
            let mut v = Vec::new();
            if !found.is_empty() {
                v.push(("found", format!("Use the one found in {found}")));
            }
            v.push(("given", "Enter it now".into()));
            v.push(("skip", "Do without it".into()));
            v
        }
        "choice" => vec![
            ("given", "Answer it".into()),
            ("skip", "Leave it to the steps".into()),
        ],
        _ => Vec::new(),
    }
}

/// An item as the chat's plan agent reads it: its id, kind, steps, words, why, answers and the one picked for the owner.
fn item_line(i: &Item) -> String {
    let mut s = format!("- item {} ({}", i.id, i.kind);
    if !i.steps.is_empty() {
        s.push_str(&format!(", step {}", i.steps.join(", ")));
    }
    s.push_str(&format!("): {}", i.words));
    if !i.why.is_empty() {
        s.push_str(&format!(". Why: {}", i.why));
    }
    let o = offered(&i.kind, &item_found_in(i));
    if !o.is_empty() {
        let o: Vec<String> = o.iter().map(|(a, w)| format!("{a} ({w})")).collect();
        s.push_str(&format!(". Answers: {}", o.join(", ")));
    }
    let picked = i.body["picked"].as_str().unwrap_or_default();
    if !picked.is_empty() {
        s.push_str(&format!(". Picked for the owner: {picked}"));
    }
    s
}

/// What the owner has typed or picked in the window for an item but not signed yet, as the chat's plan agent reads it.
/// Only a choice's own words are shown; a login's or secret's value is never shown, only that it was entered.
fn draft_words(i: &Item, a: &Answer) -> Option<String> {
    let w = match (i.kind.as_str(), a.answer.as_str()) {
        ("choice", "given") => match chosen_answer(&Some(a)) {
            Some(t) => format!("answered in the form, not signed yet: {t}"),
            None => "picked in the form to answer, no words typed yet".to_string(),
        },
        ("login" | "secret", "given") => {
            "entered in the form, not signed yet (value not shown)".to_string()
        }
        (_, "skip") => "skipped in the form, not signed yet".to_string(),
        (_, "yes") => "answered yes in the form, not signed yet".to_string(),
        (_, "no") => "answered no in the form, not signed yet".to_string(),
        _ => return None,
    };
    Some(w)
}

/// The form the chat talks about: proposed and not signed.
fn open_form(db: &Db, plan_id: i64) -> Result<Form, String> {
    match form(db, plan_id).map_err(e)? {
        None => Err("No start form was proposed for this plan; prepare it first.".into()),
        Some(f) if f.status == "signed" => Err(
            "The start form was signed; nothing in it is asked again. A change goes through the plan's chat.".into(),
        ),
        Some(f) => Ok(f),
    }
}

/// The plan agent's question in the start form's chat: the plan, the form with its item ids, the chat so far, the
/// changes that wait for the owner's yes and the owner's new message. `draft` is what the owner has typed or picked in
/// the window and not signed yet (the window sends a secret's answer without its value; a value is never shown here).
pub fn chat_prompt(
    db: &Db,
    plan_id: i64,
    known: &Known,
    said: &str,
    draft: &[Answer],
) -> Result<String, String> {
    let f = open_form(db, plan_id)?;
    let said = said.trim();
    if said.is_empty() {
        return Err("Write something about the form first.".into());
    }
    let mut lines = plan_lines(db, plan_id, known)?;
    lines.push(String::new());
    if f.items.is_empty() {
        lines.push("The start form now: no items.".into());
    } else {
        lines.push("The start form now:".into());
        lines.extend(f.items.iter().map(|i| {
            let mut l = item_line(i);
            if let Some(w) = draft
                .iter()
                .find(|a| a.id == i.id)
                .and_then(|a| draft_words(i, a))
            {
                l.push_str(&format!(". Owner's answer: {w}"));
            }
            l
        }));
    }
    lines.push(String::new());
    if f.chat.is_empty() {
        lines.push("The chat so far: nothing yet.".into());
    } else {
        lines.push("The chat so far:".into());
        for l in &f.chat {
            let who = if l.who == "owner" { "Owner" } else { "You" };
            lines.push(format!("{who}: {}", l.words));
        }
    }
    if f.held.is_empty() {
        lines.push("No changes wait for the owner's yes.".into());
    } else {
        lines.push(
            "The changes you proposed that wait for the owner's yes (judge the owner's new message against exactly \
             these):"
                .into(),
        );
        lines.extend(f.held.iter().map(|h| format!("- {h}")));
    }
    lines.push(String::new());
    lines.push(format!("The owner now says: {said}"));
    Ok(format!("{CHAT_SYSTEM}\n\n{}", lines.join("\n")))
}

fn item_id(c: &Value) -> Option<i64> {
    c["id"].as_i64().or_else(|| text(c, "id").parse().ok())
}

/// A change the plan agent proposed, checked against the form: the change with its plain words (`said`), or why it
/// is not taken.
fn check_change(f: &Form, root: &Path, c: &Value) -> Result<Value, String> {
    if !c.is_object() {
        return Err("a change that is no object".into());
    }
    let op = text(c, "op");
    let id = item_id(c);
    let item = || {
        id.and_then(|id| f.items.iter().find(|i| i.id == id))
            .ok_or_else(|| format!("{op}: the form has no item {}", text(c, "id")))
    };
    let mut c = c.clone();
    let said = match op.as_str() {
        "reword" => {
            let i = item()?;
            let words = text(&c, "words");
            if words.is_empty() {
                return Err(format!("reword \"{}\": no new words", i.words));
            }
            format!("reword \"{}\" to \"{words}\"", i.words)
        }
        "drop" => format!("drop \"{}\"", item()?.words),
        "answers" => {
            let i = item()?;
            let mut parts = Vec::new();
            let mut found = item_found_in(i);
            if c.get("found_in").is_some() {
                if !matches!(i.kind.as_str(), "login" | "secret") {
                    return Err(format!(
                        "\"{}\": only a login or secret is found in a file",
                        i.words
                    ));
                }
                let asked = text(&c, "found_in");
                found = found_in(root, &c);
                if !asked.is_empty() && found.is_empty() {
                    return Err(format!(
                        "\"{}\": {asked} is no file in the project",
                        i.words
                    ));
                }
                c["found_in"] = json!(found);
                parts.push(if found.is_empty() {
                    "offer no value found in the project".to_string()
                } else {
                    format!("offer the one found in {found}")
                });
            }
            let pick = text(&c, "pick").to_lowercase();
            if !pick.is_empty() {
                let Some((_, label)) = offered(&i.kind, &found)
                    .into_iter()
                    .find(|(a, _)| *a == pick)
                else {
                    return Err(format!("\"{}\" has no answer {pick}", i.words));
                };
                c["pick"] = json!(pick);
                parts.push(format!("pick \"{label}\" for you"));
            }
            if parts.is_empty() {
                return Err(format!("\"{}\": no answer changed", i.words));
            }
            format!("\"{}\": {}", i.words, parts.join(" and "))
        }
        "add" => {
            let kind = text(&c, "item");
            let what = match kind.as_str() {
                "grant" => format!(
                    "{} {} {}",
                    text(&c, "action"),
                    text(&c, "kind"),
                    text(&c, "target")
                ),
                "login" => format!("{} {}", text(&c, "name"), text(&c, "site")),
                "secret" => text(&c, "name"),
                "choice" => text(&c, "question"),
                "check" => format!("step {}: Done when {}", text(&c, "step"), text(&c, "check")),
                _ => return Err(format!("add: \"{kind}\" is no kind of item the form has")),
            };
            format!("add a {kind}: {}", what.trim())
        }
        "decision" => {
            let t = text(&c, "text");
            if t.is_empty() {
                return Err("decision: no words for the owner's choice".into());
            }
            format!("record your decision: \"{t}\"")
        }
        _ => return Err(format!("\"{op}\" is no change the form knows")),
    };
    if let Some(id) = id {
        c["id"] = json!(id);
    }
    c["said"] = json!(said);
    Ok(c)
}

fn insert(db: &Db, plan_id: i64, n: &New) -> Result<(), String> {
    db.conn()
        .execute(
            "INSERT INTO v2_start_items (plan_id, step_id, kind, body, why, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![plan_id, n.step_id, n.kind, n.body.to_string(), n.why, n.source],
        )
        .map(|_| ())
        .map_err(e)
}

fn update(db: &Db, id: i64, body: &Value, why: &str) -> Result<(), String> {
    db.conn()
        .execute(
            "UPDATE v2_start_items SET body = ?2, why = ?3 WHERE id = ?1",
            params![id, body.to_string(), why],
        )
        .map(|_| ())
        .map_err(e)
}

/// The held changes the owner agreed to, as one set: what was made in the form and what could not be, in plain
/// words, and whether the set was held back. An added item goes through the same reading as a proposed one (the gate
/// first; a known secret is not asked). Every change is read before any is made: when one cannot be taken, none is
/// made and the set stays held, so an answer the owner gave (a drop that makes room for a check) is never half made
/// and lost (live 2026-12-10, Mac: two secrets were dropped for two checks that were refused). A change that is no
/// longer needed (an added item in the form already, a dropped item gone already, an answer for an item the set
/// drops) does not hold the set.
fn apply(
    db: &Db,
    plan_id: i64,
    known: &Known,
    changes: &[Value],
) -> Result<(Vec<String>, Vec<String>, bool), String> {
    enum Make {
        Add(New),
        Update(i64, Value, String),
        Drop(i64),
        Decide(String, String),
    }
    let (mut made, mut not, mut blocked) = (Vec::new(), Vec::new(), false);
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    // The form as the changes read so far leave it, so two changes to one item build on each other.
    let mut current = items(db, plan_id).map_err(e)?;
    // Items the set drops: a reword or answer for one of them is moot, whatever its place in the set, and is left out
    // (live 2026-12-10, Mac: two picks after the drops of their items held the whole agreed set).
    let dropped: Vec<i64> = changes
        .iter()
        .filter(|c| text(c, "op") == "drop")
        .filter_map(item_id)
        .collect();
    for c in changes {
        let said = text(c, "said");
        let op = text(c, "op");
        if op != "add" && op != "drop" && item_id(c).is_some_and(|id| dropped.contains(&id)) {
            continue;
        }
        // The owner's choice is a Design line of the brief (live 2026-12-10, Mac, "py-dates": a date format he
        // settled was proposed as a grant the gate could not read, and his agreed answer stayed stuck).
        if op == "decision" {
            let why = match text(c, "why") {
                w if w.is_empty() => "the owner's decision in the start form's chat".to_string(),
                w => format!("the owner's decision in the start form's chat: {w}"),
            };
            made.push((said, Make::Decide(text(c, "text"), why)));
            continue;
        }
        if op == "add" {
            let kind = text(c, "item");
            let mut proposal = c.clone();
            if let Some(o) = proposal.as_object_mut() {
                for k in ["op", "item", "said"] {
                    o.remove(k);
                }
            }
            let before: i64 = db
                .conn()
                .query_row(
                    "SELECT COALESCE(MAX(id), 0) FROM v2_timeline WHERE plan_id = ?1",
                    [plan_id],
                    |r| r.get(0),
                )
                .map_err(e)?;
            let mut t = Taking {
                db,
                plan_id,
                known,
                plan_file: known.root.join(&plan.file),
                steps: open_steps(db, plan_id).map_err(e)?,
                out: Vec::new(),
                owner_asked: true,
            };
            proposals(&mut t, &json!({ format!("{kind}s"): [proposal] }))?;
            if t.out.is_empty() {
                let why = db::timeline(db, plan_id, before)
                    .map_err(e)?
                    .into_iter()
                    .last()
                    .map(|ev| match ev.reason.split_once(" was not taken: ") {
                        Some((_, why)) => why.to_string(),
                        None => ev.reason,
                    })
                    .unwrap_or_else(|| "the form does not take it".into());
                // A secret the project has already is not asked: nothing is missing, so it holds nothing.
                let known_already = db::timeline(db, plan_id, before)
                    .map_err(e)?
                    .iter()
                    .any(|ev| ev.event == KNOWN_EVENT);
                if !known_already {
                    blocked = true;
                }
                not.push((said.clone(), why));
            }
            for n in t.out {
                let twice = current
                    .iter()
                    .any(|i| i.kind == n.kind && i.body["key"] == n.body["key"])
                    || made.iter().any(|(_, m)| {
                        matches!(m, Make::Add(o) if o.kind == n.kind && o.body["key"] == n.body["key"])
                    });
                if twice {
                    not.push((said.clone(), "it is in the form already".into()));
                    continue;
                }
                made.push((said.clone(), Make::Add(n)));
            }
            continue;
        }
        let Some(at) = item_id(c).and_then(|id| current.iter().position(|i| i.id == id)) else {
            if op != "drop" {
                blocked = true;
            }
            not.push((said, "the item is no longer in the form".into()));
            continue;
        };
        let i = &mut current[at];
        match op.as_str() {
            "reword" => {
                i.body["words"] = json!(text(c, "words"));
                if !text(c, "why").is_empty() {
                    i.why = text(c, "why");
                }
                made.push((said, Make::Update(i.id, i.body.clone(), i.why.clone())));
            }
            "drop" => {
                made.push((said, Make::Drop(i.id)));
                current.remove(at);
            }
            "answers" => {
                let body = &mut i.body;
                if c.get("found_in").is_some() {
                    body["found_in"] = c["found_in"].clone();
                    if text(c, "found_in").is_empty() && body["picked"] == json!("found") {
                        body["picked"] = json!("");
                    }
                }
                let pick = text(c, "pick");
                if !pick.is_empty() {
                    body["picked"] = json!(pick);
                }
                made.push((said, Make::Update(i.id, i.body.clone(), i.why.clone())));
            }
            _ => {
                blocked = true;
                not.push((said, "no change the form knows".into()));
            }
        }
    }
    let not = not
        .into_iter()
        .map(|(said, why)| {
            if blocked {
                format!("{said} was not taken ({why})")
            } else {
                format!("{said} ({why})")
            }
        })
        .collect();
    if blocked {
        return Ok((Vec::new(), not, true));
    }
    let mut done = Vec::new();
    for (said, m) in made {
        match m {
            Make::Add(mut n) => {
                // A check the owner agreed to in the chat counts as picked: the form signs without another click
                // (bank F15, Mac 2026-12-10).
                if n.kind == "check" {
                    n.body["picked"] = json!("yes");
                }
                insert(db, plan_id, &n)?
            }
            Make::Update(id, body, why) => update(db, id, &body, &why)?,
            Make::Drop(id) => {
                db.conn()
                    .execute("DELETE FROM v2_start_items WHERE id = ?1", [id])
                    .map_err(e)?;
            }
            Make::Decide(t, why) => {
                let mut brief = db::plan_get(db, plan_id).map_err(e)?.brief;
                if !brief.design.iter().any(|d| d.text == t) {
                    brief.design.push(super::db::Decision { text: t, why });
                    db::plan_set_brief(db, plan_id, &brief).map_err(e)?;
                }
            }
        }
        done.push(said);
    }
    Ok((done, not, false))
}

/// Takes the plan agent's answer in the start form's chat. The owner's message and the reply go to the chat; when
/// changes waited and the model judged that the owner agreed, they are made in the form; when it judged no, they are
/// dropped; otherwise they stay held and the reply asks again. New changes the agent proposes are held for the owner's
/// yes, never made now. An answer that cannot be read changes nothing.
pub fn chat_take(
    db: &Db,
    plan_id: i64,
    known: &Known,
    said: &str,
    answer: &str,
) -> Result<Form, String> {
    open_form(db, plan_id)?;
    let said = said.trim();
    if said.is_empty() {
        return Err("Write something about the form first.".into());
    }
    let Some(v) = crate::plan::js::json_in(answer)
        .filter(|v| v.is_object() && (v["reply"].is_string() || v["changes"].is_array()))
    else {
        note(
            db,
            plan_id,
            "runner",
            UNREADABLE_EVENT,
            "the plan agent's answer in the start form's chat could not be read; nothing changed",
            json!({}),
        )?;
        return Err(
            "The plan agent's answer could not be read, so nothing in the form changed. Say it again.".into(),
        );
    };
    let waiting = held(db, plan_id).map_err(e)?;
    note(db, plan_id, "owner", CHAT_EVENT, said, json!({}))?;
    let agreed = text(&v, "agreed").to_lowercase();
    let mut reply = text(&v, "reply");
    let (mut keep, mut applied, mut not) = (Vec::new(), Vec::new(), Vec::new());
    let mut held_back = Vec::new();
    if !waiting.is_empty() {
        match agreed.as_str() {
            "yes" => {
                let blocked;
                (applied, held_back, blocked) = apply(db, plan_id, known, &waiting)?;
                if blocked {
                    keep = waiting.clone();
                } else {
                    not = std::mem::take(&mut held_back);
                }
            }
            "no" => {}
            // Not clearly yes or no: the changes stay held and the owner is asked again; never guessed.
            _ => keep = waiting.clone(),
        }
    }
    let now_form = open_form(db, plan_id)?;
    let mut proposed = Vec::new();
    for c in v["changes"].as_array().into_iter().flatten() {
        match check_change(&now_form, &known.root, c) {
            Ok(c) => proposed.push(c),
            Err(w) => not.push(w),
        }
    }
    let fresh = !proposed.is_empty();
    if fresh {
        keep = proposed;
    }
    if reply.is_empty() && !keep.is_empty() {
        reply = "Shall I make these changes in the form?".into();
    }
    if !applied.is_empty() {
        note(
            db,
            plan_id,
            "owner",
            CHANGED_EVENT,
            &format!(
                "the owner agreed in the chat; the start form changed: {}",
                applied.join("; ")
            ),
            json!({"changes": applied}),
        )?;
    }
    let mut words = Vec::new();
    if !held_back.is_empty() {
        // The core's own words come first: the agent wrote its reply before the form was changed, and it may say the
        // agreed changes were made. When it proposes nothing new, that reply was only about them and is left out.
        words.push(format!(
            "Nothing was changed in the form: {}. Your answer is kept here and the changes you agreed to still wait; \
             say how the change that was not taken should read instead.",
            held_back.join("; ")
        ));
        if fresh {
            words.push(reply);
        }
    } else {
        words.push(reply);
    }
    if !applied.is_empty() {
        words.push(format!("Changed in the form: {}.", applied.join("; ")));
    }
    if !not.is_empty() {
        words.push(format!("Not taken: {}.", not.join("; ")));
    }
    let words = words
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    note(
        db,
        plan_id,
        "agent",
        CHAT_EVENT,
        &words,
        json!({"held": keep, "agreed": agreed, "applied": applied, "not_taken": not, "held_back": held_back}),
    )?;
    open_form(db, plan_id)
}

/// The start form's chat through the plan agent (read-only), as the window does it with `chat_prompt` + `chat_take`.
pub fn chat(iv: &Interviewer, plan_id: i64, known: &Known, said: &str) -> Result<Form, String> {
    let p = chat_prompt(iv.db, plan_id, known, said, &[])?;
    let answer =
        interview::ask_plan_agent(iv, "", "Plan: the start form's chat", &p).map_err(|err| {
            format!("The plan agent did not answer ({err}); nothing in the form changed.")
        })?;
    chat_take(iv.db, plan_id, known, said, &answer)
}

// --- signing ---------------------------------------------------------------------------------------------------------

/// The text the owner gave for a choice (trimmed), when he gave one.
/// Whether the item is a choice about an owner step: its options carry what each means for the run.
fn is_owner_step(i: &Item) -> bool {
    i.kind == "choice" && i.body["owner_step"].as_bool() == Some(true)
}

/// The steps an owner-step choice is about, as rows.
fn owner_step_rows(db: &Db, plan_id: i64, i: &Item) -> Res<Vec<Step>> {
    let all = db::steps(db, plan_id)?;
    let mut numbers: Vec<String> = i.steps.clone();
    if numbers.is_empty() && !i.step.is_empty() {
        numbers.push(i.step.clone());
    }
    Ok(all
        .into_iter()
        .filter(|s| !s.archived && numbers.contains(&s.number))
        .collect())
}

/// What the owner's answer to an owner-step choice means for the run, from structure only: the mode the window
/// already read (the option picked, or the reader of his own words), else the mode of the offered option his answer
/// is. Words that match none are not guessed at here: they go to the reader (`mode_prompt`) or are asked again.
fn owner_mode_of(i: &Item, a: &Option<&Answer>) -> Option<db::OwnerMode> {
    if let Some(m) = a
        .and_then(|a| a.mode.as_deref())
        .and_then(db::OwnerMode::parse)
    {
        return Some(m);
    }
    let said = chosen_answer(a)?.to_lowercase();
    let options: Vec<String> = list(&i.body, "options");
    let modes: Vec<String> = list(&i.body, "modes");
    let at = options
        .iter()
        .position(|o| o.trim().to_lowercase() == said)?;
    modes.get(at).and_then(|m| db::OwnerMode::parse(m))
}

/// The question for the reader of an owner's own words on an owner-step choice: which of the three ways does he mean?
/// The window asks the model with it and takes the answer with `mode_take`; nothing is matched by words in code.
pub fn mode_prompt(db: &Db, plan_id: i64, item_id: i64, said: &str) -> Result<String, String> {
    let all = items(db, plan_id).map_err(e)?;
    let i = all
        .iter()
        .find(|i| i.id == item_id && is_owner_step(i))
        .ok_or_else(|| "That is no choice about a step only the owner can do.".to_string())?;
    let options: Vec<String> = list(&i.body, "options");
    let modes: Vec<String> = list(&i.body, "modes");
    let shown: Vec<String> = options
        .iter()
        .enumerate()
        .map(|(n, o)| match modes.get(n).filter(|m| !m.is_empty()) {
            Some(m) => format!("- \"{o}\" means {m}"),
            None => format!("- \"{o}\""),
        })
        .collect();
    Ok(format!(
        "The owner answered a question in a plan's start form about a step only the owner can do. Read the owner's words by their \
meaning, in any language, and say which of three ways is meant for the run:\n\
- leave_open: the run may do the prep work the question names, then the step waits for the owner to do the rest;\n\
- skip: the run does not touch the step, the owner does it;\n\
- do_it: the run does the whole step like any other.\n\
Never guess: when the words do not say which, answer unclear.\n\nQUESTION: {}\nSTEPS: {}\nOFFERED ANSWERS\n{}\n\
THE OWNER'S WORDS: {said}\n\nAnswer with JSON only: {{\"mode\": \"leave_open | skip | do_it | unclear\"}}",
        i.words,
        i.steps.join(", "),
        shown.join("\n")
    ))
}

/// The reader's answer: the mode, or None when it is unclear (the window then asks the owner again).
pub fn mode_take(answer: &str) -> Option<db::OwnerMode> {
    let v = crate::plan::js::json_in(answer)?;
    db::OwnerMode::parse(v["mode"].as_str()?)
}

fn chosen_answer(a: &Option<&Answer>) -> Option<String> {
    a.and_then(|a| a.values.get("answer"))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn answer_words(kind: &str) -> &'static str {
    match kind {
        "login" | "secret" | "choice" => "given or skip",
        _ => "yes or no",
    }
}

/// Signs the form, once: every item has the owner's answer, or nothing is written. A given secret's value goes to
/// `put(project, name, value)` (the credential store) and nowhere else. Then every answer is a row: a grant for the
/// whole plan, a check for its step, a secret's name as a `secret-ref` fact; the timeline says what the owner signed.
pub fn sign(
    db: &Db,
    plan_id: i64,
    answers: &[Answer],
    put: &dyn Fn(&str, &str, &str) -> Result<(), String>,
) -> Result<Form, String> {
    sign_scoped(db, plan_id, answers, put, &Scope::default())
}

/// Signs for a run limited to `scope`: only the unanswered items the run reaches are asked and answered; the others
/// wait for a later run, and an item answered before is never asked or changed again.
pub fn sign_scoped(
    db: &Db,
    plan_id: i64,
    answers: &[Answer],
    put: &dyn Fn(&str, &str, &str) -> Result<(), String>,
    scope: &Scope,
) -> Result<Form, String> {
    let before = status(db, plan_id).map_err(e)?;
    if before.is_none() {
        return Err("No start form was proposed for this plan.".into());
    }
    let reopened = before.is_some_and(|(s, _)| s == "signed");
    let all = items(db, plan_id).map_err(e)?;
    let steps = db::steps(db, plan_id).map_err(e)?;
    let asked = |i: &Item| unanswered(i) && scope.reaches(i, &steps);
    if reopened && !all.iter().any(asked) {
        return Err("The start form was signed already; nothing in it is asked again. A change goes through the \
                    plan's chat."
            .into());
    }
    let mut problems = Vec::new();
    for a in answers {
        if !all.iter().any(|i| i.id == a.id) {
            problems.push(format!("item {} is not in this form", a.id));
        }
    }
    let mut chosen: Vec<(&Item, String, Option<&Answer>)> = Vec::new();
    // A left-to-steps choice is signed only when the owner typed his own answer; otherwise its default is recorded below.
    let owner_answered_left = |i: &Item| {
        left_to_steps(i)
            && i.answer.is_empty()
            && answers
                .iter()
                .any(|a| a.id == i.id && a.answer.trim().eq_ignore_ascii_case("given"))
    };
    for i in all.iter().filter(|i| asked(i) || owner_answered_left(i)) {
        let a = answers.iter().find(|a| a.id == i.id);
        let given = a
            .map(|a| a.answer.trim().to_lowercase())
            .unwrap_or_default();
        let ok = match i.kind.as_str() {
            "login" | "secret" | "choice" => {
                given == "given"
                    || given == "skip"
                    || (given == "found" && !item_found_in(i).is_empty())
            }
            _ => given == "yes" || given == "no",
        };
        if !ok {
            problems.push(format!(
                "\"{}\" has no answer ({})",
                i.words,
                answer_words(&i.kind)
            ));
            continue;
        }
        if given == "given" {
            let wanted: Vec<String> = if i.kind == "choice" {
                vec!["answer".to_string()]
            } else {
                i.secrets.clone()
            };
            let empty: Vec<&String> = wanted
                .iter()
                .filter(|n| {
                    a.and_then(|a| a.values.get(n.as_str()))
                        .is_none_or(|v| v.is_empty() || (i.kind == "choice" && v.trim().is_empty()))
                })
                .collect();
            if !empty.is_empty() {
                problems.push(format!(
                    "\"{}\": enter {}",
                    i.words,
                    empty
                        .iter()
                        .map(|n| n.as_str())
                        .collect::<Vec<_>>()
                        .join(" and ")
                ));
                continue;
            }
        }
        // An owner step's answer must mean one of the three ways, as a recorded setting: never asked of a model later.
        if given == "given" && is_owner_step(i) && owner_mode_of(i, &a).is_none() {
            problems.push(format!(
                "\"{}\": say whether the run leaves the step open for you, skips it, or does it",
                i.words
            ));
            continue;
        }
        chosen.push((i, given, a));
    }
    if !problems.is_empty() {
        return Err(format!(
            "The start form is not signed; nothing was written: {}.",
            problems.join("; ")
        ));
    }

    // The secrets first, to the credential store only: when one cannot be kept, nothing else is written.
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    for (i, given, a) in &chosen {
        if given == "given"
            && let Some(a) = a
        {
            for n in &i.secrets {
                put(&plan.project_id, n, &a.values[n])
                    .map_err(|err| format!("{n} could not be kept in the credential store ({err}); the form is not signed."))?;
            }
        }
    }

    let (
        mut granted,
        mut declined,
        mut given_names,
        mut skipped,
        mut checks,
        mut found,
        mut answered,
    ) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    for (i, given, a) in &chosen {
        let steps = if i.steps.is_empty() {
            String::new()
        } else {
            format!(" (step {})", i.steps.join(", "))
        };
        match (i.kind.as_str(), given.as_str()) {
            ("grant", "yes") => {
                let host = i.body["host"].as_str().unwrap_or_default();
                let target = i.body["target"].as_str().unwrap_or_default();
                let target = if host.is_empty() {
                    target.to_string()
                } else {
                    format!("{target} on {host}")
                };
                let why = if i.why.is_empty() {
                    format!("start form{steps}")
                } else {
                    format!("start form{steps}: {}", i.why)
                };
                let g = db::grant_add(
                    db,
                    plan_id,
                    &NewGrant {
                        step_id: None,
                        target_kind: i.body["target_kind"].as_str().unwrap_or_default(),
                        target: &target,
                        action: i.body["action"].as_str().unwrap_or_default(),
                        granted_by: "owner",
                        why: &why,
                    },
                )
                .map_err(e)?;
                granted.push(format!("{} (form item #{}, grant {})", i.words, i.id, g.id));
            }
            ("grant", _) => declined.push(i.words.clone()),
            ("check", "yes") => {
                let kind = i.body["check_kind"].as_str().unwrap_or_default();
                // A check made from a plain-words line takes that line's place: same check, same order, and the plan
                // file keeps the owner's words (`view::check_words` reads `text`).
                let old = match i.body["replaces_check_id"].as_i64() {
                    Some(id) => db::checks(db, plan_id, i.step_id)
                        .map_err(e)?
                        .into_iter()
                        .find(|c| c.id == id && c.kind == "words"),
                    None => None,
                };
                match old {
                    Some(old) => {
                        let mut spec = i.body["spec"].clone();
                        spec["text"] = json!(view::check_words(&old));
                        db::check_set(db, old.id, kind, &spec).map_err(e)?;
                        checks.push(format!(
                            "{} (form item #{}, check {})",
                            i.words, i.id, old.id
                        ));
                    }
                    None => {
                        let c = db::check_add(db, plan_id, i.step_id, kind, &i.body["spec"])
                            .map_err(e)?;
                        checks.push(format!("{} (form item #{}, check {})", i.words, i.id, c.id));
                    }
                }
            }
            ("check", _) => declined.push(i.words.clone()),
            ("choice", "given") => {
                let answer = chosen_answer(a).unwrap_or_default();
                let mut body = i.body.clone();
                body["answered"] = json!(answer);
                let mode = if is_owner_step(i) {
                    owner_mode_of(i, a)
                } else {
                    None
                };
                if let Some(m) = mode {
                    body["answered_mode"] = json!(m.as_str());
                    for step in owner_step_rows(db, plan_id, i).map_err(e)? {
                        db::owner_step_set(db, step.id, m).map_err(e)?;
                    }
                }
                update(db, i.id, &body, &i.why)?;
                db::fact_add(
                    db,
                    plan_id,
                    i.step_id,
                    super::runjudge::OWNER_FACT,
                    &match mode {
                        Some(m) => format!(
                            "The owner answered in the start form: {}: {answer} (the run applies this as: {})",
                            i.words,
                            m.as_str()
                        ),
                        None => format!(
                            "The owner answered in the start form: {}: {answer}",
                            i.words
                        ),
                    },
                    "",
                )
                .map_err(e)?;
                answered.push(format!("{}: {answer}", i.words));
            }
            (_, "found") => {
                let file = item_found_in(i);
                for n in &i.secrets {
                    let text = format!(
                        "{n}: use the value the project already holds in {file} (the owner's pick on the start form)"
                    );
                    db::fact_add(db, plan_id, i.step_id, "secret-ref", &text, "").map_err(e)?;
                }
                found.push(format!("{} (in {file})", i.words));
            }
            (_, "given") => {
                for n in &i.secrets {
                    let about = i.body["what"].as_str().unwrap_or_default();
                    let text = format!(
                        "{n}: {} (kept in the credential store; given in the start form)",
                        if about.is_empty() { &i.words } else { about }
                    );
                    db::fact_add(db, plan_id, i.step_id, "secret-ref", &text, "").map_err(e)?;
                    given_names.push(n.clone());
                }
            }
            _ => skipped.push(i.words.clone()),
        }
        db.conn()
            .execute(
                "UPDATE v2_start_items SET answer = ?2, answered_at = ?3 WHERE id = ?1",
                params![i.id, given, now()],
            )
            .map_err(e)?;
    }
    // Choices left to the steps and not answered: every step gets the default as a decision (never a question).
    for i in all
        .iter()
        .filter(|i| left_to_steps(i) && i.answer.is_empty())
    {
        if chosen.iter().any(|(c, _, _)| c.id == i.id) {
            continue;
        }
        let default = i.body["default"].as_str().unwrap_or_default().trim();
        db::fact_add(
            db,
            plan_id,
            i.step_id,
            "decision",
            &format!(
                "{}: {default} (left to the steps in the start form; the default the step uses, changeable later)",
                i.words
            ),
            "",
        )
        .map_err(e)?;
        db.conn()
            .execute(
                "UPDATE v2_start_items SET answer = 'left', answered_at = ?2 WHERE id = ?1",
                params![i.id, now()],
            )
            .map_err(e)?;
    }
    // The owner's choices for owner steps are applied by code now (a step the owner does is never started).
    super::ownerstep::apply_choices(db, plan_id).map_err(e)?;
    // What the owner said in the form's chat is his final word for the whole plan: every step reads it, and the plan's
    // judge answers a step's question from it instead of asking him again (Mac 2026-12-10, "Invoice totals": he gave
    // the currency sign in the chat and was asked for it again in the Inbox).
    let said_in_chat: Vec<String> = chat_lines(db, plan_id)
        .map_err(e)?
        .into_iter()
        .filter(|(l, _)| l.who == "owner" && !l.words.trim().is_empty())
        .map(|(l, _)| format!("\"{}\"", l.words.trim()))
        .collect();
    if !said_in_chat.is_empty() && !reopened {
        let text = format!(
            "In the start form's chat before the run, the owner said: {}",
            said_in_chat.join(" Then: ")
        );
        db::fact_add(db, plan_id, None, super::runjudge::OWNER_FACT, &text, "").map_err(e)?;
    }
    db.conn()
        .execute(
            "UPDATE v2_start_forms SET status = 'signed', signed_at = ?2 WHERE plan_id = ?1",
            params![plan_id, now()],
        )
        .map_err(e)?;
    let mut said = Vec::new();
    for (label, l) in [
        ("granted", &granted),
        ("said no to", &declined),
        ("given", &given_names),
        ("the project's own", &found),
        ("skipped", &skipped),
        ("checks added", &checks),
        ("answered", &answered),
    ] {
        if !l.is_empty() {
            said.push(format!("{label}: {}", l.join(", ")));
        }
    }
    // The answers go back to the plan's judge: it reads them with its first question of the run.
    super::runjudge::note(
        db,
        plan_id,
        None,
        None,
        "owner",
        &if said.is_empty() {
            "the owner confirmed the start form and started the run".to_string()
        } else {
            format!(
                "the owner confirmed the start form and started the run: {}",
                said.join("; ")
            )
        },
    )
    .map_err(e)?;
    note(
        db,
        plan_id,
        "owner",
        SIGNED_EVENT,
        &if said.is_empty() {
            "the owner signed the start form".to_string()
        } else {
            format!("the owner signed the start form: {}", said.join("; "))
        },
        json!({"granted": granted, "declined": declined, "given": given_names, "found": found, "skipped": skipped, "checks": checks}),
    )?;
    form_scoped(db, plan_id, scope)
        .map_err(e)?
        .ok_or_else(|| "The start form was not kept.".to_string())
}

// --- nothing in it is asked again --------------------------------------------------------------------------------------

/// The run's own wait: the proposed form is not signed, or a signed one still has an unanswered item the run's chosen
/// steps reach (an item for later steps waits for the run that reaches it).
pub fn waits_for(db: &Db, plan_id: i64, scope: &Scope) -> Res<Option<String>> {
    if let Some(why) = waits(db, plan_id)? {
        return Ok(Some(why));
    }
    let Some(f) = form_scoped(db, plan_id, scope)? else {
        return Ok(None);
    };
    Ok((f.status == "proposed").then(|| {
        "The start form has questions for this run's steps that are not answered yet: answer them once in the \
         window and the run goes on alone; nothing already answered is asked again."
            .to_string()
    }))
}

/// F58: the plan's newest run ended waiting for its start form (its wait line is newer than any run start), so the
/// form's signing starts that run again, as its words promise.
pub fn run_waited(db: &Db, plan_id: i64) -> Res<bool> {
    let c = db.conn();
    let newest = |event: &str| -> Res<i64> {
        c.query_row(
            "SELECT COALESCE(MAX(id), 0) FROM v2_timeline WHERE plan_id = ?1 AND event = ?2",
            params![plan_id, event],
            |r| r.get(0),
        )
    };
    let waited = newest(WAITS_EVENT)?;
    Ok(waited > 0 && waited > newest("run_started")?)
}

/// The run waits while a proposed form is not signed: what the owner reads. None when it is signed or there is none.
pub fn waits(db: &Db, plan_id: i64) -> Res<Option<String>> {
    Ok(status(db, plan_id)?.filter(|(s, _)| s == "proposed").map(|_| {
        "The start form is not signed yet: answer it once in the window and the run goes on alone; nothing in it is \
         asked again."
            .to_string()
    }))
}

/// A grant the owner said no to in the form that covers `op`: the words the asking step is answered with.
pub fn declined_grant(
    db: &Db,
    plan_id: i64,
    root: &Path,
    plan_file: &Path,
    op: &Op,
) -> Res<Option<String>> {
    if !signed(db, plan_id)? {
        return Ok(None);
    }
    let no: Vec<Item> = items(db, plan_id)?
        .into_iter()
        .filter(|i| i.kind == "grant" && i.answer == "no")
        .collect();
    let mut gate = Gate::new(root, plan_file);
    gate.grants = no
        .iter()
        .map(|i| {
            let host = i.body["host"].as_str().unwrap_or_default();
            let target = i.body["target"].as_str().unwrap_or_default();
            Grant {
                id: i.id,
                plan_id,
                step_id: None,
                target_kind: i.body["target_kind"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                target: if host.is_empty() {
                    target.to_string()
                } else {
                    format!("{target} on {host}")
                },
                action: i.body["action"].as_str().unwrap_or_default().to_string(),
                granted_by: "owner".into(),
                why: String::new(),
                ..Default::default()
            }
        })
        .collect();
    Ok(gate.grant_for(op).and_then(|g| no.iter().find(|i| i.id == g.id)).map(|i| {
        format!(
            "The owner said no to {} in the start form; it is not asked again. Do the step without it; when it cannot \
             be done without it, write the handover with what is left and end your turn.",
            i.words
        )
    }))
}

/// A secret (or a login's part) the form answered: given (it is in every step's environment) or skipped.
pub fn secret_answered(db: &Db, plan_id: i64, name: &str) -> Res<Option<String>> {
    if !signed(db, plan_id)? || name.is_empty() {
        return Ok(None);
    }
    let found = items(db, plan_id)?.into_iter().find(|i| {
        matches!(i.kind.as_str(), "login" | "secret") && i.secrets.iter().any(|n| n == name)
    });
    Ok(found.map(|i| {
        if i.answer == "given" {
            format!(
                "{name} was given in the start form: every step has it in its environment as ${name}. Use it; it is \
                 not asked again."
            )
        } else if i.answer == "found" {
            format!(
                "The owner chose the value the project already holds in {} for {name}: read it from there and use \
                 it; it is not asked again.",
                item_found_in(&i)
            )
        } else {
            format!(
                "The owner chose not to give {name} in the start form; it is not asked again. Do the step without it; \
                 when it cannot be done without it, write the handover with what is left and end your turn."
            )
        }
    }))
}

/// What a blocker or grant request asks, when the form answered it already: the words the asking step is answered
/// with, written to the timeline. None when the form did not answer it (then it is asked, as something new).
pub fn answered_before(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    run_id: Option<&str>,
    root: &Path,
    kind: &str,
    detail: &Value,
) -> Res<Option<String>> {
    let found = match kind {
        "grant" => {
            let (Some(k), Some(a)) = (
                Kind::parse(&text(detail, "target_kind")),
                Action::parse(&text(detail, "action")),
            ) else {
                return Ok(None);
            };
            let host = Some(text(detail, "host")).filter(|h| !h.is_empty());
            let op = Op {
                kind: k,
                target: text(detail, "target"),
                action: a,
                host,
            };
            let plan = db::plan_get(db, plan_id)?;
            declined_grant(db, plan_id, root, &root.join(&plan.file), &op)?
        }
        "secret" => secret_answered(db, plan_id, &text(detail, "name"))?,
        _ => None,
    };
    if let Some(w) = &found {
        db::timeline_add(
            db,
            plan_id,
            run_id,
            step_id,
            "runner",
            ANSWERED_BEFORE_EVENT,
            w,
            &json!({"kind": kind, "detail": detail}),
        )?;
    }
    Ok(found)
}

#[cfg(test)]
#[path = "startform_tests.rs"]
mod tests;
