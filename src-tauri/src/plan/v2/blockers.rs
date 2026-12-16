//! Typed blockers and the Inbox (docs/RUNNER-V2.md section 8; PLAN-RUNNER-V2 step 19). A block is a typed question,
//! and its answer changes something the owner can see:
//!
//! - **Typed.** Each kind (`grant`, `secret`, `decision`, `design_change`, `owner_action`, `money`, `stuck`) keeps what
//!   it needs (`detail`: a grant's target and action, a decision's options, a proposal, the guided steps) and offers
//!   its own answers, each with a typed effect (`Act`).
//! - **One Inbox item per open blocker,** made and removed only with it (`sync`, `resolve`, `drop_blocker`): its key starts
//!   with `inbox::BLOCKER_KEY_PREFIX`, and the Inbox's remove, clear, close and making room leave it alone. A blocker
//!   that is resolved, dropped or superseded (its step done or dropped another way) takes its item away at once.
//! - **The resolution card.** The owner's reply becomes a card in plain words with the exact change ("I'll add a grant
//!   … and run step 12 again. Confirm?"). Only the owner's confirm applies it.
//! - **Confirm by meaning, in any language.** A model reads the owner's reply (`reply`): which answer it picks, or
//!   whether it agrees with the card. The code keeps no word list: a reply the model does not read as clear, or no
//!   model at all, gets a plainer question, never a guess. A form button picks an answer or confirms the card directly
//!   (`choose`, `confirm`); a secret is entered in the form only (`answer_secret`), never in the chat or the logs.
//! - **The answer writes** a grant row, a brief line or a fact, and reopens the step (or drops it on "skip"); the
//!   timeline says "owner granted …: step 12 reopened".
//!
//! - **The blocker's chat** (`chat.rs`, step 20) reads the owner's words the same way; a question or remark is talk,
//!   a go-ahead to do the work here makes the chat the step's next attempt. An owner action the chat's screen hands can
//!   do offers "I can do it on your screen now" (`Act::OnScreen`): its confirm grants the screen for the step and the
//!   chat does the guided steps (`Reply::DoHere`).
//!
//! No counters anywhere: a reply may be unclear any number of times and is asked again each time.

use super::checks;
use super::db::{self, Blocker, Decision, Grant, NewGrant, Res, Status, Step};
use super::grants;
use crate::inbox::{BLOCKER_KEY_PREFIX, InboxItem, NewItem};
use crate::plan::env::RunEnv;
use crate::plan::turn::TurnSetup;
use crate::store::Db;
use serde_json::{Value, json};

/// The blocker kinds (section 8).
pub const KINDS: &[&str] = &[
    "grant",
    "secret",
    "decision",
    "design_change",
    "owner_action",
    "money",
    "stuck",
];
/// The kinds a working step may raise itself (docs/RUNNER-V2.md section 10b, "Decide, record, go on"): the owner is
/// asked only for a secret, money, an action outside the plan's world that cannot be undone (a grant the gate does not
/// cover, or what only the owner's own hands can do) or breaking the agreed design. A decision and a stuck step reach
/// the owner only from the doctor; any other choice that can be undone the step decides, records with its reason
/// (fact_add, kind decision) and goes on.
pub const OWNER_KINDS: &[&str] = &["secret", "money", "grant", "owner_action", "design_change"];
/// The timeline line when a blocker's Inbox item is made.
pub const ASKED_EVENT: &str = "blocker_asked";
/// The timeline line when the owner's confirm resolved a blocker.
pub const RESOLVED_EVENT: &str = "blocker_resolved";
/// The timeline line when a blocker is dropped (superseded, or its step dropped another way).
pub const DROPPED_EVENT: &str = "blocker_dropped";
/// The timeline line for each owner reply the model read.
pub const READ_EVENT: &str = "owner_reply_read";
/// The timeline line when the owner's confirm sends the step on in its chat (the screen granted for it).
pub const GO_AHEAD_EVENT: &str = "blocker_go_ahead";
/// The tool the chat's screen hands are (a grant of program `SCREEN_TOOL`, action run, lets a step session use it).
pub const SCREEN_TOOL: &str = crate::agent::SCREEN_ACT_TOOL;

/// The words the model's role starts with (tests find the question by them).
pub const READER_SYSTEM: &str = "You read the owner's reply to a question about a blocked plan step, by its meaning, in \
any language. Answer with JSON only: {\"meaning\": \"answer\" | \"confirm\" | \"decline\" | \"work\" | \"talk\" | \
\"unclear\" | \"forget\", \"scope_quote\": \"...\", \"remember\": \"...\", \"answer\": <the number of the offered answer \
the reply clearly picks>, \"value\": \"<the owner's own words \
the answer needs: a note, a choice, a line for the brief>\", \"plainer\": \"<when unclear: one plainer question, in the \
owner's language>\"}. When a resolution card is waiting, \"confirm\" means the reply clearly agrees to the card, \
\"decline\" that it clearly says no to it, and \"answer\" that it picks a different offered answer instead. \"work\" \
means the owner clearly tells Jagnar to go ahead and do the step's work here, in this chat; \"talk\" that the reply is a \
question or a remark about the blocker that picks no answer and gives no go-ahead. Read it with the chat so far, when \
there is one. Never guess: when the reply does not clearly say one of these, meaning is \"unclear\". With no card \
waiting, a no to the question is meaning \"answer\", never \"decline\": it picks the offered \"no, and don't ask again\" \
when there is one. Scope: first copy into \"scope_quote\" the reply's own words that name a step, this once, a plan, \
the project or all plans (\"\" when it names none; \"don't ask again\", \"remember it\" and \"always\" alone name none). \
Then \"remember\": \"step\", \"plan\" or \"project\" as scope_quote names, \"\" when scope_quote is empty. With no scope \
named, a yes picks \"grant for the plan\". A grant can never hold beyond the project. When a grant question is \
answered yes and the reply clearly allows a whole class beyond the thing asked, add \"breadth\": a list of only these \
names: \"own_servers\" (stopping any local test server the run started itself), \"own_site\" (writing to the run's \
own copy of the site); [] when the reply names only the thing asked or nothing broader, and never any other name. When the \
owner clearly asks to take back (forget, cancel, stop following) one or more of the remembered decisions listed, \
meaning is \"forget\" with \"forget\": [their numbers in brackets].";

const ITEM_TEXT: usize = 8000;

/// Where blocker items go: the Inbox table in the run's database (`Db`), or the core's Inbox through the run's
/// environment, which also tells the windows (`EnvInbox`).
pub trait Inbox {
    fn add(&self, item: &NewItem) -> Result<InboxItem, String>;
    fn by_key(&self, key: &str) -> Result<Option<InboxItem>, String>;
    fn resolve(&self, key: &str) -> Result<bool, String>;
}

impl Inbox for Db {
    fn add(&self, item: &NewItem) -> Result<InboxItem, String> {
        crate::inbox::add(self, item)
    }
    fn by_key(&self, key: &str) -> Result<Option<InboxItem>, String> {
        Ok(crate::inbox::list(self)?
            .into_iter()
            .filter(|i| i.key.as_deref() == Some(key))
            .max_by_key(|i| i.at))
    }
    fn resolve(&self, key: &str) -> Result<bool, String> {
        crate::inbox::resolve(self, key)
    }
}

/// The core's Inbox through the run's environment (the windows hear of each change).
pub struct EnvInbox<'a>(pub &'a dyn RunEnv);

impl Inbox for EnvInbox<'_> {
    fn add(&self, item: &NewItem) -> Result<InboxItem, String> {
        self.0.inbox_add(item)
    }
    fn by_key(&self, key: &str) -> Result<Option<InboxItem>, String> {
        self.0.inbox_by_key(key)
    }
    fn resolve(&self, key: &str) -> Result<bool, String> {
        self.0.inbox_resolve(key)
    }
}

/// The Inbox key of a blocker's item.
pub fn key(blocker_id: i64) -> String {
    format!("{BLOCKER_KEY_PREFIX}{blocker_id}")
}

/// What an answer does when the owner confirms its card.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// grant: a grant row for this step only.
    GrantStep,
    /// grant: a grant row for the whole plan.
    GrantPlan,
    /// grant: a grant row for every plan of the project (never beyond it), until the owner takes it back.
    GrantProject,
    /// grant: the owner says no and asks not to be asked again: a remembered "no" (the plan's, unless he named the
    /// step or the project); the step runs again without it.
    Refuse,
    /// grant / owner_action: the owner does it (or did it); noted, the step runs again.
    Myself,
    /// The step is dropped from the plan.
    Skip,
    /// secret: entered in the Inbox form, kept in the credential store.
    EnterSecret,
    /// decision: this option becomes a brief Design line.
    Pick(String),
    /// decision: the owner's own choice becomes a brief Design line (needs his words).
    OwnChoice,
    /// decision: the step picks and records it.
    JagnarPicks,
    /// design_change: the brief changes as proposed.
    AsProposed,
    /// design_change: the brief changes the owner's way (needs his words).
    MyWay,
    /// owner_action: the owner did it.
    Done,
    /// owner_action: the owner gives what was asked (a fact only he knows) in his own words; they go to the step.
    Answer,
    /// owner_action: the chat's screen hands do the guided steps now, while the owner is there (the screen is granted
    /// for the step and the chat works it as its next attempt).
    OnScreen,
    /// money: yes (paying stays the owner's own).
    Yes,
    /// money: no; it goes to the brief's Not doing.
    No,
    /// stuck: the step runs again with the owner's note (needs his words).
    RetryWithNote,
    /// stuck: the owner's change for the step (needs his words).
    ChangeStep,
}

impl Act {
    fn id(&self) -> String {
        match self {
            Act::GrantStep => "grant_step".into(),
            Act::GrantPlan => "grant_plan".into(),
            Act::GrantProject => "grant_project".into(),
            Act::Refuse => "refuse".into(),
            Act::Myself => "myself".into(),
            Act::Skip => "skip".into(),
            Act::EnterSecret => "enter_secret".into(),
            Act::Pick(o) => format!("pick:{o}"),
            Act::OwnChoice => "own_choice".into(),
            Act::JagnarPicks => "jagnar_picks".into(),
            Act::AsProposed => "as_proposed".into(),
            Act::MyWay => "my_way".into(),
            Act::Done => "done".into(),
            Act::Answer => "answer".into(),
            Act::OnScreen => "on_screen".into(),
            Act::Yes => "yes".into(),
            Act::No => "no".into(),
            Act::RetryWithNote => "retry_with_note".into(),
            Act::ChangeStep => "change_step".into(),
        }
    }

    fn from_id(id: &str) -> Option<Act> {
        if let Some(o) = id.strip_prefix("pick:") {
            return Some(Act::Pick(o.to_string()));
        }
        Some(match id {
            "grant_step" => Act::GrantStep,
            "grant_plan" => Act::GrantPlan,
            "grant_project" => Act::GrantProject,
            "refuse" => Act::Refuse,
            "myself" => Act::Myself,
            "skip" => Act::Skip,
            "enter_secret" => Act::EnterSecret,
            "own_choice" => Act::OwnChoice,
            "jagnar_picks" => Act::JagnarPicks,
            "as_proposed" => Act::AsProposed,
            "my_way" => Act::MyWay,
            "done" => Act::Done,
            "answer" => Act::Answer,
            "on_screen" => Act::OnScreen,
            "yes" => Act::Yes,
            "no" => Act::No,
            "retry_with_note" => Act::RetryWithNote,
            "change_step" => Act::ChangeStep,
            _ => return None,
        })
    }

    /// The answer needs the owner's own words.
    fn needs_words(&self) -> bool {
        matches!(
            self,
            Act::OwnChoice | Act::MyWay | Act::RetryWithNote | Act::ChangeStep | Act::Answer
        )
    }
}

fn text(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(t) => t.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn list(v: &Value, k: &str) -> Vec<String> {
    match &v[k] {
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
        Value::String(t) if !t.trim().is_empty() => t
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// The answers a blocker offers, each with what it does (section 8's table).
pub fn answers(kind: &str, detail: &Value) -> Vec<(Act, String)> {
    let a = |act: Act, w: &str| (act, w.to_string());
    match kind {
        "grant" => vec![
            a(Act::GrantStep, "grant for this step"),
            a(Act::GrantPlan, "grant for the plan"),
            a(Act::GrantProject, "grant for the whole project"),
            a(Act::Refuse, "no, and don't ask again"),
            a(Act::Myself, "I'll do it myself"),
            a(Act::Skip, "skip the step"),
        ],
        "secret" => vec![a(Act::EnterSecret, "enter it"), a(Act::Skip, "skip")],
        "decision" => {
            let mut out: Vec<(Act, String)> = list(detail, "options")
                .into_iter()
                .map(|o| (Act::Pick(o.clone()), format!("pick: {o}")))
                .collect();
            // The judge's consultation names its pick first (step 50).
            if detail["recommended"].as_u64() == Some(1)
                && let Some((_, w)) = out.first_mut()
            {
                w.push_str(" (recommended)");
            }
            out.push(a(Act::OwnChoice, "my own choice"));
            out.push(a(Act::JagnarPicks, "let Jagnar pick"));
            out
        }
        "design_change" => vec![
            a(Act::AsProposed, "change the brief as proposed"),
            a(Act::MyWay, "change it my way"),
            a(Act::Skip, "drop the step"),
        ],
        "owner_action" if asks_value(detail) => {
            vec![a(Act::Answer, "here's my answer"), a(Act::Skip, "skip")]
        }
        "owner_action" => {
            let mut out = Vec::new();
            if offers_screen(detail) {
                out.push(a(Act::OnScreen, "I can do it on your screen now"));
            }
            out.push(a(Act::Done, "done"));
            out.push(a(Act::Answer, "here's my answer"));
            out.push(a(Act::Skip, "skip"));
            out
        }
        "money" => vec![a(Act::Yes, "yes"), a(Act::No, "no")],
        _ => vec![
            a(Act::RetryWithNote, "retry with my note"),
            a(Act::ChangeStep, "change the step"),
            a(Act::Skip, "skip"),
        ],
    }
}

/// An owner action whose guided steps the chat's screen hands can do while the owner is there (the raiser said so).
pub fn offers_screen(detail: &Value) -> bool {
    detail["screen"].as_bool() == Some(true) && !list(detail, "steps").is_empty()
}

/// The question of an owner action that needs a value only the owner knows (a name, a word, his choice); empty when it
/// asks him to do something by hand.
pub fn asks(detail: &Value) -> String {
    text(detail, "asks")
}

/// An owner action that only asks for a value (no guided steps): "done" means nothing for it, so it offers the answer
/// in his words and skip.
pub fn asks_value(detail: &Value) -> bool {
    !asks(detail).is_empty() && list(detail, "steps").is_empty()
}

/// The guided steps of an owner action, numbered.
pub fn guided_steps(detail: &Value) -> String {
    list(detail, "steps")
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {s}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a kind needs before it can be asked, or None when the blocker is complete.
pub fn problems(kind: &str, detail: &Value) -> Option<String> {
    if !KINDS.contains(&kind) {
        return Some(format!("kind is one of: {}.", KINDS.join(", ")));
    }
    match kind {
        "grant" => {
            let missing: Vec<&str> = ["target_kind", "target", "action"].into_iter().filter(|k| text(detail, k).is_empty()).collect();
            if !missing.is_empty() {
                return Some(format!(
                    "A grant names exactly what (target_kind, target, action, and host when it is not this machine); \
                     missing: {}. grant_request asks for one with the same parts.",
                    missing.join(", ")
                ));
            }
            let kind_ok = super::commands::Kind::parse(&text(detail, "target_kind")).is_some();
            let action_ok = super::commands::Action::parse(&text(detail, "action")).is_some();
            if !kind_ok || !action_ok {
                return Some(
                    "target_kind is one of path, host, url, service, database, repo, container, process, package, \
                     program; action one of read, run, write, restart, stop, deploy, delete, rewrite, send."
                        .into(),
                );
            }
            None
        }
        "design_change" if text(detail, "proposal").is_empty() => {
            Some("A design change brings its proposal (proposal): the brief line it would become.".into())
        }
        "owner_action" if list(detail, "steps").is_empty() && asks(detail).is_empty() => Some(
            "An owner action comes with exact guided steps (steps: \"open X\", \"click Y\", \"paste into Z\") for what \
             the owner does by hand, or with the question (asks) for a value only the owner knows (a name, a word, his \
             choice): his answer in words goes to the step."
                .into(),
        ),
        _ => None,
    }
}

/// A secret's name in the credential store: the one given, else made from the need's words (letters, digits, `_`).
pub fn secret_name(detail: &Value, need: &str) -> String {
    let given = text(detail, "name");
    if crate::secrets::valid_name(&given) {
        return given;
    }
    let words: Vec<String> = need
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_uppercase())
        .collect();
    let mut name = words.join("_");
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name = format!("SECRET_{name}").trim_end_matches('_').to_string();
    }
    name.chars().take(100).collect()
}

/// A typed blocker as it is raised.
#[derive(Clone, Debug, Default)]
pub struct Raise {
    pub kind: String,
    pub need: String,
    pub tried: String,
    /// What the kind needs (`problems` says what is missing). For a decision, `options`.
    pub detail: Value,
    /// agent / doctor / runner
    pub by: String,
}

/// What tells one question of a kind from another: a grant's target and action, a secret's name; any other kind asks
/// one thing of a step at a time, whatever its words.
fn question_key(kind: &str, detail: &Value) -> String {
    match kind {
        "grant" => format!("grant {}", grant_words(detail).to_lowercase()),
        "secret" => format!("secret {}", text(detail, "name")),
        _ => kind.to_string(),
    }
}

/// Two open blockers that ask the step the same question (a new run blocked again, said another way).
fn same_question(a: &Blocker, b: &Blocker) -> bool {
    a.step_id.is_some()
        && a.step_id == b.step_id
        && question_key(&a.kind, &a.detail) == question_key(&b.kind, &b.detail)
}

/// The timeline line of a blocker joined to another step's open question with the same cause.
pub const MERGED_EVENT: &str = "blocker_merged";

/// The open blocker of another step whose one answer settles this one too (`join`), if any.
pub fn joined_to(b: &Blocker) -> Option<i64> {
    b.detail["same_as"].as_i64()
}

/// The open blockers joined to `lead` (its one answer settles them).
pub fn joined(db: &Db, lead: &Blocker) -> Res<Vec<Blocker>> {
    Ok(db::blockers_open(db, lead.plan_id)?
        .into_iter()
        .filter(|b| b.id != lead.id && joined_to(b) == Some(lead.id))
        .collect())
}

/// Blockers not yet brought to the owner (no Inbox item) and not yet compared, each with the open questions of other
/// steps of the same kind it may share a cause with (seen 2026-12-16: one false scan alarm raised four blockers in
/// four steps, and the owner got four questions).
pub fn merge_candidates(db: &Db, plan_id: i64) -> Res<Vec<(Blocker, Vec<Blocker>)>> {
    let open = db::blockers_open(db, plan_id)?;
    Ok(open
        .iter()
        .filter(|b| {
            b.step_id.is_some()
                && b.inbox_id.is_none()
                && joined_to(b).is_none()
                && b.detail["merge_checked"].as_bool() != Some(true)
        })
        .filter_map(|b| {
            let leads: Vec<Blocker> = open
                .iter()
                .filter(|l| {
                    l.id != b.id
                        && l.step_id.is_some()
                        && l.step_id != b.step_id
                        && l.kind == b.kind
                        && joined_to(l).is_none()
                        && (l.inbox_id.is_some() || l.id < b.id)
                })
                .cloned()
                .collect();
            (!leads.is_empty()).then(|| (b.clone(), leads))
        })
        .collect())
}

/// A grant of the same target and action, or the same secret, asked by two steps: one question, no judge needed.
pub fn same_by_kind(a: &Blocker, b: &Blocker) -> bool {
    matches!(a.kind.as_str(), "grant" | "secret")
        && a.kind == b.kind
        && question_key(&a.kind, &a.detail) == question_key(&b.kind, &b.detail)
}

/// Marks the blocker compared with the other steps' questions (its own question when nothing joined it).
pub fn mark_compared(db: &Db, b: &Blocker) -> Res<()> {
    let mut detail = if b.detail.is_object() {
        b.detail.clone()
    } else {
        json!({})
    };
    detail["merge_checked"] = json!(true);
    db::blocker_set_detail(db, b.id, &detail, &b.raised_by, b.run_id.as_deref())
}

/// Joins `b` to `lead` (another step's open question with the same cause): `b` gets no Inbox item of its own, the
/// lead's item names both steps, and the owner's one answer settles both (`settle_joined`).
pub fn join(db: &Db, b: &Blocker, lead: &Blocker, run_id: Option<&str>, why: &str) -> Res<()> {
    let mut detail = if b.detail.is_object() {
        b.detail.clone()
    } else {
        json!({})
    };
    detail["same_as"] = json!(lead.id);
    detail["merge_checked"] = json!(true);
    db::blocker_set_detail(db, b.id, &detail, &b.raised_by, b.run_id.as_deref())?;
    let num = |id: Option<i64>| {
        id.and_then(|i| db::step_get(db, i).ok())
            .map(|s| s.number)
            .unwrap_or_default()
    };
    db::timeline_add(
        db,
        b.plan_id,
        run_id,
        b.step_id,
        "runner",
        MERGED_EVENT,
        &format!(
            "step {}: blocker {} has the same cause as blocker {} of step {} ({why}); one question for both",
            num(b.step_id),
            b.id,
            lead.id,
            num(lead.step_id)
        ),
        &json!({"blocker_id": b.id, "same_as": lead.id, "why": why}),
    )?;
    Ok(())
}

/// The owner's answer to a lead blocker settles the blockers joined to it the same way, each in its own step.
#[allow(clippy::too_many_arguments)]
fn settle_joined(
    db: &Db,
    inbox: &dyn Inbox,
    lead: &Blocker,
    act: &Act,
    value: &str,
    answer: &str,
    rem: &Remembered,
    run_id: Option<&str>,
) -> Result<(), String> {
    let e = |x: rusqlite::Error| x.to_string();
    for j in joined(db, lead).map_err(e)? {
        let Some(sid) = j.step_id else { continue };
        let step = db::step_get(db, sid).map_err(e)?;
        let done = apply_with(db, &j, &step, act, value, run_id, rem).map_err(e)?;
        resolve(db, inbox, &j, &step, answer, &done, run_id)?;
    }
    Ok(())
}

fn with_name(r: &Raise) -> Value {
    let mut detail = if r.detail.is_object() {
        r.detail.clone()
    } else {
        json!({})
    };
    if r.kind == "secret" {
        detail["name"] = json!(secret_name(&detail, &r.need));
    }
    detail
}

/// The step's open blocker that already asks what `r` would ask (the newest), if any: a step blocked again updates
/// that one (`renew`) instead of adding a second question.
pub fn open_copy(db: &Db, step: &Step, r: &Raise) -> Res<Option<Blocker>> {
    let key = question_key(&r.kind, &with_name(r));
    Ok(db::blockers_open(db, step.plan_id)?
        .into_iter()
        .rev()
        .find(|b| b.step_id == Some(step.id) && question_key(&b.kind, &b.detail) == key))
}

/// Raises a typed blocker (check it with `problems` first). The Inbox item is made by `sync` (the runner, which
/// tells the windows), so a blocker raised in a step session gets its item when the turn ends. A step blocked again on
/// a question already open is `renew`ed instead.
pub fn raise(db: &Db, step: &Step, run_id: Option<&str>, r: &Raise) -> Res<Blocker> {
    let detail = with_name(r);
    let words: Vec<String> = answers(&r.kind, &detail)
        .into_iter()
        .map(|(_, w)| w)
        .collect();
    let by = if r.by.is_empty() {
        "agent"
    } else {
        r.by.as_str()
    };
    let b = db::blocker_add(
        db,
        step.plan_id,
        Some(step.id),
        &r.kind,
        &r.need,
        &r.tried,
        &words,
    )?;
    db::blocker_set_detail(db, b.id, &detail, by, run_id)?;
    db::blocker_get(db, b.id)
}

/// A step blocked again on the same question (a new run, any wording; `open_copy`) keeps its one blocker: the open
/// one takes the new need, what was tried, the detail and the run, and `sync` refreshes its item.
pub fn renew(db: &Db, blocker_id: i64, run_id: Option<&str>, r: &Raise) -> Res<Blocker> {
    let detail = with_name(r);
    let words: Vec<String> = answers(&r.kind, &detail)
        .into_iter()
        .map(|(_, w)| w)
        .collect();
    let by = if r.by.is_empty() {
        "agent"
    } else {
        r.by.as_str()
    };
    db::blocker_renew(db, blocker_id, &r.need, &r.tried, &words)?;
    db::blocker_set_detail(db, blocker_id, &detail, by, run_id)?;
    db::blocker_get(db, blocker_id)
}

/// What a blocker kind needs from the owner, in plain words (also the run screen's "waiting for").
pub fn kind_words(kind: &str) -> &'static str {
    match kind {
        "grant" => "a grant",
        "secret" => "a secret",
        "decision" => "a decision",
        "design_change" => "a change to the brief",
        "owner_action" => "something only you can do",
        "money" => "a yes on money",
        _ => "you: it is stuck",
    }
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max).collect::<String>())
}

fn numbered(b: &Blocker) -> String {
    answers(&b.kind, &b.detail)
        .iter()
        .enumerate()
        .map(|(i, (_, w))| format!("{}) {w}", i + 1))
        .collect::<Vec<_>>()
        .join("  ")
}

/// The blocker's question in plain words: the need, what the kind brings, what was tried and the answers.
pub fn question(b: &Blocker, step: &Step) -> String {
    let mut lines = vec![format!(
        "Step {} ({}) needs {}: {}",
        step.number,
        step.title,
        kind_words(&b.kind),
        b.need
    )];
    match b.kind.as_str() {
        "grant" => lines.push(format!("The grant: {}.", grant_words(&b.detail))),
        "secret" => lines.push(format!(
            "Enter it in this item's form as {}: it goes to the credential store, never into the chat or the logs.",
            text(&b.detail, "name")
        )),
        "design_change" => {
            lines.push(format!("Proposed for the brief: {}", text(&b.detail, "proposal")));
            let replaces = text(&b.detail, "replaces");
            if !replaces.is_empty() {
                lines.push(format!("It replaces: {replaces}"));
            }
            let why = text(&b.detail, "why");
            if !why.is_empty() {
                lines.push(format!("Why: {why}"));
            }
        }
        "owner_action" => {
            let asked = asks(&b.detail);
            if !asked.is_empty() {
                lines.push(format!("The question: {asked}"));
            }
            if !list(&b.detail, "steps").is_empty() {
                lines.push("What to do:".into());
                lines.push(guided_steps(&b.detail));
                if offers_screen(&b.detail) {
                    lines.push("Jagnar can do these on your screen now, while you are there.".into());
                }
            }
        }
        _ => {}
    }
    let suggested = list(&b.detail, "suggested");
    if !suggested.is_empty() {
        lines.push(format!("Suggested: {}", suggested.join("; ")));
    }
    if !b.tried.is_empty() {
        if b.raised_by == "judge" {
            lines.push(format!("The plan's judge already checked: {}", b.tried));
        } else {
            lines.push(format!("Tried first: {}", b.tried));
        }
    }
    lines.push(format!("Answers: {}", numbered(b)));
    lines.join("\n")
}

/// The breadths a reply asked for that add something to the blocker's own grant, each once.
fn broader(detail: &Value, names: &[String]) -> Vec<super::procgrant::Breadth> {
    let own = (
        text(detail, "target_kind"),
        text(detail, "target"),
        text(detail, "action"),
    );
    super::procgrant::breadths(names)
        .into_iter()
        .filter(|b| {
            let (k, t, a) = b.grant();
            (k, t, a) != (own.0.as_str(), own.1.as_str(), own.2.as_str())
        })
        .collect()
}

fn grant_target(detail: &Value) -> String {
    let target = text(detail, "target");
    let host = text(detail, "host");
    if host.is_empty() {
        target
    } else {
        format!("{target} on {host}")
    }
}

fn grant_words(detail: &Value) -> String {
    format!(
        "{} {} {}",
        text(detail, "action"),
        text(detail, "target_kind"),
        grant_target(detail)
    )
}

fn item(db: &Db, b: &Blocker) -> Res<NewItem> {
    let step = db::step_get(db, b.step_id.unwrap_or_default())?;
    let plan = db::plan_get(db, b.plan_id)?;
    let mut body = question(b, &step);
    let mut others = Vec::new();
    for j in joined(db, b)? {
        if let Some(id) = j.step_id {
            let n = db::step_get(db, id)?.number;
            if n != step.number && !others.contains(&n) {
                others.push(n);
            }
        }
    }
    if !others.is_empty() {
        body.push_str(&format!(
            "\n\nThe same question holds step{} {}: your one answer settles {}.",
            if others.len() > 1 { "s" } else { "" },
            others.join(", "),
            if others.len() > 1 {
                "all of them"
            } else {
                "both"
            }
        ));
    }
    let numbers = if others.is_empty() {
        format!("Step {}", step.number)
    } else {
        format!("Steps {}, {}", step.number, others.join(", "))
    };
    let card = text(&b.pending, "card");
    if !card.is_empty() {
        body.push_str(&format!("\n\nWaiting for your confirm: {card}"));
    }
    let words: Vec<String> = answers(&b.kind, &b.detail)
        .into_iter()
        .map(|(_, w)| w)
        .collect();
    let mut form = json!({"type": "blocker", "blocker_id": b.id, "kind": b.kind, "answers": words, "chat": true});
    if b.kind == "secret" {
        form["secret"] = json!(text(&b.detail, "name"));
    }
    if !card.is_empty() {
        form["card"] = json!(card);
    }
    Ok(NewItem {
        kind_of: "answer".into(),
        kind: "run".into(),
        title: format!(
            "{numbers} need{} {}",
            if others.is_empty() { "s" } else { "" },
            kind_words(&b.kind)
        ),
        text: cut(&body, ITEM_TEXT),
        key: Some(key(b.id)),
        open: Some(
            json!({"view": "plan", "plan_id": b.plan_id, "step_id": step.id, "blocker_id": b.id}),
        ),
        form: Some(form),
        source: Some(json!({
            "project": plan.project_id, "plan": plan.file, "run": b.run_id, "step": step.number, "blocker": b.id,
        })),
    })
}

/// Makes (or refreshes) the blocker's one Inbox item.
fn put_item(db: &Db, inbox: &dyn Inbox, b: &Blocker) -> Result<InboxItem, String> {
    let it = item(db, b).map_err(|e| e.to_string())?;
    let added = inbox.add(&it)?;
    db::blocker_set_inbox(db, b.id, &added.id).map_err(|e| e.to_string())?;
    Ok(added)
}

/// Keeps the Inbox in step with the blockers: open copies of one question for a step become one first (`collapse`);
/// one item for each open blocker (made when missing, refreshed when its words changed), none for a closed one, and an
/// open blocker whose step is done or dropped another way is dropped as superseded (its item goes with it). Answers
/// what could not be done in the Inbox, one line each (the blockers stay as they are).
pub fn sync(db: &Db, inbox: &dyn Inbox, plan_id: i64, run_id: Option<&str>) -> Res<Vec<String>> {
    let mut problems = collapse(db, inbox, plan_id, run_id)?;
    for b in db::blockers(db, plan_id)? {
        let k = key(b.id);
        if b.status != "open" {
            if let Err(e) = inbox.resolve(&k) {
                problems.push(format!(
                    "blocker {}: its Inbox item could not be removed: {e}",
                    b.id
                ));
            }
            continue;
        }
        let step = match b.step_id {
            Some(id) => Some(db::step_get(db, id)?),
            None => None,
        };
        if let Some(s) = &step
            && matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
        {
            let why = format!(
                "superseded: step {} is {}",
                s.number,
                if s.status == Status::Done {
                    "done"
                } else {
                    "dropped"
                }
            );
            if let Err(e) = drop_blocker(db, inbox, b.id, run_id, &why) {
                problems.push(e);
            }
            continue;
        }
        let Some(s) = step else { continue };
        if let Some(lead) = joined_to(&b) {
            let lead_open = db::blockers_open(db, plan_id)?.iter().any(|l| l.id == lead);
            if lead_open {
                if b.inbox_id.is_some()
                    && let Err(e) = inbox.resolve(&k)
                {
                    problems.push(format!(
                        "blocker {}: its Inbox item could not be removed: {e}",
                        b.id
                    ));
                }
                continue;
            }
            // The lead was closed without settling this one (its step done or dropped): its own question now.
            let mut detail = b.detail.clone();
            if let Some(o) = detail.as_object_mut() {
                o.remove("same_as");
            }
            db::blocker_set_detail(db, b.id, &detail, &b.raised_by, b.run_id.as_deref())?;
        }
        let b = db::blocker_get(db, b.id)?;
        match inbox.by_key(&k) {
            Ok(Some(had)) => {
                // Blocked again with new words (`raise`): the item says what is asked now.
                let now = item(db, &b)?;
                if (had.title != now.title || had.text != now.text)
                    && let Err(e) = put_item(db, inbox, &b)
                {
                    problems.push(format!(
                        "blocker {}: its Inbox item could not be refreshed: {e}",
                        b.id
                    ));
                }
            }
            Ok(None) => match put_item(db, inbox, &b) {
                Ok(_) => {
                    db::timeline_add(
                        db,
                        plan_id,
                        run_id,
                        Some(s.id),
                        "runner",
                        ASKED_EVENT,
                        &format!(
                            "step {}: Inbox item made for blocker {} ({}): {}",
                            s.number, b.id, b.kind, b.need
                        ),
                        &json!({"blocker_id": b.id, "kind": b.kind}),
                    )?;
                }
                Err(e) => problems.push(format!("blocker {}: no Inbox item: {e}", b.id)),
            },
            Err(e) => problems.push(format!(
                "blocker {}: the Inbox could not be read: {e}",
                b.id
            )),
        }
    }
    Ok(problems)
}

/// Open copies of one question for the same step (raised again by earlier runs) become one. A copy with the owner's
/// answer in words waiting for a confirm gives it to the step now (his words are the answer) and the other copies are
/// dropped as answered there; otherwise the newest stays and the older ones are dropped as replaced by it. Answers
/// what could not be done, one line each.
fn collapse(db: &Db, inbox: &dyn Inbox, plan_id: i64, run_id: Option<&str>) -> Res<Vec<String>> {
    let mut problems = Vec::new();
    let mut open = db::blockers_open(db, plan_id)?;
    while let Some(first) = open.first().cloned() {
        let (copies, rest): (Vec<Blocker>, Vec<Blocker>) = open
            .into_iter()
            .partition(|b| b.id == first.id || same_question(&first, b));
        open = rest;
        if copies.len() < 2 {
            continue;
        }
        let answered = copies.iter().find(|b| {
            b.pending["act"].as_str() == Some("answer") && !text(&b.pending, "value").is_empty()
        });
        let (kept, why) = match answered {
            Some(a) => {
                let (b, step) = match open_blocker(db, a.id) {
                    Ok(x) => x,
                    Err(e) => {
                        problems.push(e);
                        continue;
                    }
                };
                let words = text(&b.pending, "answer");
                let value = text(&b.pending, "value");
                let done = apply(db, &b, &step, &Act::Answer, &value, run_id)?;
                if let Err(e) =
                    resolve(db, inbox, &b, &step, &words, &done, run_id).and_then(|_| {
                        settle_joined(
                            db,
                            inbox,
                            &b,
                            &Act::Answer,
                            &value,
                            &words,
                            &Remembered::default(),
                            run_id,
                        )
                    })
                {
                    problems.push(e);
                }
                (b.id, format!("answered in blocker {}", b.id))
            }
            None => {
                let newest = copies.iter().map(|b| b.id).max().unwrap_or(first.id);
                (newest, format!("replaced by blocker {newest}"))
            }
        };
        for c in copies.iter().filter(|c| c.id != kept) {
            if let Err(e) = drop_blocker(db, inbox, c.id, run_id, &why) {
                problems.push(e);
            }
        }
    }
    Ok(problems)
}

/// Drops an open blocker (superseded, or no longer asked) and removes its item at once.
pub fn drop_blocker(
    db: &Db,
    inbox: &dyn Inbox,
    blocker_id: i64,
    run_id: Option<&str>,
    why: &str,
) -> Result<(), String> {
    let b = db::blocker_get(db, blocker_id).map_err(|e| e.to_string())?;
    if b.status != "open" {
        return Ok(());
    }
    db::blocker_close(db, b.id, "dropped", why).map_err(|e| e.to_string())?;
    db::blocker_set_pending(db, b.id, &Value::Null).map_err(|e| e.to_string())?;
    inbox
        .resolve(&key(b.id))
        .map_err(|e| format!("blocker {}: its Inbox item could not be removed: {e}", b.id))?;
    db::timeline_add(
        db,
        b.plan_id,
        run_id,
        b.step_id,
        "runner",
        DROPPED_EVENT,
        &format!("blocker {}: {why}", b.id),
        &json!({"blocker_id": b.id}),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// What the owner's reply (or a form button) led to.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The resolution card, waiting for the owner's confirm.
    Card(String),
    /// Asked again, plainer: the reply was not clear, or no model could read it. Nothing changed.
    Ask(String),
    /// The card was declined: nothing changed and the question stands.
    Declined(String),
    /// Confirmed and applied: what changed, one line each.
    Resolved(Vec<String>),
    /// Confirmed, and the step goes on in its chat now as its next attempt (the screen granted for it): what changed.
    /// The blocker stays open until that attempt settles it (`chat.rs`).
    DoHere(Vec<String>),
}

impl Reply {
    /// The reply in plain words, as the chat shows it.
    pub fn words(&self) -> String {
        match self {
            Reply::Card(t) | Reply::Ask(t) | Reply::Declined(t) => t.clone(),
            Reply::Resolved(done) => format!("Done: {}.", done.join("; ")),
            Reply::DoHere(done) => format!("{}; the step goes on here now.", done.join("; ")),
        }
    }
}

/// The model that reads the owner's replies: the run's agent's small model, Jagnar core's free models when it cannot
/// answer (`handover::ask_small`). A reply it cannot read goes to the plan's judge, when there is one (step 49b).
pub struct Reader<'a> {
    pub env: &'a dyn RunEnv,
    pub setup: &'a TurnSetup,
    pub model: &'a str,
    pub judge: Option<super::runjudge::Judge<'a>>,
}

/// The plan's judge's question when the reader could not read the owner's reply (step 49b).
pub const JUDGE_READS: &str = "The owner replied in the Inbox to a question of this plan, and the runner's reader \
could not read the reply. Read it with what you know of the plan, the step and the owner. Answer \"decided\" with the \
answer: the number of the offered answer the reply picks (\"2\", or \"2: the owner's own words\" for an answer that \
needs them), or \"confirm\" or \"decline\" for a card waiting. Never guess: when the reply does not clearly say it, \
answer \"ask_owner\" with the problem as the plainer question to ask the owner.";

/// What the judge's reading of a reply means: a number picks an offered answer (words after a colon are its value),
/// confirm and decline speak to a card; anything else is unclear.
pub fn judge_meaning(answer: &str, owner: &str) -> Meaning {
    let a = answer.trim();
    let low = a.to_lowercase();
    let first = low
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .unwrap_or("");
    let mut m = Meaning {
        meaning: "unclear".into(),
        words: owner.to_string(),
        ..Default::default()
    };
    if first == "confirm" || first == "decline" {
        m.meaning = first.into();
        return m;
    }
    let rest = low
        .trim_start_matches("answer")
        .trim_start_matches("option")
        .trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if let Ok(n) = digits.parse::<usize>()
        && n >= 1
    {
        m.meaning = "answer".into();
        m.answer = Some(n);
        if let Some((_, v)) = a.split_once(':') {
            m.value = v.trim().to_string();
        }
    }
    m
}

/// Asks the plan's judge to read a reply the reader could not: its meaning and who read it, or None with no answer.
fn judge_reads(
    j: &super::runjudge::Judge,
    b: &Blocker,
    step: &Step,
    owner: &str,
    chat: &str,
    run_id: Option<&str>,
) -> Option<(Meaning, String)> {
    let evidence = reader_prompt_with(b, step, owner, chat, "");
    let a = j
        .ask_about(
            run_id,
            Some(step),
            "reply",
            JUDGE_READS,
            &evidence,
            &format!(
                "what your reply \"{}\" means for \"{}\"",
                owner.trim(),
                b.need
            ),
        )
        .ok()?;
    let m = match a.verdict {
        super::runjudge::Verdict::Decided { answer, .. } => judge_meaning(&answer, owner),
        super::runjudge::Verdict::AskOwner { problem, .. } => Meaning {
            meaning: "unclear".into(),
            plainer: problem,
            words: owner.to_string(),
            ..Default::default()
        },
        _ => return None,
    };
    Some((m, format!("the plan's judge, {}", a.by)))
}

/// The check's question: does the reply take back the `named` decision, or answer the question waiting now?
pub fn take_back_check(b: &Blocker, step: &Step, owner: &str, named: &str) -> String {
    format!(
        "The question waiting now:\n{}\n\nAn earlier remembered decision of the owner:\n{named}\n\nThe owner's \
         reply:\n{owner}\n\nDoes the reply ask to take back (cancel, undo, forget) that earlier decision, or does \
         it answer the question waiting now (a yes, a no, \"never\", \"don't ask again\", with or without a scope)? \
         It takes back only when it points at the earlier decision itself (its host, path or what was allowed) and \
         asks to undo it. Reply with only JSON: \
         {{\"takes_back\": true}} or {{\"takes_back\": false}}.",
        question(b, step)
    )
}

/// The role of the check that a reply read as a take-back really asks for one.
pub const TAKE_BACK_SYSTEM: &str = "You check one reading of the owner's reply in a plan run. Judge by meaning, in any \
language. Reply with only the JSON asked for.";

/// What the model read in a reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meaning {
    /// answer / confirm / decline / work / talk / unclear
    pub meaning: String,
    /// The offered answer it picks, counted from 1.
    pub answer: Option<usize>,
    pub value: String,
    pub plainer: String,
    /// How far the owner said the answer holds: "step", "plan", "project" or "" (not said).
    pub remember: String,
    /// The remembered decisions the owner asks to take back (their ids).
    pub forget: Vec<i64>,
    /// The owner's own words (set by `read`).
    pub words: String,
    /// The reply's words the model copied for the scope.
    pub quote: String,
    /// How much further than the thing asked a grant reply reaches (names from `procgrant::Breadth`, nothing else).
    pub breadth: Vec<String>,
}

impl Meaning {
    /// The owner's words taken in: a scope whose quote is not in them was not said, and holds for the plan.
    pub fn of_reply(mut self, reply: &str) -> Meaning {
        let said = |q: &str| {
            let norm = |t: &str| {
                t.to_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let q = norm(q.trim_matches(|c: char| c.is_ascii_punctuation() || c == '"'));
            !q.is_empty() && norm(reply).contains(&q)
        };
        if !said(&self.quote) {
            self.remember.clear();
        }
        self.words = reply.trim().to_string();
        self
    }
}

/// The model's answer, read. None when it cannot be read (then the owner is asked again).
pub fn parse_meaning(answer: &str) -> Option<Meaning> {
    let v = crate::plan::js::json_in(answer)?;
    let meaning = v.get("meaning")?.as_str()?.trim().to_lowercase();
    if ![
        "answer", "confirm", "decline", "work", "talk", "unclear", "forget",
    ]
    .contains(&meaning.as_str())
    {
        return None;
    }
    let answer = match &v["answer"] {
        Value::Number(n) => n.as_u64().map(|n| n as usize),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|n| *n > 0);
    // A scope counts only with the reply's own words for it (the model copies them first).
    let remember = if text(&v, "scope_quote").is_empty() {
        String::new()
    } else {
        text(&v, "remember").to_lowercase()
    };
    let remember = if ["step", "plan", "project"].contains(&remember.as_str()) {
        remember
    } else {
        String::new()
    };
    let forget = match &v["forget"] {
        Value::Array(a) => a
            .iter()
            .filter_map(|x| match x {
                Value::Number(n) => n.as_i64(),
                Value::String(s) => s.trim().trim_matches(['[', ']']).parse().ok(),
                _ => None,
            })
            .collect(),
        Value::Number(n) => n.as_i64().into_iter().collect(),
        _ => Vec::new(),
    };
    // A take-back whose number came as the value is that number (with none it is a forget of nothing: asked again).
    let forget = match text(&v, "value").trim().parse::<i64>() {
        Ok(n) if meaning == "forget" && forget.is_empty() => vec![n],
        _ => forget,
    };
    Some(Meaning {
        meaning,
        answer,
        value: text(&v, "value"),
        plainer: text(&v, "plainer"),
        remember,
        forget,
        words: String::new(),
        quote: text(&v, "scope_quote"),
        breadth: match &v["breadth"] {
            Value::Array(a) => super::procgrant::breadths(
                &a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect::<Vec<_>>(),
            )
            .iter()
            .map(|b| b.id().to_string())
            .collect(),
            _ => Vec::new(),
        },
    })
}

/// The question the model reads: the blocker, its answers, the card waiting (if any), the chat so far (if any) and the
/// owner's reply.
pub fn reader_prompt(b: &Blocker, step: &Step, reply: &str, chat: &str) -> String {
    reader_prompt_with(b, step, reply, chat, "")
}

/// As `reader_prompt`, with the project's remembered decisions (`db::decision_lines`) the owner may take back.
pub fn reader_prompt_with(
    b: &Blocker,
    step: &Step,
    reply: &str,
    chat: &str,
    decisions: &str,
) -> String {
    let mut p = String::new();
    if !decisions.trim().is_empty() {
        p.push_str(&format!(
            "Earlier decisions of the owner in this project (background, not the question now):\n{}\n\n",
            decisions.trim()
        ));
    }
    p.push_str(&format!(
        "The question now:\n{}\n\nThe offered answers:\n",
        question(b, step)
    ));
    for (i, (act, w)) in answers(&b.kind, &b.detail).iter().enumerate() {
        let needs = if act.needs_words() {
            " (needs the owner's own words as value)"
        } else {
            ""
        };
        p.push_str(&format!("{}. {w}{needs}\n", i + 1));
    }
    let card = text(&b.pending, "card");
    if card.is_empty() {
        p.push_str("\nNo resolution card is waiting: read which offered answer the reply picks.\n");
        if answers(&b.kind, &b.detail)
            .iter()
            .any(|(a, _)| *a == Act::Answer)
        {
            p.push_str(
                "A reply that gives the thing asked for (a word, a value, a name) picks \"here's my answer\" with those \
                 words as value",
            );
            p.push_str(
                if answers(&b.kind, &b.detail)
                    .iter()
                    .any(|(a, _)| *a == Act::Done)
                {
                    "; \"done\" is only a reply saying the owner did it.\n"
                } else {
                    ".\n"
                },
            );
        }
    } else {
        p.push_str(&format!(
            "\nThe resolution card waiting for the owner's confirm:\n{card}\n"
        ));
    }
    if !chat.trim().is_empty() {
        p.push_str(&format!("\nThe chat so far:\n{}\n", chat.trim()));
    }
    p.push_str(&format!("\nThe owner's reply:\n{reply}\n"));
    if !decisions.trim().is_empty() {
        p.push_str(
            "\nThe meaning is \"forget\" (with the earlier decision's number in \"forget\") only when the reply \
             itself asks to take back, cancel or undo an earlier decision. A yes, a no, \"never\" or \"don't ask \
             again\" answers the question now.\n",
        );
    }
    let offered = answers(&b.kind, &b.detail);
    if !card.is_empty() {
        // A card waits: a plain yes confirms it as it stands (its scope included); only a reply that asks for
        // something else picks again.
        p.push_str(
            "\nA card is waiting: a reply that agrees (yes, ok, do it, in any language) is meaning \"confirm\", with \
             the card's scope as it stands. Only a reply that asks for a different answer or scope picks again.\n",
        );
    } else if offered.iter().any(|(a, _)| *a == Act::GrantProject) {
        p.push_str(
            "\nScope: scope_quote is only words that name a step, this once, a plan, the project or all plans (\"in \
             this project\" names the project, also with \"never\" or \"always\"). Words that only say not to ask \
             again, or to remember, name no scope: then scope_quote and remember are \"\", and the answer holds for \
             this plan.",
        );
        let at = |act: Act| offered.iter().position(|(a, _)| *a == act).map(|i| i + 1);
        if let (Some(plan), Some(no)) = (at(Act::GrantPlan), at(Act::Refuse)) {
            p.push_str(&format!(
                " A yes that names no scope is answer {plan} (this plan), also when it adds not to ask again; the \
                 step answer is only for a reply that names this step or this once. A no (in any language) is \
                 answer {no}, never a grant."
            ));
        }
        p.push('\n');
    }
    p
}

/// The plainer question when the model could not tell (or no model answered): the answers, numbered.
fn ask_again(b: &Blocker, plainer: &str, card: bool) -> String {
    if !plainer.is_empty() {
        return plainer.to_string();
    }
    if card {
        return format!(
            "Should I do this: {} Please say yes to go ahead, or no to leave it as it is.",
            text(&b.pending, "card")
        );
    }
    format!(
        "Which do you want? {} You can also say it in your own words.",
        numbered(b)
    )
}

/// An open blocker and its step; an error names a blocker that is closed already.
pub fn open_blocker(db: &Db, blocker_id: i64) -> Result<(Blocker, Step), String> {
    let b = db::blocker_get(db, blocker_id).map_err(|e| format!("no blocker {blocker_id}: {e}"))?;
    if b.status != "open" {
        return Err(format!(
            "Blocker {} is already {}: {}",
            b.id, b.status, b.resolution
        ));
    }
    let step = db::step_get(db, b.step_id.unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok((b, step))
}

/// The owner's reply in the blocker's chat, read by its meaning. No card waiting: the answer it picks becomes the
/// resolution card. A card waiting: a clear yes applies it, a clear no clears it, a different answer makes a new card.
/// Anything unclear, or no model, is asked again plainer; nothing is guessed and nothing changes. Talk and a go-ahead
/// to work need the chat (`chat::say`); here they are asked again too.
pub fn reply(
    db: &Db,
    inbox: &dyn Inbox,
    reader: &Reader,
    blocker_id: i64,
    owner: &str,
    run_id: Option<&str>,
) -> Result<Reply, String> {
    let (b, step) = open_blocker(db, blocker_id)?;
    let m = read(db, reader, &b, &step, owner, "", run_id)?;
    // A question back about the judge's consultation is the judge's to answer (step 50).
    if b.raised_by == "judge"
        && m.as_ref().is_some_and(|m| m.meaning == "talk")
        && let Some(j) = &reader.judge
        && let Some(t) = consult(j, &b, &step, owner, "", run_id)
    {
        return Ok(Reply::Ask(t));
    }
    act_on(db, inbox, &b, m, run_id)
}

/// Reads the owner's reply by its meaning (with the chat so far, when there is one) and writes the timeline line. None
/// when no model could read it.
pub fn read(
    db: &Db,
    reader: &Reader,
    b: &Blocker,
    step: &Step,
    owner: &str,
    chat: &str,
    run_id: Option<&str>,
) -> Result<Option<Meaning>, String> {
    let decisions = db::plan_project(db, b.plan_id)
        .and_then(|p| db::decisions_of_project(db, &p))
        .map(|l| db::decision_lines(&l))
        .unwrap_or_default();
    let prompt = reader_prompt_with(b, step, owner, chat, &decisions);
    let title = format!("Runner: reading your reply, step {}", step.number);
    // The reader knows the case too (step 44): what the step is, what happened in it, what the owner said before.
    let case = super::case::packet(db, step, None, reader.setup).unwrap_or_default();
    let read = super::handover::ask_judge(
        reader.env,
        reader.setup,
        reader.model,
        READER_SYSTEM,
        &title,
        &case,
        &prompt,
    );
    let (mut by, mut m) = match read {
        Ok((by, t, _)) => (by, parse_meaning(&t).map(|m| m.of_reply(owner))),
        Err(e) => (format!("no model ({e})"), None),
    };
    // A take-back read beside a question waiting is checked on its own: a "no, don't ask again" to the question now
    // was read as taking back a like decision (live, 2026-12-08). Answered "it answers the question", the reply is read
    // again without the decisions, so it cannot be a take-back.
    if let Some(found) = m
        .as_ref()
        .filter(|m| m.meaning == "forget" && !m.forget.is_empty())
    {
        let named = decisions
            .lines()
            .filter(|l| {
                found
                    .forget
                    .iter()
                    .any(|id| l.starts_with(&format!("[{id}]")))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let check = take_back_check(b, step, owner, &named);
        let answers_now = super::handover::ask_small(
            reader.env,
            reader.setup,
            reader.model,
            TAKE_BACK_SYSTEM,
            &title,
            &check,
        )
        .ok()
        .and_then(|(_, t, _)| crate::plan::js::json_in(&t))
        .is_some_and(|v| v["takes_back"] == false);
        if answers_now {
            let again = reader_prompt_with(b, step, owner, chat, "");
            m = super::handover::ask_judge(
                reader.env,
                reader.setup,
                reader.model,
                READER_SYSTEM,
                &title,
                &case,
                &again,
            )
            .ok()
            .and_then(|(_, t, _)| parse_meaning(&t))
            .map(|m| m.of_reply(owner));
        }
    }
    // Step 49b: a reply the reader could not read is the plan's judge's to read, with the whole case; it never guesses
    // either. No answer from the judge: asked again plainer, as before.
    if m.as_ref().is_none_or(|m| m.meaning == "unclear")
        && let Some(j) = &reader.judge
        && let Some((jm, jby)) = judge_reads(j, b, step, owner, chat, run_id)
    {
        m = Some(jm);
        by = jby;
    }
    let said = match &m {
        Some(m) => format!(
            "{}{}",
            m.meaning,
            m.answer.map(|a| format!(" {a}")).unwrap_or_default()
        ),
        None => "could not be read".into(),
    };
    db::timeline_add(
        db,
        b.plan_id,
        run_id,
        Some(step.id),
        "runner",
        READ_EVENT,
        &format!(
            "blocker {}: the owner's reply read as {said} (by {by})",
            b.id
        ),
        &json!({"blocker_id": b.id, "by": by, "meaning": m.as_ref().map(|m| m.meaning.clone())}),
    )
    .map_err(|e| e.to_string())?;
    Ok(m)
}

/// The offered answer a reading picks (from 1). A grant for the whole project needs the reply to name the project: with
/// no scope in the owner's words it is the plan's (the default), so a project-wide yes is never read into "don't ask
/// again".
pub fn picked(m: &Meaning, offered: &[(Act, String)]) -> Option<usize> {
    let n = m.answer?;
    let act = &offered.get(n.checked_sub(1)?)?.0;
    if *act == Act::GrantProject
        && m.remember.is_empty()
        && let Some(i) = offered.iter().position(|(a, _)| *a == Act::GrantPlan)
    {
        return Some(i + 1);
    }
    Some(n)
}

/// What a reply read as an answer, a confirm or a decline does to the blocker; anything else (unclear, nothing read,
/// talk or work with no chat to take them) is asked again plainer, and nothing changes.
pub fn act_on(
    db: &Db,
    inbox: &dyn Inbox,
    b: &Blocker,
    m: Option<Meaning>,
    run_id: Option<&str>,
) -> Result<Reply, String> {
    let card = !text(&b.pending, "card").is_empty();
    let Some(m) = m else {
        return Ok(Reply::Ask(ask_again(b, "", card)));
    };
    match m.meaning.as_str() {
        "confirm" if card => confirm(db, inbox, b.id, run_id),
        // A no to the question itself (no card waiting) that names an answer is that answer.
        "decline" if !card && m.answer.is_some() => {
            let n = picked(&m, &answers(&b.kind, &b.detail)).unwrap_or(1);
            choose_broad(
                db,
                inbox,
                b.id,
                n.saturating_sub(1),
                &m.value,
                run_id,
                (&m.remember, &m.words),
                &m.breadth,
            )
            .or_else(|_| Ok(Reply::Ask(ask_again(b, &m.plainer, card))))
        }
        "decline" if card => {
            db::blocker_set_pending(db, b.id, &Value::Null).map_err(|e| e.to_string())?;
            let b = db::blocker_get(db, b.id).map_err(|e| e.to_string())?;
            put_item(db, inbox, &b)?;
            Ok(Reply::Declined(format!(
                "Left as it is. {}",
                ask_again(&b, "", false)
            )))
        }
        "forget" if !m.forget.is_empty() => forget_card(db, inbox, b, &m.forget, &m.words),
        "answer" => match picked(&m, &answers(&b.kind, &b.detail)) {
            Some(n) if n >= 1 => choose_broad(
                db,
                inbox,
                b.id,
                n - 1,
                &m.value,
                run_id,
                (&m.remember, &m.words),
                &m.breadth,
            )
            .or_else(|_| Ok(Reply::Ask(ask_again(b, &m.plainer, card)))),
            _ => Ok(Reply::Ask(ask_again(b, &m.plainer, card))),
        },
        _ => Ok(Reply::Ask(ask_again(b, &m.plainer, card))),
    }
}

/// An answer picked (a form button, or the reply's meaning): its resolution card, waiting for the owner's confirm.
/// `value` is the owner's own words for an answer that needs them; without them he is asked for them. The answer to an
/// owner action's question (`asks`) needs no confirm: his words go to the step at once.
pub fn choose(
    db: &Db,
    inbox: &dyn Inbox,
    blocker_id: i64,
    index: usize,
    value: &str,
    run_id: Option<&str>,
) -> Result<Reply, String> {
    choose_with(db, inbox, blocker_id, index, value, run_id, "", "")
}

/// As `choose`, with how far the owner said the answer holds (`remember`: "step", "plan", "project" or "") and his own
/// words, kept with a remembered decision. A grant answer takes the scope he named; a "no" keeps it.
#[allow(clippy::too_many_arguments)]
pub fn choose_with(
    db: &Db,
    inbox: &dyn Inbox,
    blocker_id: i64,
    index: usize,
    value: &str,
    run_id: Option<&str>,
    remember: &str,
    owner_words: &str,
) -> Result<Reply, String> {
    choose_broad(
        db,
        inbox,
        blocker_id,
        index,
        value,
        run_id,
        (remember, owner_words),
        &[],
    )
}

/// As `choose_with`, with how much further than the thing asked a grant reply reaches (`breadth`, names of
/// `procgrant::Breadth`; others are dropped): the card shows every grant it makes and the confirm writes them all, with
/// the same scope. A no and anything that is not a grant take none.
#[allow(clippy::too_many_arguments)]
pub fn choose_broad(
    db: &Db,
    inbox: &dyn Inbox,
    blocker_id: i64,
    index: usize,
    value: &str,
    run_id: Option<&str>,
    (remember, owner_words): (&str, &str),
    breadth: &[String],
) -> Result<Reply, String> {
    let (b, step) = open_blocker(db, blocker_id)?;
    let offered = answers(&b.kind, &b.detail);
    let Some((mut act, mut words)) = offered.get(index).cloned() else {
        return Err(format!(
            "Blocker {} offers {} answers.",
            b.id,
            offered.len()
        ));
    };
    if matches!(act, Act::GrantStep | Act::GrantPlan | Act::GrantProject) {
        let named = match remember {
            "step" => Some(Act::GrantStep),
            "plan" => Some(Act::GrantPlan),
            "project" => Some(Act::GrantProject),
            _ => None,
        };
        if let Some(n) = named
            && let Some((a, w)) = offered.iter().find(|(a, _)| *a == n)
        {
            act = a.clone();
            words = w.clone();
        }
    }
    let scope = if act == Act::Refuse { remember } else { "" };
    let value = value.trim();
    if act == Act::EnterSecret {
        return Ok(Reply::Ask(format!(
            "Enter {} in this Inbox item's form: it goes straight to the credential store, never into the chat or the \
             logs.",
            text(&b.detail, "name")
        )));
    }
    if act.needs_words() && value.is_empty() {
        let what = match act {
            Act::OwnChoice => "Which choice should it be? Say it in a line.",
            Act::MyWay => "How should the brief say it? Give the line.",
            Act::RetryWithNote => "What should the note to the step say?",
            Act::Answer => "What is your answer for the step?",
            _ => "What should change in the step? Say it in a line.",
        };
        return Ok(Reply::Ask(what.into()));
    }
    if act == Act::Answer && !asks(&b.detail).is_empty() {
        // The owner's words are the answer to the question asked: they go to the step at once, no confirm.
        let done = apply(db, &b, &step, &act, value, run_id).map_err(|e| e.to_string())?;
        resolve(db, inbox, &b, &step, &words, &done, run_id)?;
        settle_joined(
            db,
            inbox,
            &b,
            &act,
            value,
            &words,
            &Remembered::default(),
            run_id,
        )?;
        return Ok(Reply::Resolved(done));
    }
    let mut card = card_with(db, &b, &step, &act, value, scope).map_err(|e| e.to_string())?;
    let wider = if matches!(act, Act::GrantStep | Act::GrantPlan | Act::GrantProject) {
        broader(&b.detail, breadth)
    } else {
        Vec::new()
    };
    if !wider.is_empty() {
        let list = wider
            .iter()
            .map(|w| w.words())
            .collect::<Vec<_>>()
            .join("; ");
        card = format!(
            "{} Your words also reach further, so the same grant covers: {list}.",
            card.strip_suffix(" Confirm?").unwrap_or(&card).trim_end()
        ) + " Confirm?";
    }
    db::blocker_set_pending(
        db,
        b.id,
        &json!({"act": act.id(), "answer": words, "value": value, "card": card, "scope": scope,
            "words": owner_words.trim(),
            "breadth": wider.iter().map(|w| w.id()).collect::<Vec<_>>()}),
    )
    .map_err(|e| e.to_string())?;
    let b = db::blocker_get(db, b.id).map_err(|e| e.to_string())?;
    put_item(db, inbox, &b)?;
    Ok(Reply::Card(card))
}

/// The resolution card: the exact change in plain words, ending with "Confirm?".
pub fn card(db: &Db, b: &Blocker, step: &Step, act: &Act, value: &str) -> Res<String> {
    card_with(db, b, step, act, value, "")
}

/// Where a remembered "no" holds, in words.
fn scope_words(scope: &str, step: &Step) -> String {
    match scope {
        "step" => format!("step {} only", step.number),
        "project" => "every plan of this project".into(),
        _ => "this plan".into(),
    }
}

fn card_with(
    db: &Db,
    b: &Blocker,
    step: &Step,
    act: &Act,
    value: &str,
    scope: &str,
) -> Res<String> {
    let n = &step.number;
    let again = format!("and run step {n} again");
    let body = match act {
        Act::GrantStep => format!(
            "I'll add a grant to {} for step {n} only, {again}.",
            grant_words(&b.detail)
        ),
        Act::GrantPlan => format!(
            "I'll add a grant to {} for the whole plan, {again}.",
            grant_words(&b.detail)
        ),
        Act::GrantProject => format!(
            "I'll add a grant to {} for every plan of this project (it holds until you take it back), {again}.",
            grant_words(&b.detail)
        ),
        Act::Refuse => format!(
            "I'll remember your no to {} for {}: it is not asked again and the step does without it, {again}.",
            grant_words(&b.detail),
            scope_words(scope, step)
        ),
        Act::Myself => format!(
            "You do this yourself: {}. I'll note that you did it {again}.",
            b.need
        ),
        Act::Skip => format!(
            "I'll drop step {n} ({}) from the plan; steps that need it keep waiting.",
            step.title
        ),
        Act::EnterSecret => format!(
            "I'll keep {} in the credential store {again}.",
            text(&b.detail, "name")
        ),
        Act::Pick(o) => format!(
            "I'll add to the brief's Design: \"{o}\" (why: your pick for step {n}: {}), {again}.",
            b.need
        ),
        Act::OwnChoice => format!(
            "I'll add to the brief's Design: \"{value}\" (why: your choice for step {n}: {}), {again}.",
            b.need
        ),
        Act::JagnarPicks => format!(
            "Step {n} picks one itself and records the choice and why as a decision, {again}."
        ),
        Act::AsProposed | Act::MyWay => {
            let line = if *act == Act::MyWay {
                value.to_string()
            } else {
                text(&b.detail, "proposal")
            };
            let replaces = text(&b.detail, "replaces");
            if let Some(c) = replaced_check(db, step, &replaces)? {
                format!(
                    "I'll change step {n}'s check \"{}\" to \"{}\", {again}.",
                    super::view::check_words(&c),
                    check_line(&line)
                )
            } else {
                let brief = db::plan_get(db, b.plan_id)?.brief;
                let gone = if !replaces.is_empty() && brief_has(&brief, &replaces) {
                    format!(" in place of \"{replaces}\"")
                } else {
                    String::new()
                };
                format!("I'll change the brief: Design \"{line}\"{gone}, {again}.")
            }
        }
        Act::Done => format!("I'll note that you did it ({}), {again}.", b.need),
        Act::OnScreen => format!(
            "I'll do it on your screen now, while you are there:\n{}\nFor that I'll add a grant to use the screen ({SCREEN_TOOL}) \
             for step {n} only, and step {n} goes on here as its next attempt; the runner checks it like any other.",
            guided_steps(&b.detail)
        ),
        Act::Yes => format!(
            "I'll note your yes to: {} (any payment stays yours to make), {again}.",
            b.need
        ),
        Act::No => format!(
            "I'll add to the brief's Not doing: \"{}\", {again} to find a way without it.",
            b.need
        ),
        Act::RetryWithNote => format!("I'll give step {n} your note: \"{value}\", {again}."),
        Act::Answer => format!("I'll give step {n} your answer: \"{value}\", {again}."),
        Act::ChangeStep => format!("I'll give step {n} your change: \"{value}\", {again} with it."),
    };
    Ok(format!("{body} Confirm?"))
}

fn same_line(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn brief_has(brief: &db::Brief, line: &str) -> bool {
    brief.design.iter().any(|d| same_line(&d.text, line))
        || brief.constraints.iter().any(|c| same_line(c, line))
        || brief.not_doing.iter().any(|c| same_line(c, line))
}

/// A line about a check without its label ("Check 12: ...", "check: ...").
pub(super) fn check_line(line: &str) -> &str {
    let t = line.trim();
    let Some(rest) = t
        .get(..5)
        .filter(|h| h.eq_ignore_ascii_case("check"))
        .map(|_| &t[5..])
    else {
        return t;
    };
    // An optional step number ("12", "12a") between the word and the colon.
    let rest = rest
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_alphanumeric());
    match rest.trim_start().strip_prefix(':') {
        Some(r) => r.trim(),
        None => t,
    }
}

/// The step's check a design change replaces (found in the Windows live proof, step 32: "Check 12: ... works from
/// there" changed only the brief, so the runner ran the old check and the same question came again): the check whose
/// words are the replaced line (its label aside), else the one whose command the replaced line names.
pub(super) fn replaced_check(db: &Db, step: &Step, replaces: &str) -> Res<Option<db::Check>> {
    if replaces.trim().is_empty() {
        return Ok(None);
    }
    let words = check_line(replaces);
    let all = db::checks(db, step.plan_id, Some(step.id))?;
    if let Some(c) = all
        .iter()
        .find(|c| same_line(&super::view::check_words(c), words))
    {
        return Ok(Some(c.clone()));
    }
    Ok(all.into_iter().find(|c| {
        c.spec["command"].as_str().is_some_and(|cmd| {
            !cmd.trim().is_empty() && replaces.contains(&format!("`{}`", cmd.trim()))
        })
    }))
}

/// The owner confirmed the waiting card (a button, or a reply that clearly agrees): the change is applied, the
/// blocker resolved and its Inbox item removed at once; the timeline says what the owner's answer did. The caller
/// writes the plan's view again.
pub fn confirm(
    db: &Db,
    inbox: &dyn Inbox,
    blocker_id: i64,
    run_id: Option<&str>,
) -> Result<Reply, String> {
    let (b, step) = open_blocker(db, blocker_id)?;
    if b.pending["act"].as_str() == Some(FORGET_ACT) {
        return forget_confirmed(db, inbox, &b, &step, run_id);
    }
    let Some(act) = b.pending["act"].as_str().and_then(Act::from_id) else {
        return Ok(Reply::Ask(ask_again(&b, "", false)));
    };
    let value = text(&b.pending, "value");
    let answer = text(&b.pending, "answer");
    let remembered = Remembered {
        scope: text(&b.pending, "scope"),
        words: text(&b.pending, "words"),
        breadth: list(&b.pending, "breadth"),
    };
    let done =
        apply_with(db, &b, &step, &act, &value, run_id, &remembered).map_err(|e| e.to_string())?;
    if act == Act::OnScreen {
        // The go-ahead is given, the question is not settled yet: the blocker stays open (its item without the card)
        // until the chat's attempt settles it.
        db::blocker_set_pending(db, b.id, &Value::Null).map_err(|e| e.to_string())?;
        let open = db::blocker_get(db, b.id).map_err(|e| e.to_string())?;
        put_item(db, inbox, &open)?;
        db::timeline_add(
            db,
            b.plan_id,
            run_id,
            Some(step.id),
            "owner",
            GO_AHEAD_EVENT,
            &format!(
                "owner granted the screen for step {}: {}; it goes on in its chat now",
                step.number,
                done.join("; ")
            ),
            &json!({"blocker_id": b.id, "kind": b.kind, "answer": answer, "done": done}),
        )
        .map_err(|e| e.to_string())?;
        return Ok(Reply::DoHere(done));
    }
    resolve(db, inbox, &b, &step, &answer, &done, run_id)?;
    settle_joined(db, inbox, &b, &act, &value, &answer, &remembered, run_id)?;
    Ok(Reply::Resolved(done))
}

/// The step was done in its chat and the runner's check passed: the blocker is resolved and its item removed at once.
pub fn worked_in_chat(
    db: &Db,
    inbox: &dyn Inbox,
    blocker_id: i64,
    run_id: Option<&str>,
    how: &str,
) -> Result<(), String> {
    let (b, step) = open_blocker(db, blocker_id)?;
    db::blocker_close(db, b.id, "resolved", how).map_err(|e| e.to_string())?;
    db::blocker_set_pending(db, b.id, &Value::Null).map_err(|e| e.to_string())?;
    let gone = inbox.resolve(&key(b.id));
    db::timeline_add(
        db,
        b.plan_id,
        run_id,
        Some(step.id),
        "runner",
        RESOLVED_EVENT,
        &format!("blocker {}: {how}", b.id),
        &json!({"blocker_id": b.id, "kind": b.kind, "done": [how], "chat": true}),
    )
    .map_err(|e| e.to_string())?;
    gone.map(|_| ()).map_err(|e| {
        format!(
            "blocker {} resolved; its Inbox item could not be removed: {e}",
            b.id
        )
    })
}

/// The pending act of a card that takes remembered decisions back.
const FORGET_ACT: &str = "forget";

/// The owner asked, in the blocker's chat, to take remembered decisions back: a card naming them, waiting for his
/// confirm. Numbers that are not this project's decisions are left out; none left is asked again.
fn forget_card(
    db: &Db,
    inbox: &dyn Inbox,
    b: &Blocker,
    ids: &[i64],
    owner_words: &str,
) -> Result<Reply, String> {
    let project = db::plan_project(db, b.plan_id).map_err(|e| e.to_string())?;
    let all = db::decisions_of_project(db, &project).map_err(|e| e.to_string())?;
    let found: Vec<&Grant> = all.iter().filter(|g| ids.contains(&g.id)).collect();
    if found.is_empty() {
        return Ok(Reply::Ask(format!(
            "I could not find that decision among this project's remembered ones. Which one should I take back? {}",
            db::decision_lines(&all)
        )));
    }
    let card = format!(
        "I'll take back: {}. From now on it is asked again. Confirm?",
        found
            .iter()
            .map(|g| g.reminder())
            .collect::<Vec<_>>()
            .join("; ")
    );
    let ids: Vec<i64> = found.iter().map(|g| g.id).collect();
    db::blocker_set_pending(
        db,
        b.id,
        &json!({"act": FORGET_ACT, "ids": ids, "card": card, "words": owner_words.trim()}),
    )
    .map_err(|e| e.to_string())?;
    let b = db::blocker_get(db, b.id).map_err(|e| e.to_string())?;
    put_item(db, inbox, &b)?;
    Ok(Reply::Card(card))
}

/// The owner confirmed taking decisions back: they no longer hold anywhere (running steps too); the blocker's own
/// question stays open.
fn forget_confirmed(
    db: &Db,
    inbox: &dyn Inbox,
    b: &Blocker,
    step: &Step,
    run_id: Option<&str>,
) -> Result<Reply, String> {
    let project = db::plan_project(db, b.plan_id).map_err(|e| e.to_string())?;
    let words = text(&b.pending, "words");
    let ids: Vec<i64> = b.pending["ids"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_default();
    let mut gone = Vec::new();
    for id in ids {
        if let Some(g) = take_back(db, &project, b.plan_id, run_id, Some(step.id), id, &words)
            .map_err(|e| e.to_string())?
        {
            gone.push(g.reminder());
        }
    }
    db::blocker_set_pending(db, b.id, &Value::Null).map_err(|e| e.to_string())?;
    let open = db::blocker_get(db, b.id).map_err(|e| e.to_string())?;
    put_item(db, inbox, &open)?;
    Ok(Reply::Declined(format!(
        "Taken back: {}. {}",
        gone.join("; "),
        ask_again(&open, "", false)
    )))
}

/// Takes one remembered decision back for good (the owner confirmed in words): revoked in the database, dropped from
/// every running session's gate, and a timeline line on the plan. Shared by every chat of the project.
pub fn take_back(
    db: &Db,
    project_id: &str,
    plan_id: i64,
    run_id: Option<&str>,
    step_id: Option<i64>,
    id: i64,
    words: &str,
) -> Res<Option<Grant>> {
    let Some(g) = db::decision_revoke(db, project_id, id, words)? else {
        return Ok(None);
    };
    grants::session_drop_grant(id);
    db::timeline_add(
        db,
        plan_id,
        run_id,
        step_id,
        "owner",
        TAKEN_BACK_EVENT,
        &format!("the owner took back: {}", g.reminder()),
        &json!({"grant": id, "words": words}),
    )?;
    Ok(Some(g))
}

/// The timeline event of a remembered decision taken back.
pub const TAKEN_BACK_EVENT: &str = "decision_taken_back";

/// How an owner's own words given through the Inbox start, as kept in a step's fact (`note`): the answer to a blocker,
/// or a note to retry with.
pub const OWNER_SAID: [&str; 2] = ["The owner's answer: ", "The owner's note: "];

/// The fact holds the owner's own words for its step (a settled answer, never the agent's guess).
pub fn owner_said(f: &db::Fact) -> bool {
    f.kind == "promise" && OWNER_SAID.iter().any(|p| f.text.starts_with(p))
}

fn note(db: &Db, step: &Step, text: &str) -> Res<()> {
    db::fact_add(
        db,
        step.plan_id,
        Some(step.id),
        "promise",
        text,
        &step.number,
    )
    .map(|_| ())
}

/// What the confirmed answer changes: a grant row, a brief line or a fact; the step reopened, or dropped.
fn apply(
    db: &Db,
    b: &Blocker,
    step: &Step,
    act: &Act,
    value: &str,
    run_id: Option<&str>,
) -> Res<Vec<String>> {
    apply_with(db, b, step, act, value, run_id, &Remembered::default())
}

/// How far a confirmed answer holds and the owner's words, kept with the decision.
#[derive(Default)]
struct Remembered {
    scope: String,
    words: String,
    /// Names of the `procgrant::Breadth`s the card listed.
    breadth: Vec<String>,
}

fn apply_with(
    db: &Db,
    b: &Blocker,
    step: &Step,
    act: &Act,
    value: &str,
    _run_id: Option<&str>,
    rem: &Remembered,
) -> Res<Vec<String>> {
    let mut done = Vec::new();
    match act {
        Act::Refuse => {
            let target = grant_target(&b.detail);
            let for_step = (rem.scope == "step").then_some(step.id);
            let g = db::grant_remember(
                db,
                b.plan_id,
                &NewGrant {
                    step_id: for_step,
                    target_kind: &text(&b.detail, "target_kind"),
                    target: &target,
                    action: &text(&b.detail, "action"),
                    granted_by: "owner",
                    why: &b.need,
                },
                &rem.scope,
                true,
                &rem.words,
            )?;
            // A session still at work on the step is refused at once.
            if let Some(a) = db::attempts(db, step.id)?
                .into_iter()
                .rev()
                .find(|a| !a.session_id.is_empty())
            {
                grants::session_add_denial(&a.session_id, g.clone());
            }
            note(
                db,
                step,
                &format!(
                    "The owner said no to {} and asked not to be asked again ({}). Do the step without it; do not ask \
                     for it with grant_request.",
                    grant_words(&b.detail),
                    g.reminder()
                ),
            )?;
            done.push(format!("decision {}: {}", g.id, g.reminder()));
        }
        Act::GrantStep | Act::GrantPlan | Act::GrantProject => {
            let for_step = if *act == Act::GrantStep {
                Some(step.id)
            } else {
                None
            };
            let target = grant_target(&b.detail);
            let g = db::grant_remember(
                db,
                b.plan_id,
                &NewGrant {
                    step_id: for_step,
                    target_kind: &text(&b.detail, "target_kind"),
                    target: &target,
                    action: &text(&b.detail, "action"),
                    granted_by: "owner",
                    why: &b.need,
                },
                if *act == Act::GrantProject {
                    "project"
                } else {
                    ""
                },
                false,
                &rem.words,
            )?;
            // A session still at work on the step sees the grant at once.
            if let Some(a) = db::attempts(db, step.id)?
                .into_iter()
                .rev()
                .find(|a| !a.session_id.is_empty())
            {
                grants::session_add_grant(&a.session_id, g.clone());
            }
            let scope = if for_step.is_some() {
                format!("step {}", step.number)
            } else if *act == Act::GrantProject {
                "every plan of this project".into()
            } else {
                "the plan".into()
            };
            done.push(format!(
                "grant {}: {} for {scope}",
                g.id,
                grant_words(&b.detail)
            ));
            // What the owner's words reach beyond the thing asked (a class the confirm card listed).
            for w in rem
                .breadth
                .iter()
                .filter_map(|n| super::procgrant::Breadth::parse(n))
            {
                let (kind, target, action) = w.grant();
                let g = db::grant_remember(
                    db,
                    b.plan_id,
                    &NewGrant {
                        step_id: for_step,
                        target_kind: kind,
                        target,
                        action,
                        granted_by: "owner",
                        why: &b.need,
                    },
                    if *act == Act::GrantProject {
                        "project"
                    } else {
                        ""
                    },
                    false,
                    &rem.words,
                )?;
                if let Some(a) = db::attempts(db, step.id)?
                    .into_iter()
                    .rev()
                    .find(|a| !a.session_id.is_empty())
                {
                    grants::session_add_grant(&a.session_id, g.clone());
                }
                done.push(format!("grant {}: {} for {scope}", g.id, w.words()));
            }
        }
        Act::Myself => {
            note(db, step, &format!("The owner did this: {}", b.need))?;
            done.push(format!("noted that you did it: {}", b.need));
        }
        Act::Done => {
            note(db, step, &format!("The owner did it: {}", b.need))?;
            done.push(format!("noted that you did it: {}", b.need));
        }
        Act::OnScreen => {
            let g = db::grant_add(
                db,
                b.plan_id,
                &NewGrant {
                    step_id: Some(step.id),
                    target_kind: "program",
                    target: SCREEN_TOOL,
                    action: "run",
                    granted_by: "owner",
                    why: &format!("do on the owner's screen while he is there: {}", b.need),
                },
            )?;
            done.push(format!(
                "grant {}: run program {SCREEN_TOOL} for step {}",
                g.id, step.number
            ));
            // The chat's attempt takes the step from here (it is not reopened for the run).
            return Ok(done);
        }
        Act::Yes => {
            note(
                db,
                step,
                &format!(
                    "The owner said yes to: {} (any payment is his own to make)",
                    b.need
                ),
            )?;
            done.push(format!("noted your yes: {}", b.need));
        }
        Act::JagnarPicks => {
            note(
                db,
                step,
                &format!(
                    "The owner left this to the step: {}. Pick one, record it with fact_add (kind decision) and why, and go on.",
                    b.need
                ),
            )?;
            done.push("the step picks and records it".into());
        }
        Act::Answer => {
            note(db, step, &format!("The owner's answer: {value}"))?;
            done.push(format!("your answer for step {}: {value}", step.number));
        }
        Act::RetryWithNote => {
            note(db, step, &format!("The owner's note: {value}"))?;
            done.push(format!("your note for step {}: {value}", step.number));
        }
        Act::ChangeStep => {
            note(
                db,
                step,
                &format!("The owner's change for this step: {value}"),
            )?;
            done.push(format!("your change for step {}: {value}", step.number));
        }
        Act::AsProposed | Act::MyWay
            if replaced_check(db, step, &text(&b.detail, "replaces"))?.is_some() =>
        {
            // A change to one of the step's checks: the check itself is replaced, so the runner runs the new one.
            let line = if *act == Act::MyWay {
                value.to_string()
            } else {
                text(&b.detail, "proposal")
            };
            let old = replaced_check(db, step, &text(&b.detail, "replaces"))?.expect("found above");
            let words = check_line(&line).to_string();
            let (kind, spec) = super::import::check_from_words(&words);
            db::check_remove(db, old.id)?;
            db::check_add(db, b.plan_id, Some(step.id), &kind, &spec)?;
            done.push(format!(
                "step {}'s check: {words} (was: {})",
                step.number,
                super::view::check_words(&old)
            ));
        }
        Act::Pick(_) | Act::OwnChoice | Act::AsProposed | Act::MyWay | Act::No => {
            let mut brief = db::plan_get(db, b.plan_id)?.brief;
            match act {
                Act::No => {
                    brief.not_doing.push(b.need.clone());
                    done.push(format!("brief, not doing: {}", b.need));
                }
                Act::Pick(o) => {
                    brief.design.push(Decision {
                        text: o.clone(),
                        why: format!("the owner's pick for step {}: {}", step.number, b.need),
                    });
                    done.push(format!("brief, design: {o}"));
                }
                Act::OwnChoice => {
                    brief.design.push(Decision {
                        text: value.to_string(),
                        why: format!("the owner's choice for step {}: {}", step.number, b.need),
                    });
                    done.push(format!("brief, design: {value}"));
                }
                _ => {
                    let line = if *act == Act::MyWay {
                        value.to_string()
                    } else {
                        text(&b.detail, "proposal")
                    };
                    let replaces = text(&b.detail, "replaces");
                    if !replaces.is_empty() && brief_has(&brief, &replaces) {
                        brief.design.retain(|d| !same_line(&d.text, &replaces));
                        brief.constraints.retain(|c| !same_line(c, &replaces));
                        brief.not_doing.retain(|c| !same_line(c, &replaces));
                        done.push(format!("brief, removed: {replaces}"));
                    }
                    let why = text(&b.detail, "why");
                    let why = if why.is_empty() {
                        format!("the owner's change for step {}: {}", step.number, b.need)
                    } else {
                        why
                    };
                    brief.design.push(Decision {
                        text: line.clone(),
                        why,
                    });
                    done.push(format!("brief, design: {line}"));
                }
            }
            db::plan_set_brief(db, b.plan_id, &brief)?;
        }
        Act::Skip => {
            db::step_set_status(db, step.id, Status::Dropped)?;
            done.push(format!("step {} dropped", step.number));
            return Ok(done);
        }
        Act::EnterSecret => {
            done.push(format!(
                "{} kept in the credential store",
                text(&b.detail, "name")
            ));
        }
    }
    if step.status == Status::SetAside {
        db::step_set_status(db, step.id, Status::Open)?;
        done.push(format!("step {} reopened", step.number));
    }
    Ok(done)
}

/// Closes the blocker as resolved, removes its item at once and writes the timeline line.
fn resolve(
    db: &Db,
    inbox: &dyn Inbox,
    b: &Blocker,
    step: &Step,
    answer: &str,
    done: &[String],
    run_id: Option<&str>,
) -> Result<(), String> {
    let resolution = done.join("; ");
    db::blocker_close(db, b.id, "resolved", &resolution).map_err(|e| e.to_string())?;
    db::blocker_set_pending(db, b.id, &Value::Null).map_err(|e| e.to_string())?;
    let gone = inbox.resolve(&key(b.id));
    let verb = match b.kind.as_str() {
        "grant" if answer.starts_with("grant") => "granted".to_string(),
        _ => format!("answered \"{answer}\""),
    };
    let what = if b.kind == "grant" && verb == "granted" {
        grant_words(&b.detail)
    } else {
        checks::tail(&b.need, 200)
    };
    db::timeline_add(
        db,
        b.plan_id,
        run_id,
        Some(step.id),
        "owner",
        RESOLVED_EVENT,
        &format!("owner {verb} {what}: {resolution}"),
        &json!({"blocker_id": b.id, "kind": b.kind, "answer": answer, "done": done}),
    )
    .map_err(|e| e.to_string())?;
    if b.raised_by == "judge" {
        settled(db, b, step, answer, done, run_id).map_err(|e| e.to_string())?;
    }
    gone.map(|_| ()).map_err(|e| {
        format!(
            "blocker {} resolved; its Inbox item could not be removed: {e}",
            b.id
        )
    })
}

/// The timeline line of a consultation the owner settled (step 50): its data's `instruction` goes into the step's
/// waiting session when the step goes on.
pub const JUDGE_SETTLED_EVENT: &str = "judge_settled";

/// The owner settled the plan's judge's consultation: the owner's final word in the judge's log (never asked again in
/// the plan) and in the step's facts, and the instruction for the step's session.
fn settled(
    db: &Db,
    b: &Blocker,
    step: &Step,
    answer: &str,
    done: &[String],
    run_id: Option<&str>,
) -> Res<()> {
    let word = format!("{answer} ({})", done.join("; "));
    super::runjudge::owner_word(db, b.plan_id, run_id, Some(step.id), &b.need, &word)?;
    note(db, step, &format!("The owner's answer: {}: {word}", b.need))?;
    let instruction = format!(
        "The owner settled the question the plan's judge brought them (\"{}\"): {word}. This is the owner's final \
         word: follow it, and go on with the step from here.",
        b.need
    );
    db::timeline_add(
        db,
        b.plan_id,
        run_id,
        Some(step.id),
        "owner",
        JUDGE_SETTLED_EVENT,
        &format!(
            "blocker {}: the owner settled the judge's question: {word}",
            b.id
        ),
        &json!({"blocker_id": b.id, "instruction": instruction}),
    )?;
    Ok(())
}

/// The plan's judge's question when the owner asks back about its consultation (step 50).
pub const JUDGE_CONSULTS: &str = "The owner asks back about the question you brought them in the Inbox. Answer the \
owner plainly and briefly in \"decided\": the answer is your reply to them (what an option means, what it would \
break, why you recommend one), with why. Do not settle the question for them: they pick, or give their own answer.";

/// The plan's judge answers the owner's question back about its consultation (raised by the judge). None with no
/// answer: the chat goes on as before.
pub fn consult(
    j: &super::runjudge::Judge,
    b: &Blocker,
    step: &Step,
    said: &str,
    chat: &str,
    run_id: Option<&str>,
) -> Option<String> {
    let mut evidence = format!("Your consultation in the Inbox:\n{}\n", question(b, step));
    if !chat.trim().is_empty() {
        evidence.push_str(&format!("\nThe chat so far:\n{}\n", chat.trim()));
    }
    evidence.push_str(&format!("\nThe owner asks:\n{said}\n"));
    let a = j
        .ask(
            run_id,
            Some(step),
            "consultation",
            JUDGE_CONSULTS,
            &evidence,
        )
        .ok()?;
    Some(match a.verdict {
        super::runjudge::Verdict::Decided { answer, .. } => answer,
        super::runjudge::Verdict::AskOwner { problem, .. } => problem,
        super::runjudge::Verdict::Report { line }
        | super::runjudge::Verdict::LeaveOpen { line } => line,
        super::runjudge::Verdict::SendBack { what, .. } => what,
    })
}

/// A secret entered in the blocker's Inbox form: `put(project, name, value)` keeps it in the credential store
/// (`secrets::set`). The value goes nowhere else: not the database, the timeline, the Inbox or a model.
pub fn answer_secret(
    db: &Db,
    inbox: &dyn Inbox,
    put: &dyn Fn(&str, &str, &str) -> Result<(), String>,
    blocker_id: i64,
    value: &str,
    run_id: Option<&str>,
) -> Result<Reply, String> {
    let (b, step) = open_blocker(db, blocker_id)?;
    if b.kind != "secret" {
        return Err(format!(
            "Blocker {} asks for {}, not a secret.",
            b.id,
            kind_words(&b.kind)
        ));
    }
    if value.is_empty() {
        return Ok(Reply::Ask(format!(
            "Enter {} in the form; it was empty.",
            text(&b.detail, "name")
        )));
    }
    let plan = db::plan_get(db, b.plan_id).map_err(|e| e.to_string())?;
    let name = text(&b.detail, "name");
    put(&plan.project_id, &name, value)?;
    let done = apply(db, &b, &step, &Act::EnterSecret, "", run_id).map_err(|e| e.to_string())?;
    resolve(db, inbox, &b, &step, "enter it", &done, run_id)?;
    settle_joined(
        db,
        inbox,
        &b,
        &Act::EnterSecret,
        "",
        "enter it",
        &Remembered::default(),
        run_id,
    )?;
    Ok(Reply::Resolved(done))
}

// --- answered from the record (F17, F19) --------------------------------------------------------------------------

/// The plan's judge's question kind before an owner's question from a step reaches the Inbox: did the owner answer it
/// already?
pub const ON_RECORD: &str = "owner_on_record";
/// The timeline line of an owner's question answered from the record instead of being asked.
pub const FROM_RECORD_EVENT: &str = "answered_from_record";
/// The plan's judge's question kind when the owner settled a blocker and retro lessons wait: which of them did his
/// answer settle?
pub const LESSONS_SETTLED: &str = "lessons_settled";

/// What the owner already said and settled in this plan: his own words (the start form's chat, the run chat, his
/// answers and notes in the Inbox) and the questions he answered. Empty when he has said nothing yet.
pub fn owner_record(db: &Db, plan_id: i64) -> Res<Vec<String>> {
    let steps = db::steps(db, plan_id)?;
    let mut out: Vec<String> = db::facts(db, plan_id)?
        .iter()
        .filter(|f| owner_said(f) || f.kind == super::runjudge::OWNER_FACT)
        .map(|f| format!("The owner's words: {}", f.text))
        .collect();
    for b in db::blockers(db, plan_id)?
        .iter()
        .filter(|b| b.status == "resolved" && !b.resolution.is_empty())
    {
        let number = steps
            .iter()
            .find(|s| Some(s.id) == b.step_id)
            .map(|s| s.number.as_str())
            .unwrap_or("?");
        out.push(format!(
            "Asked for step {number}: \"{}\"; the owner's answer: {}",
            b.need, b.resolution
        ));
    }
    Ok(out)
}

/// The record a question is checked against: the owner's record, the brief's Design lines and the step's checks (the
/// start form adds the checks the owner agreed to there).
pub fn record_text(db: &Db, step: &Step, owner: &[String]) -> Res<String> {
    let mut lines = owner.to_vec();
    for d in db::plan_get(db, step.plan_id)?.brief.design {
        lines.push(format!("The brief's Design: {}", d.text));
    }
    for c in db::checks(db, step.plan_id, Some(step.id))? {
        lines.push(format!(
            "Step {}'s check: {}",
            step.number,
            super::view::check_words(&c)
        ));
    }
    Ok(lines.join("\n"))
}

/// The owner settled a blocker: the retro lessons still waiting for his confirm that his answer settles (they are
/// about the same question, either way) are closed as superseded, with their Inbox items at the next sync (Zorin
/// 2026-12-10, plan "py-dates": change 11, "use day/month/year", stayed open after he answered ISO). The plan's judge
/// reads each lesson beside his answer by meaning; a lesson about anything else stays. No answer from the judge closes
/// nothing. Answers the closed changes' ids.
pub fn close_settled_lessons(
    j: &super::runjudge::Judge,
    blocker_id: i64,
    run_id: Option<&str>,
) -> Result<Vec<i64>, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let b = db::blocker_get(j.db, blocker_id).map_err(e)?;
    if b.status != "resolved" {
        return Ok(Vec::new());
    }
    let lessons: Vec<super::change::PlanChange> = super::change::pending(j.db, b.plan_id)
        .map_err(e)?
        .into_iter()
        .filter(super::change::is_lesson)
        .collect();
    if lessons.is_empty() {
        return Ok(Vec::new());
    }
    let step = b.step_id.and_then(|id| db::step_get(j.db, id).ok());
    let question = "The owner just settled a question of this plan (below), and lessons from a run's retro still wait \
        for his confirm. Read each lesson beside his answer by its meaning, in any language: a lesson about the same \
        question (it would settle it, either way) is settled by his answer and is no longer his to confirm; a lesson \
        about anything else is not. Answer \"decided\" and add \"superseded\": [the change numbers of the lessons his \
        answer settles] (empty when none).";
    let mut evidence = format!(
        "The question: {}\nThe owner's answer: {}\n\nThe lessons waiting for his confirm:\n",
        b.need, b.resolution
    );
    for c in &lessons {
        evidence.push_str(&format!("change {}: {}\n", c.id, c.card));
    }
    let a = j.ask_about(
        run_id,
        step.as_ref(),
        LESSONS_SETTLED,
        question,
        &evidence,
        &b.need,
    )?;
    let named: Vec<i64> = a.raw["superseded"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut closed = Vec::new();
    for c in lessons.iter().filter(|c| named.contains(&c.id)) {
        super::change::supersede(
            j.db,
            c.id,
            run_id,
            &format!(
                "is no longer needed: the owner's answer to \"{}\" settled it ({})",
                b.need, b.resolution
            ),
        )
        .map_err(e)?;
        closed.push(c.id);
    }
    Ok(closed)
}

#[cfg(test)]
#[path = "blockers_tests.rs"]
mod tests;
