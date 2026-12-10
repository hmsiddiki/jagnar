//! The brief interview (docs/RUNNER-V2.md section 2, "How the brief is made"; PLAN-RUNNER-V2 step 23). Writing a plan
//! is an interview, not a one-shot request: the design is settled before any code, and this is where questions belong,
//! so the run does not need to ask about it.
//!
//! - **The project first** (`start`). The plan agent (a read-only planner session, `env::ask_planner`) reads the
//!   project and the project's memory and names every open branch of the design: where it runs, where data lives, what
//!   is out of scope, what "done" means, hard limits. A branch the project answers comes with the file (or "memory")
//!   and the exact words that answer it.
//! - **Only proof settles it** (`proven`). The code reads that file itself: the words must be in it. Then the branch is
//!   a brief line with its reason ("the project says so: docs/SERVER.md: ...") and is never asked. A claim that cannot
//!   be proved is not taken; the branch stays open.
//! - **Looked up before it is asked** (`advance`). Before an open branch becomes the owner's question, the plan agent
//!   looks it up in the project once more (with the answers so far); a proved answer settles it there. So the owner is
//!   never asked what the project answers (V-20).
//! - **One plain question at a time** (`say`). The owner's words are read by their meaning, in any language, by the
//!   small model (`handover::ask_small`, Jagnar core's free models when it cannot answer): an answer becomes a line in
//!   its part of the brief with its reason (Design lines keep the why, so later agents know why WNMP, not only
//!   "WNMP"), and may open new branches, which are looked up the same way. A question is answered and the question
//!   stands. The code keeps no word list: unclear, unreadable or no model at all is asked again plainer, never guessed.
//! - **Agreed in parts, once** (`say` in the agree stage). When no branch is left open, the brief is shown part by
//!   part (goal, design, constraints, not doing, done when). The owner agrees each part, or says what to change and
//!   sees it again; an agreed part is not asked again. When every part is agreed the brief is written to the plan
//!   (`v2_plans.brief`) and the timeline says so. From then on only a plan change (`change.rs`) changes it.
//! - **The steps are written within it** (`steps_prompt`): the planner's prompt (`slices.rs`) with the agreed brief;
//!   `slices::write` asks for the steps, checks them and keeps them.
//!
//! No counters anywhere: the owner may talk, be asked again or change a part as often as he likes.

use super::change::BRIEF_PARTS;
use super::checks;
use super::db::{self, Brief, Decision, Res};
use crate::plan::env::{MemoryUse, PlannerAsk, RunEnv, ask_planner};
use crate::plan::routing::AgentModel;
use crate::plan::turn::TurnSetup;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const STARTED_EVENT: &str = "interview_started";
/// A branch the project answers, with the file and words that prove it.
pub const PROJECT_EVENT: &str = "interview_project_answered";
/// The plan agent said the project answers a branch, but its words are not in the file it named.
pub const NOT_PROVEN_EVENT: &str = "interview_not_proven";
/// A branch looked up in the project before it is asked: nothing there answers it.
pub const LOOKED_UP_EVENT: &str = "interview_looked_up";
pub const ASKED_EVENT: &str = "interview_asked";
pub const OWNER_EVENT: &str = "interview_owner";
pub const ANSWER_EVENT: &str = "interview_answered";
pub const READ_EVENT: &str = "interview_read";
/// A branch settled by the owner's answer.
pub const SETTLED_EVENT: &str = "interview_settled";
pub const PART_CHANGED_EVENT: &str = "brief_part_changed";
pub const PART_AGREED_EVENT: &str = "brief_part_agreed";
pub const AGREED_EVENT: &str = "brief_agreed";

/// The plan agent's role when it reads the project for the brief (tests find its question by these words).
pub const OPEN_SYSTEM: &str = "You are the plan agent. Before any plan is written, you settle its design with the \
owner. Read the project read-only (its files, docs, config and the project memory below) as much as you need; change \
nothing. Name the plan's goal in one or two sentences, and every open branch of its design: where it runs, where its \
data lives, what is out of scope, what \"done\" means (a check that can be run), and hard limits. For each branch the \
project itself answers, give the answer with the file that says it (a path in the project, or \"memory\") and the exact \
words from it, copied as they are: the owner is never asked what the project answers. For each other branch, give one \
plain question the owner can answer, with options when there are clear ones. Answer with JSON only: {\"goal\": \
\"...\", \"branches\": [{\"part\": \"design\" | \"constraints\" | \"not_doing\" | \"done_when\", \"topic\": \"<the branch, \
in a few words>\", \"question\": \"<one plain question>\", \"options\": [\"...\"], \"answer\": \"<only when the project \
answers it: the brief line>\", \"why\": \"<the reason>\", \"source\": \"<the file, or memory>\", \"quote\": \"<the exact \
words>\"}]}.";

/// The plan agent's role when it looks a branch up once more before the owner is asked.
pub const LOOKUP_SYSTEM: &str = "You are the plan agent. Before the owner is asked a question about a plan's design, \
look it up in the project read-only (its files, docs, config and the project memory below); change nothing. Answer \
with JSON only: {\"answered\": true, \"answer\": \"<the brief line>\", \"why\": \"<the reason>\", \"source\": \"<the file \
in the project, or memory>\", \"quote\": \"<the exact words from it that answer the question, copied as they are>\"} \
when the project answers it, else {\"answered\": false}. Never guess: answered is true only when the project says it.";

/// The small model's role when it reads the owner's reply to a question.
pub const READER_SYSTEM: &str = "You read the owner's reply to one question about a plan's design, by its meaning, in \
any language. Answer with JSON only: {\"meaning\": \"answer\" | \"talk\" | \"unclear\", \"line\": \"<for answer: the \
decision as one brief line, in plain English>\", \"why\": \"<for answer: the reason, from the owner's words or what \
they rest on>\", \"opens\": [{\"part\": \"design\" | \"constraints\" | \"not_doing\" | \"done_when\", \"topic\": \"...\", \
\"question\": \"...\", \"options\": [\"...\"]}], \"answer\": \"<for talk: your answer in plain words>\", \"plainer\": \
\"<when unclear: one plainer question, in the owner's language>\"}. \"answer\" means the reply clearly settles the \
question (opens: new design branches the answer leaves open, if any). \"talk\" is a question or a remark that settles \
nothing: answer it. Never guess: when the reply does not clearly do one of these, meaning is \"unclear\".";

/// The small model's role when it reads the owner's reply to a brief part shown for agreement.
pub const PART_SYSTEM: &str = "You read the owner's reply to one part of a plan's brief shown for agreement, by its \
meaning, in any language. Answer with JSON only: {\"meaning\": \"confirm\" | \"change\" | \"talk\" | \"unclear\", \
\"lines\": [{\"text\": \"...\", \"why\": \"...\"}], \"answer\": \"<for talk: your answer in plain words>\", \"plainer\": \
\"<when unclear: one plainer question, in the owner's language>\"}. \"confirm\" means the reply clearly agrees to the \
part as shown. \"change\" means it clearly asks for the part to be different: give the whole part as it should be in \
lines (each with its reason). \"talk\" is a question or a remark: answer it. Never guess: when the reply does not \
clearly do one of these, meaning is \"unclear\".";

const CHAT_TEXT: usize = 6000;
const MEMORY_TEXT: usize = 6000;

/// One branch of the design: open until the project or the owner settles it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Branch {
    /// Counted from 1, in the order the branches were found.
    pub id: usize,
    /// design / constraints / not_doing / done_when
    pub part: String,
    pub topic: String,
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
    /// open / project / owner
    pub status: String,
    /// The brief line that settles it.
    #[serde(default)]
    pub line: String,
    #[serde(default)]
    pub why: String,
    /// For a branch the project settled: the file (or "memory") and the words that prove it.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub quote: String,
    /// Looked up in the project once more before it is asked.
    #[serde(default)]
    pub looked_up: bool,
}

/// An interview, kept in `v2_interviews` until the brief is agreed (and after, as its record).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub goal: String,
    pub branches: Vec<Branch>,
    /// questions / agree / agreed
    pub stage: String,
    /// The brief as it will be, made when no branch is left open; the owner agrees it part by part.
    #[serde(default)]
    pub draft: Brief,
    /// The parts the owner agreed, in order.
    #[serde(default)]
    pub agreed: Vec<String>,
}

/// What the interview says next.
#[derive(Clone, Debug, PartialEq)]
pub enum Turn {
    /// One plain question about an open branch (with its options).
    Question(String),
    /// A part of the brief shown for the owner's agreement.
    Part(String),
    /// The owner asked something: the answer, and what stays open.
    Talk(String),
    /// Asked again, plainer: the words were not clear, could not be read, or no model read them. Nothing changed.
    Ask(String),
    /// Every part agreed: the brief, written to the plan.
    Agreed(String),
}

impl Turn {
    /// What the window shows.
    pub fn words(&self) -> String {
        match self {
            Turn::Question(t) | Turn::Part(t) | Turn::Talk(t) | Turn::Ask(t) | Turn::Agreed(t) => {
                t.clone()
            }
        }
    }
}

/// Where the interview works: the database, the project (read through the run env), the agent setup, the plan agent's
/// model (reads the project) and the model that reads the owner's words (Jagnar core's free models when it cannot).
pub struct Interviewer<'a> {
    pub db: &'a Db,
    pub env: &'a dyn RunEnv,
    pub setup: &'a TurnSetup,
    pub model: &'a str,
    pub reader: &'a str,
}

// --- reading the models' answers -------------------------------------------------------------------------------------

/// A branch as the plan agent (or the reader's "opens") gives it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Found {
    #[serde(default)]
    pub part: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub quote: String,
}

/// The plan agent's look at the project: the goal and the branches. None when it cannot be read.
pub fn parse_open(answer: &str) -> Option<(String, Vec<Found>)> {
    let v = crate::plan::js::json_in(answer)?;
    let branches = match v.get("branches") {
        None | Some(Value::Null) => Vec::new(),
        Some(b) => found_list(b)?,
    };
    Some((text(&v, "goal"), branches))
}

fn found_list(v: &Value) -> Option<Vec<Found>> {
    let mut out = Vec::new();
    for b in v.as_array()? {
        let mut f: Found = serde_json::from_value(b.clone()).ok()?;
        f.part = f.part.trim().to_lowercase().replace([' ', '-'], "_");
        out.push(f);
    }
    Some(out)
}

/// The plan agent's look-up of one branch: Some(answer) when it says the project answers it, None when it does not.
/// Err when it cannot be read.
pub fn parse_lookup(answer: &str) -> Result<Option<Found>, String> {
    let v = crate::plan::js::json_in(answer).ok_or("its answer could not be read")?;
    match v.get("answered") {
        Some(Value::Bool(true)) => Ok(Some(Found {
            answer: text(&v, "answer"),
            why: text(&v, "why"),
            source: text(&v, "source"),
            quote: text(&v, "quote"),
            ..Default::default()
        })),
        Some(Value::Bool(false)) => Ok(None),
        _ => Err("its answer says neither answered true nor false".into()),
    }
}

/// What the reader read in the owner's reply to a question or a part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// answer / talk / unclear (a question); confirm / change / talk / unclear (a part)
    pub meaning: String,
    pub line: String,
    pub why: String,
    pub opens: Vec<Found>,
    pub lines: Vec<Decision>,
    pub answer: String,
    pub plainer: String,
}

/// The reader's answer, read against the meanings it may have. None when it cannot be read (then the owner is asked
/// again).
pub fn parse_reading(answer: &str, meanings: &[&str]) -> Option<Reading> {
    let v = crate::plan::js::json_in(answer)?;
    let meaning = v.get("meaning")?.as_str()?.trim().to_lowercase();
    if !meanings.contains(&meaning.as_str()) {
        return None;
    }
    let opens = match v.get("opens") {
        None | Some(Value::Null) => Vec::new(),
        Some(o) => found_list(o)?,
    };
    let lines = match v.get("lines") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|l| match l {
                Value::String(s) => Some(Decision {
                    text: s.trim().to_string(),
                    why: String::new(),
                }),
                Value::Object(_) => Some(Decision {
                    text: text(l, "text"),
                    why: text(l, "why"),
                }),
                _ => None,
            })
            .filter(|d| !d.text.is_empty())
            .collect(),
        Some(_) => return None,
    };
    Some(Reading {
        meaning,
        line: text(&v, "line"),
        why: text(&v, "why"),
        opens,
        lines,
        answer: text(&v, "answer"),
        plainer: text(&v, "plainer"),
    })
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

// --- proof --------------------------------------------------------------------------------------------------------------

fn plain(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The words the plan agent quoted are in the file it named (or in the project's memory): then the project answers
/// the branch. Err says why not.
pub fn proven(env: &dyn RunEnv, source: &str, quote: &str) -> Result<(), String> {
    let source = source.trim();
    let q = plain(quote.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace()));
    if source.is_empty() {
        return Err("it names no file".into());
    }
    if q.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
        return Err(format!("it quotes no words from {source}"));
    }
    if source.eq_ignore_ascii_case("memory") {
        return if env.project_memory().iter().any(|m| plain(m).contains(&q)) {
            Ok(())
        } else {
            Err("the project memory does not say it".into())
        };
    }
    let path = source.trim_start_matches("./");
    // A rooted path ("/etc/hosts", "C:\\x") is outside: on Windows "/etc/hosts" has a root but is not absolute.
    let p = std::path::Path::new(path);
    if p.is_absolute()
        || p.has_root()
        || p.components()
            .any(|c| matches!(c, std::path::Component::Prefix(_)))
        || path.split(['/', '\\']).any(|p| p == "..")
    {
        return Err(format!("{source} is outside the project"));
    }
    let file = env
        .read(path)
        .map_err(|e| format!("{source} cannot be read ({e})"))?;
    if plain(&file.text).contains(&q) {
        Ok(())
    } else {
        Err(format!(
            "{source} does not say \"{}\"",
            checks::tail(quote.trim(), 200)
        ))
    }
}

fn project_why(why: &str, source: &str, quote: &str) -> String {
    let proof = format!(
        "the project says so: {}: \"{}\"",
        source.trim(),
        quote.trim()
    );
    if why.trim().is_empty() {
        proof
    } else {
        format!("{} ({proof})", why.trim().trim_end_matches('.'))
    }
}

// --- storage ------------------------------------------------------------------------------------------------------------

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

/// The plan's interview, if one was started.
pub fn get(db: &Db, plan_id: i64) -> Res<Option<(String, State)>> {
    let row: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT request, state FROM v2_interviews WHERE plan_id = ?1",
            [plan_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(request, s)| (request, serde_json::from_str(&s).unwrap_or_default())))
}

fn save(db: &Db, plan_id: i64, request: Option<&str>, s: &State) -> Res<()> {
    let state = serde_json::to_string(s).unwrap_or_else(|_| "{}".into());
    let t = now();
    match request {
        Some(r) => db.conn().execute(
            "INSERT INTO v2_interviews (plan_id, request, state, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT (plan_id) DO UPDATE SET request = ?2, state = ?3, created_at = ?4, updated_at = ?4",
            params![plan_id, r, state, t],
        )?,
        None => db
            .conn()
            .execute("UPDATE v2_interviews SET state = ?2, updated_at = ?3 WHERE plan_id = ?1", params![plan_id, state, t])?,
    };
    Ok(())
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

// --- the plan agent -----------------------------------------------------------------------------------------------------

pub(super) fn ask_plan_agent(
    iv: &Interviewer,
    system: &str,
    title: &str,
    prompt: &str,
) -> Result<String, String> {
    let (agent, model) = iv.setup.route(iv.model);
    let a = PlannerAsk {
        prompt: if system.is_empty() {
            prompt.to_string()
        } else {
            format!("{system}\n\n{prompt}")
        },
        model,
        title: title.to_string(),
        agent: agent.clone(),
        base_url: iv.setup.base_url.clone(),
        effort: None,
        lean: false,
        index_tools: true,
        setup: iv.setup.setups.get(&agent).cloned(),
    };
    ask_planner(iv.env, MemoryUse::default(), &a, &mut |_| {}).map(|a| a.text)
}

fn memory_text(env: &dyn RunEnv) -> String {
    let lines = env.project_memory();
    if lines.is_empty() {
        return "The project memory is empty.".into();
    }
    let all = lines
        .iter()
        .map(|l| format!("- {}", l.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    format!("The project memory:\n{}", checks::tail(&all, MEMORY_TEXT))
}

/// The brief lines settled so far, each with its reason and where it came from.
fn settled_text(s: &State) -> String {
    let mut lines = vec![format!("- goal: {}", s.goal)];
    for b in s.branches.iter().filter(|b| b.status != "open") {
        let from = if b.status == "project" {
            format!("the project, {}", b.source)
        } else {
            "the owner".into()
        };
        lines.push(format!(
            "- {}: {} (why: {}; from {from})",
            b.part, b.line, b.why
        ));
    }
    lines.join("\n")
}

fn open_prompt(env: &dyn RunEnv, request: &str, brief: &Brief) -> String {
    let mut p = format!(
        "The plan the owner asks for:\n{}\n\n{}\n",
        request.trim(),
        memory_text(env)
    );
    if *brief != Brief::default() {
        p.push_str(&format!(
            "\nThe plan's brief so far:\n{}\n",
            brief_text(brief)
        ));
    }
    p
}

fn lookup_prompt(env: &dyn RunEnv, request: &str, s: &State, b: &Branch) -> String {
    format!(
        "The plan the owner asks for:\n{}\n\nSettled so far:\n{}\n\n{}\n\nThe question for the owner ({}, about {}):\n{}\n",
        request.trim(),
        settled_text(s),
        memory_text(env),
        b.part,
        b.topic,
        b.question
    )
}

const FOUND_PARTS: &[&str] = &["design", "constraints", "not_doing", "done_when"];

/// A branch found by the plan agent or opened by an answer: settled by the project when its words are proved in the
/// file it names, else open.
fn take(iv: &Interviewer, plan_id: i64, s: &mut State, f: Found) -> Result<(), String> {
    let part = if FOUND_PARTS.contains(&f.part.as_str()) {
        f.part.clone()
    } else {
        "design".to_string()
    };
    let topic = if f.topic.is_empty() {
        f.question.clone()
    } else {
        f.topic.clone()
    };
    if topic.is_empty() && f.answer.is_empty() {
        return Ok(());
    }
    let question = if f.question.is_empty() {
        format!("{topic}: what should it be?")
    } else {
        f.question.clone()
    };
    let mut b = Branch {
        id: s.branches.len() + 1,
        part,
        topic,
        question,
        options: f
            .options
            .iter()
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
            .collect(),
        status: "open".into(),
        ..Default::default()
    };
    if !f.answer.is_empty() {
        match proven(iv.env, &f.source, &f.quote) {
            Ok(()) => settle_by_project(iv.db, plan_id, &mut b, &f)?,
            Err(why) => note(
                iv.db,
                plan_id,
                "runner",
                NOT_PROVEN_EVENT,
                &format!(
                    "not taken from the project ({}): {why}; it stays open",
                    b.topic
                ),
                json!({"branch": b.id, "answer": f.answer, "source": f.source, "quote": f.quote}),
            )?,
        }
    }
    s.branches.push(b);
    Ok(())
}

fn settle_by_project(db: &Db, plan_id: i64, b: &mut Branch, f: &Found) -> Result<(), String> {
    b.status = "project".into();
    b.line = f.answer.trim().to_string();
    b.why = project_why(&f.why, &f.source, &f.quote);
    b.source = f.source.trim().to_string();
    b.quote = f.quote.trim().to_string();
    note(
        db,
        plan_id,
        "runner",
        PROJECT_EVENT,
        &format!("the project answers {}: {} ({})", b.topic, b.line, b.source),
        json!({"branch": b.id, "part": b.part, "line": b.line, "why": b.why, "source": b.source, "quote": b.quote}),
    )
}

// --- the interview ------------------------------------------------------------------------------------------------------

/// Starts the interview for a plan: the plan agent reads the project and names the goal and the open branches; what the
/// project answers (proved in its files) is settled, and the first branch the project does not answer is asked. A brief
/// already agreed is not interviewed again (a plan change changes it). The plan agent unable to answer is an error and
/// nothing is kept.
pub fn start(iv: &Interviewer, plan_id: i64, request: &str) -> Result<Turn, String> {
    let db = iv.db;
    if get(db, plan_id)
        .map_err(e)?
        .is_some_and(|(_, s)| s.stage == "agreed")
    {
        return Err(
            "The brief of this plan is agreed; a change to it goes through the plan's chat.".into(),
        );
    }
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    let answer = ask_plan_agent(
        iv,
        OPEN_SYSTEM,
        "Plan: reading the project for the brief",
        &open_prompt(iv.env, request, &plan.brief),
    )
    .map_err(|err| format!("The plan agent could not read the project: {err}"))?;
    let (goal, found) = parse_open(&answer)
        .ok_or("The plan agent's look at the project could not be read; nothing was kept.")?;
    let mut s = State {
        goal: if goal.is_empty() {
            request.trim().to_string()
        } else {
            goal
        },
        stage: "questions".into(),
        ..Default::default()
    };
    save(db, plan_id, Some(request), &s).map_err(e)?;
    note(
        db,
        plan_id,
        "runner",
        STARTED_EVENT,
        &format!(
            "brief interview started: {}",
            checks::tail(request.trim(), 300)
        ),
        json!({"request": request}),
    )?;
    for f in found {
        take(iv, plan_id, &mut s, f)?;
    }
    let turn = advance(iv, plan_id, request, &mut s)?;
    save(db, plan_id, None, &s).map_err(e)?;
    note(
        db,
        plan_id,
        "runner",
        ANSWER_EVENT,
        &checks::tail(&turn.words(), 400),
        json!({"text": turn.words()}),
    )?;
    Ok(turn)
}

/// The next thing to say: the first open branch, looked up in the project once more first (a proved answer settles it
/// and the next one is taken), else the first brief part not yet agreed.
fn advance(iv: &Interviewer, plan_id: i64, request: &str, s: &mut State) -> Result<Turn, String> {
    while let Some(i) = s.branches.iter().position(|b| b.status == "open") {
        if s.branches[i].looked_up {
            return Ok(Turn::Question(question_words(&s.branches[i])));
        }
        s.branches[i].looked_up = true;
        let b = s.branches[i].clone();
        let title = format!(
            "Plan: looking up \"{}\" in the project",
            checks::tail(&b.topic, 60)
        );
        let looked = ask_plan_agent(
            iv,
            LOOKUP_SYSTEM,
            &title,
            &lookup_prompt(iv.env, request, s, &b),
        )
        .and_then(|t| parse_lookup(&t));
        let why_asked = match looked {
            Ok(Some(f)) if !f.answer.is_empty() => match proven(iv.env, &f.source, &f.quote) {
                Ok(()) => {
                    settle_by_project(iv.db, plan_id, &mut s.branches[i], &f)?;
                    continue;
                }
                Err(why) => {
                    note(
                        iv.db,
                        plan_id,
                        "runner",
                        NOT_PROVEN_EVENT,
                        &format!(
                            "not taken from the project ({}): {why}; it is asked",
                            b.topic
                        ),
                        json!({"branch": b.id, "answer": f.answer, "source": f.source, "quote": f.quote}),
                    )?;
                    "its answer from the project could not be proved".to_string()
                }
            },
            Ok(_) => "the project does not answer it".to_string(),
            Err(err) => format!("it could not be looked up ({err})"),
        };
        note(
            iv.db,
            plan_id,
            "runner",
            LOOKED_UP_EVENT,
            &format!("{}: {why_asked}", b.topic),
            json!({"branch": b.id}),
        )?;
        let q = question_words(&s.branches[i]);
        note(
            iv.db,
            plan_id,
            "runner",
            ASKED_EVENT,
            &q,
            json!({"branch": b.id, "text": q}),
        )?;
        return Ok(Turn::Question(q));
    }
    if s.stage == "questions" {
        s.stage = "agree".into();
        s.draft = draft(s);
    }
    Ok(match next_part(s) {
        Some(p) => Turn::Part(part_card(s, p)),
        None => Turn::Agreed(brief_text(&s.draft)),
    })
}

fn question_words(b: &Branch) -> String {
    let mut q = b.question.clone();
    for (i, o) in b.options.iter().enumerate() {
        q.push_str(&format!("\n{}. {o}", i + 1));
    }
    q
}

/// The brief as the branches settled it.
fn draft(s: &State) -> Brief {
    let mut b = Brief {
        goal: s.goal.clone(),
        ..Default::default()
    };
    for br in s
        .branches
        .iter()
        .filter(|b| b.status != "open" && !b.line.is_empty())
    {
        match br.part.as_str() {
            "constraints" => b.constraints.push(br.line.clone()),
            "not_doing" => b.not_doing.push(br.line.clone()),
            "done_when" => b.done_when.push(br.line.clone()),
            _ => b.design.push(Decision {
                text: br.line.clone(),
                why: br.why.clone(),
            }),
        }
    }
    b
}

fn next_part(s: &State) -> Option<&'static str> {
    BRIEF_PARTS
        .iter()
        .copied()
        .find(|p| !s.agreed.iter().any(|a| a == p))
}

fn part_title(part: &str) -> &'static str {
    match part {
        "goal" => "Goal",
        "design" => "Design",
        "constraints" => "Constraints",
        "not_doing" => "Not doing",
        _ => "Done when",
    }
}

fn part_lines(b: &Brief, part: &str) -> Vec<String> {
    match part {
        "goal" => vec![b.goal.clone()]
            .into_iter()
            .filter(|g| !g.is_empty())
            .collect(),
        "design" => b
            .design
            .iter()
            .map(|d| {
                if d.why.is_empty() {
                    d.text.clone()
                } else {
                    format!("{} Why: {}", d.text, d.why)
                }
            })
            .collect(),
        "constraints" => b.constraints.clone(),
        "not_doing" => b.not_doing.clone(),
        _ => b.done_when.clone(),
    }
}

/// One part of the brief, shown for the owner's agreement.
pub fn part_card(s: &State, part: &str) -> String {
    let n = BRIEF_PARTS
        .iter()
        .position(|p| *p == part)
        .map_or(0, |i| i + 1);
    let lines = part_lines(&s.draft, part);
    let body = if lines.is_empty() {
        "- (none)".to_string()
    } else {
        lines
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "The brief, part {n} of {}: {}\n{body}\nDo you agree with this part, or what should change in it?",
        BRIEF_PARTS.len(),
        part_title(part)
    )
}

/// The brief in the plan's words (docs/RUNNER-V2.md section 2).
pub fn brief_text(b: &Brief) -> String {
    let mut out = vec![format!("Goal: {}", b.goal)];
    for part in ["done_when", "design", "not_doing", "constraints"] {
        let lines = part_lines(b, part);
        out.push(format!("{}:", part_title(part)));
        if lines.is_empty() {
            out.push("- (none)".into());
        }
        out.extend(lines.into_iter().map(|l| format!("- {l}")));
    }
    out.join("\n")
}

/// The interview so far, oldest first, the newest part kept when it is long.
pub fn transcript(db: &Db, plan_id: i64) -> Res<String> {
    let mut lines = Vec::new();
    for ev in db::timeline(db, plan_id, 0)? {
        let t = ev.data["text"]
            .as_str()
            .unwrap_or(&ev.reason)
            .trim()
            .to_string();
        match ev.event.as_str() {
            OWNER_EVENT => lines.push(format!("Owner: {t}")),
            ANSWER_EVENT => lines.push(format!("Jagnar: {t}")),
            _ => {}
        }
    }
    Ok(checks::tail(&lines.join("\n"), CHAT_TEXT))
}

/// What the interview shows now (the open question or the part waiting), with no model asked. None when no interview
/// was started.
pub fn current(db: &Db, plan_id: i64) -> Result<Option<Turn>, String> {
    let Some((_, s)) = get(db, plan_id).map_err(e)? else {
        return Ok(None);
    };
    Ok(Some(match s.stage.as_str() {
        "agreed" => Turn::Agreed(brief_text(&s.draft)),
        "agree" => match next_part(&s) {
            Some(p) => Turn::Part(part_card(&s, p)),
            None => Turn::Agreed(brief_text(&s.draft)),
        },
        _ => match s.branches.iter().find(|b| b.status == "open") {
            Some(b) => Turn::Question(question_words(b)),
            None => Turn::Ask("The interview has no open question; say anything to go on.".into()),
        },
    }))
}

/// The owner's words in the interview, read by their meaning: an answer to the open question (or a reply to the part
/// waiting for agreement). Every word goes in the plan's timeline.
pub fn say(iv: &Interviewer, plan_id: i64, words: &str) -> Result<Turn, String> {
    let db = iv.db;
    let words = words.trim();
    let (request, mut s) = get(db, plan_id)
        .map_err(e)?
        .ok_or("No brief interview was started for this plan.")?;
    if s.stage == "agreed" {
        return Err(
            "The brief of this plan is agreed; a change to it goes through the plan's chat.".into(),
        );
    }
    let history = transcript(db, plan_id).map_err(e)?;
    note(
        db,
        plan_id,
        "owner",
        OWNER_EVENT,
        words,
        json!({"text": words}),
    )?;
    let turn = match s.branches.iter().position(|b| b.status == "open") {
        Some(i) if s.stage == "questions" => {
            answer_question(iv, plan_id, &request, &mut s, i, &history, words)?
        }
        // Nothing open and no part shown yet: the first part is shown, the words are not read as agreeing to it.
        None if s.stage == "questions" => advance(iv, plan_id, &request, &mut s)?,
        _ => answer_part(iv, plan_id, &mut s, &history, words)?,
    };
    save(db, plan_id, None, &s).map_err(e)?;
    note(
        db,
        plan_id,
        "runner",
        ANSWER_EVENT,
        &checks::tail(&turn.words(), 400),
        json!({"text": turn.words()}),
    )?;
    Ok(turn)
}

fn read(
    iv: &Interviewer,
    plan_id: i64,
    system: &str,
    title: &str,
    prompt: &str,
    meanings: &[&str],
) -> Result<Option<Reading>, String> {
    let (by, reading) =
        match super::handover::ask_small(iv.env, iv.setup, iv.reader, system, title, prompt) {
            Ok((by, t, _)) => (by, parse_reading(&t, meanings)),
            Err(err) => (format!("no model ({err})"), None),
        };
    let said = reading
        .as_ref()
        .map_or("could not be read".to_string(), |r| r.meaning.clone());
    note(
        iv.db,
        plan_id,
        "runner",
        READ_EVENT,
        &format!("the owner's words read as {said} (by {by})"),
        json!({"by": by, "meaning": reading.as_ref().map(|r| r.meaning.clone())}),
    )?;
    Ok(reading)
}

fn answer_question(
    iv: &Interviewer,
    plan_id: i64,
    request: &str,
    s: &mut State,
    i: usize,
    history: &str,
    words: &str,
) -> Result<Turn, String> {
    let b = s.branches[i].clone();
    let mut p = format!(
        "The plan:\n{}\n\nSettled so far:\n{}\n\nThe open question ({}, about {}):\n{}\n",
        request.trim(),
        settled_text(s),
        b.part,
        b.topic,
        question_words(&b)
    );
    if !history.trim().is_empty() {
        p.push_str(&format!("\nThe interview so far:\n{}\n", history.trim()));
    }
    p.push_str(&format!("\nThe owner's reply:\n{words}\n"));
    let reading = read(
        iv,
        plan_id,
        READER_SYSTEM,
        "Plan: reading your answer for the brief",
        &p,
        &["answer", "talk", "unclear"],
    )?;
    let q = question_words(&b);
    Ok(match reading {
        Some(r) if r.meaning == "answer" && !r.line.is_empty() => {
            let br = &mut s.branches[i];
            br.status = "owner".into();
            br.line = r.line.clone();
            br.why = if r.why.is_empty() {
                format!("the owner's answer: \"{}\"", checks::tail(words, 300))
            } else {
                r.why.clone()
            };
            note(
                iv.db,
                plan_id,
                "owner",
                SETTLED_EVENT,
                &format!("{}: {} (why: {})", br.topic, br.line, br.why),
                json!({"branch": br.id, "part": br.part, "line": br.line, "why": br.why}),
            )?;
            for f in r.opens {
                take(iv, plan_id, s, f)?;
            }
            advance(iv, plan_id, request, s)?
        }
        Some(r) if r.meaning == "talk" && !r.answer.is_empty() => Turn::Talk(format!(
            "{}\n\nStill open: {q}",
            checks::tail(&r.answer, 4000)
        )),
        Some(r) if !r.plainer.is_empty() => Turn::Ask(r.plainer),
        _ => Turn::Ask(format!("I could not read that as an answer. {q}")),
    })
}

fn answer_part(
    iv: &Interviewer,
    plan_id: i64,
    s: &mut State,
    history: &str,
    words: &str,
) -> Result<Turn, String> {
    let Some(part) = next_part(s) else {
        return agree(iv.db, plan_id, s);
    };
    let card = part_card(s, part);
    let mut p = format!(
        "The brief as it stands:\n{}\n\nThe part shown for agreement:\n{card}\n",
        brief_text(&s.draft)
    );
    if !history.trim().is_empty() {
        p.push_str(&format!("\nThe interview so far:\n{}\n", history.trim()));
    }
    p.push_str(&format!("\nThe owner's reply:\n{words}\n"));
    let reading = read(
        iv,
        plan_id,
        PART_SYSTEM,
        "Plan: reading your reply about the brief",
        &p,
        &["confirm", "change", "talk", "unclear"],
    )?;
    Ok(match reading {
        Some(r) if r.meaning == "confirm" => {
            s.agreed.push(part.to_string());
            note(
                iv.db,
                plan_id,
                "owner",
                PART_AGREED_EVENT,
                &format!("brief part agreed: {}", part_title(part)),
                json!({"part": part}),
            )?;
            match next_part(s) {
                Some(next) => Turn::Part(part_card(s, next)),
                None => agree(iv.db, plan_id, s)?,
            }
        }
        Some(r) if r.meaning == "change" && !(part == "goal" && r.lines.is_empty()) => {
            set_part(&mut s.draft, part, r.lines, words);
            let shown = part_lines(&s.draft, part);
            note(
                iv.db,
                plan_id,
                "owner",
                PART_CHANGED_EVENT,
                &format!(
                    "brief part changed: {}: {}",
                    part_title(part),
                    shown.join("; ")
                ),
                json!({"part": part, "lines": shown}),
            )?;
            Turn::Part(part_card(s, part))
        }
        Some(r) if r.meaning == "talk" && !r.answer.is_empty() => {
            Turn::Talk(format!("{}\n\n{card}", checks::tail(&r.answer, 4000)))
        }
        Some(r) if !r.plainer.is_empty() => Turn::Ask(r.plainer),
        _ => Turn::Ask(format!("I could not read that. {card}")),
    })
}

fn set_part(b: &mut Brief, part: &str, lines: Vec<Decision>, words: &str) {
    let texts = || lines.iter().map(|d| d.text.clone()).collect::<Vec<_>>();
    match part {
        "goal" => b.goal = texts().join(" "),
        "design" => {
            b.design = lines
                .iter()
                .map(|d| Decision {
                    text: d.text.clone(),
                    why: if d.why.is_empty() {
                        format!("the owner's words: \"{}\"", checks::tail(words, 300))
                    } else {
                        d.why.clone()
                    },
                })
                .collect()
        }
        "constraints" => b.constraints = texts(),
        "not_doing" => b.not_doing = texts(),
        _ => b.done_when = texts(),
    }
}

/// Every part agreed: the brief is written to the plan and the interview is done.
fn agree(db: &Db, plan_id: i64, s: &mut State) -> Result<Turn, String> {
    s.stage = "agreed".into();
    db::plan_set_brief(db, plan_id, &s.draft).map_err(e)?;
    let t = brief_text(&s.draft);
    note(
        db,
        plan_id,
        "owner",
        AGREED_EVENT,
        "the owner agreed the brief",
        json!({"brief": s.draft, "text": t}),
    )?;
    Ok(Turn::Agreed(t))
}

/// The planner's prompt for the plan's steps (`slices::planner_prompt`: thin end-to-end slices, numbered requirements,
/// checks the runner runs itself), written within the agreed brief. Before the brief is agreed there is nothing to
/// write steps from.
pub fn steps_prompt(db: &Db, plan_id: i64, models: &[AgentModel]) -> Result<String, String> {
    let (request, s) = get(db, plan_id)
        .map_err(e)?
        .ok_or("No brief interview was started for this plan.")?;
    if s.stage != "agreed" {
        return Err("The brief is not agreed yet; the steps are written after it.".into());
    }
    let brief = db::plan_get(db, plan_id).map_err(e)?.brief;
    let request = format!(
        "{}\n\nThe brief the owner agreed (every step stays within it; its design is settled, do not ask about it again):\n{}",
        request.trim(),
        brief_text(&brief)
    );
    Ok(super::slices::planner_prompt(&request, models))
}

#[cfg(test)]
#[path = "interview_tests.rs"]
mod tests;
