//! Plan changes (docs/RUNNER-V2.md section 1; PLAN-RUNNER-V2 steps 16 and 21): a plan changes only through a
//! conversation, and only on the owner's confirm. Nobody edits the plan file; its view is written from the database.
//!
//! - **The record.** A change is a row (`v2_changes`) with a plain-words card and the exact change: the doctor's split
//!   and its "the check itself is wrong" (section 6, decisions b and c), or the owner's edits asked in chat (steps
//!   added, changed, split or dropped, brief lines changed). Nothing in the plan moves until the owner confirms.
//! - **Asked in chat, read by meaning** (`say`). The plan agent (a model, Jagnar core's free models when it cannot
//!   answer) reads what the owner says against the plan as it is, the card waiting and the chat so far: a change (its
//!   exact edits), a confirm or a decline of the waiting card, talk (a question about what a change would mean), or
//!   unclear. The code keeps no word list: unclear, unreadable or no model at all is asked again plainer, never guessed.
//! - **Pauses only what it touches** (`hold`, `touches`, `holding`). From the moment a change is proposed, the steps it
//!   touches wait: the run skips them and works every other step. A step already at work is told to stop at a safe
//!   point (through the run's controls, into the running turn): finish the edit in hand, write its handover, stop. The
//!   runner also stops it at the end of its turn (`touching`) and keeps its handover; its session is closed.
//! - **The card** (`shown`): the exact change in plain words, what it means for done steps and later steps, and which
//!   steps are paused. One Inbox item per waiting change (`sync`, key `inbox::CHANGE_KEY_PREFIX`), made and removed only
//!   with it.
//! - **Applied on confirm, then resumed** (`confirm`, `leave`). The confirm applies the change (`apply`), removes its
//!   item at once, writes the timeline and the view again, and the paused steps go on: the run works them again from
//!   their handovers (`resume_why`). A decline leaves the plan as it is and the steps go on the same way.
//!
//! No counters anywhere: the owner may talk, be asked again or change the change as often as he likes.

use super::blockers::{Inbox, Reader};
use super::checks;
use super::db::{self, Decision, NewStep, Res, Status, Step};
use crate::inbox::{CHANGE_KEY_PREFIX, InboxItem, NewItem};
use crate::plan::turn::Controls;
use crate::store::{Db, now};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The check kinds a proposed check may have (the runnable ones, `checks.rs`).
pub const CHECK_KINDS: &[&str] = &["command", "tests", "file", "url", "page", "db"];
/// The brief's parts a change may edit.
pub const BRIEF_PARTS: &[&str] = &["goal", "design", "constraints", "not_doing", "done_when"];

/// A change was proposed (it waits for the owner's confirm).
pub const PROPOSED_EVENT: &str = "plan_change_proposed";
/// The owner confirmed it and it was applied.
pub const APPLIED_EVENT: &str = "plan_change_applied";
/// The owner said no: the plan stays as it is.
pub const DECLINED_EVENT: &str = "plan_change_declined";
/// A newer change asked in the same conversation took its place, or a retro's lesson is no longer needed.
pub const SUPERSEDED_EVENT: &str = "plan_change_superseded";
/// Which steps a proposed change pauses (and that every other step goes on).
pub const PAUSED_EVENT: &str = "plan_change_paused";
/// The step at work was told to stop at a safe point.
pub const HOLD_ASKED_EVENT: &str = "step_hold_asked";
/// A step waits for a plan change: stopped at its safe point with its handover, or skipped by the run.
pub const HELD_EVENT: &str = "step_held";
/// The change was decided and the steps it paused go on.
pub const RESUMED_EVENT: &str = "plan_change_resumed";
/// The change's Inbox item was made.
pub const ASKED_EVENT: &str = "plan_change_asked";
/// The owner's words in the plan's chat.
pub const OWNER_EVENT: &str = "plan_chat_owner";
/// The plan chat's side: the card, the plan agent's answer, a plainer question, what was applied.
pub const ANSWER_EVENT: &str = "plan_chat_answered";
/// How the plan agent read the owner's words.
pub const READ_EVENT: &str = "plan_chat_read";
/// A rule the owner said for the whole plan, saved as the owner's fact (PLAN-JUDGE-CHAT step 1).
pub const RULE_EVENT: &str = "plan_rule_saved";
/// What the reply to a saved rule starts with.
pub const SAVED_LEAD: &str = "Saved for this plan: ";
/// A check change card settled by the owner's earlier yes for every card with the same fault (PLAN-JUDGE-CHAT step 3).
pub const SETTLED_EVENT: &str = "plan_change_settled";
/// What the owner's fact for a yes for all like this starts with (the fault follows, then the owner's words).
pub const SAME_FAULT_LEAD: &str = "Yes for every check change with the fault: ";
const SAME_FAULT_SAID: &str = " (the owner said: \"";
/// The reader's role when a new check change card may carry a fault the owner already said yes for all to.
pub const SAME_FAULT_SYSTEM: &str = "You compare the fault of a proposed check change with the faults the owner already \
said yes to for every check change like it, by meaning, in any language. The same fault is the same cause of a wrong \
check (\"the db check runs on the live database\" and \"the check queries production data\" are the same; a different \
cause is not), whatever step or check it is on. Answer with JSON only: {\"same\": <the number of the saved fault that \
is the same, or 0 when none is>}. Never guess: when unsure, 0.";
/// The words the message to a step at work starts with (tests find it by them).
pub const HOLD_MARK: &str = "(Jagnar: the owner is changing the plan";

/// The plan agent's role (tests find its question by these words).
pub const PLANNER_SYSTEM: &str = "You are the plan agent. You read what the owner says about a plan, by its meaning, in \
any language. Answer with JSON only: {\"meaning\": \"change\" | \"rule\" | \"confirm\" | \"decline\" | \"talk\" | \"unclear\", \
\"rule\": \"<for rule: the rule as one clear line, in the owner's sense>\", \"all\": <for confirm of a check change card \
with a fault: true only when the yes is clearly meant for every card like it (\"yes for all like this\", in any words or \
language)>, \"same\": [<for all: the numbers of the other open check change cards listed whose fault is the same as \
the waiting card's, by meaning>], \"edits\": [<the exact edits, for change>], \"why\": \"<why, in the owner's words, for change>\", \"answer\": \"<for \
talk: your answer in plain words>\", \"plainer\": \"<when unclear: one plainer question, in the owner's language>\"}. \
\"change\" means the owner clearly asks to change the plan (with a card waiting: to change that change; give the whole \
change again as it should be). \"rule\" means the owner states a standing fact or rule for this plan that every step \
must follow from now on (\"aloelo.dev is localhost\", \"never touch the live database\") and asks no step to be added, \
changed or dropped: it is saved for the whole plan at once, with no card. With rule, \"edits\" holds only change_step edits with add_checks / remove_checks for the plan checks the rule makes wrong (a check looking for report.txt when the rule moves reports to out/), applied with the rule; none when no check goes against it. \"confirm\" means a plan change card is waiting and the reply clearly agrees to it; \
\"decline\" that it clearly says no to it. \"talk\" is a question or a remark that asks no change: answer it, saying \
what would change, why, and what it means for done steps, the brief and later steps. Use only step numbers the plan \
has. Never guess: when the reply does not clearly say one of these, meaning is \"unclear\".";

/// How the plan agent writes edits (part of its question).
const EDITS_HELP: &str = "Edits, each an object with \"op\":
- {\"op\": \"add_step\", \"title\": \"...\", \"goal\": \"...\", \"requirements\": [\"...\"], \"needs\": [\"<step number>\"], \"after\": \"<step number, or empty for the end>\", \"model\": \"<the model id it runs on: the one the owner names, or the id the other steps show when the owner means the same as theirs; else empty>\", \"checks\": [{\"kind\": \"command|tests|file|url|page|db\", \"spec\": {\"command\" | \"path\" (+ \"contains\") | \"url\" | \"query\": \"...\"}}]}
- {\"op\": \"change_step\", \"step\": \"<number>\", \"title\"?: \"...\", \"goal\"?: \"...\", \"requirements\"?: [\"...\"], \"needs\"?: [\"...\"], \"add_checks\": [<checks as above>], \"remove_checks\": [<check ids>]}
- {\"op\": \"split_step\", \"step\": \"<number>\", \"sub_steps\": [{\"title\": \"...\", \"goal\": \"...\", \"requirements\": [], \"needs\": [], \"checks\": [<at least one>]}]}
- {\"op\": \"drop_step\", \"step\": \"<number>\"}
- {\"op\": \"brief\", \"part\": \"goal|design|constraints|not_doing|done_when\", \"add\": \"<the new line>\", \"remove\": \"<the line it replaces or removes, exactly as the brief has it>\", \"why\": \"...\", \"steps\": [\"<numbers of the steps the line bears on>\"]}
- {\"op\": \"forget\", \"id\": <the number in brackets of a remembered decision>, \"words\": \"<the owner's words>\"} (only when the owner clearly asks to take that decision back)";

const ITEM_TEXT: usize = 8000;
const CHAT_TEXT: usize = 6000;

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
            return Some(format!(
                "a check's kind is one of {} (not \"{}\")",
                CHECK_KINDS.join(", "),
                self.kind
            ));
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
            "file" if !s("contains").is_empty() => {
                format!("{} contains \"{}\"", s("path"), s("contains"))
            }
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

/// Model-written numbers: an id may come as text ("247") and a step number as a plain number (3); both are read
/// (quranapp 2026-12-28: a whole "change all plan" failed on one quoted id).
mod lenient {
    use serde::{Deserialize, Deserializer, de::Error};
    use serde_json::Value;

    fn id_of(v: &Value) -> Option<i64> {
        match v {
            Value::Number(n) => n.as_i64(),
            Value::String(t) => t.trim().parse().ok(),
            _ => None,
        }
    }

    fn text_of(v: &Value) -> Option<String> {
        match v {
            Value::String(t) => Some(t.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    pub fn id<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        let v = Value::deserialize(d)?;
        id_of(&v).ok_or_else(|| D::Error::custom(format!("not a number: {v}")))
    }

    pub fn ids<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<i64>, D::Error> {
        let v = Vec::<Value>::deserialize(d)?;
        v.iter()
            .map(|x| id_of(x).ok_or_else(|| D::Error::custom(format!("not a number: {x}"))))
            .collect()
    }

    pub fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        let v = Value::deserialize(d)?;
        text_of(&v).ok_or_else(|| D::Error::custom(format!("not a step number: {v}")))
    }

    pub fn texts<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
        let v = Vec::<Value>::deserialize(d)?;
        v.iter()
            .map(|x| text_of(x).ok_or_else(|| D::Error::custom(format!("not a step number: {x}"))))
            .collect()
    }

    pub fn some_texts<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
        match Option::<Vec<Value>>::deserialize(d)? {
            None => Ok(None),
            Some(v) => v
                .iter()
                .map(|x| {
                    text_of(x).ok_or_else(|| D::Error::custom(format!("not a step number: {x}")))
                })
                .collect::<Result<_, _>>()
                .map(Some),
        }
    }
}

/// One edit of a change asked in chat. Steps are named by their numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    /// A new step, after the one named (else at the end). Its number is given by the runner: the next whole number.
    AddStep {
        #[serde(default, deserialize_with = "lenient::text")]
        number: String,
        title: String,
        #[serde(default)]
        goal: String,
        #[serde(default)]
        requirements: Vec<String>,
        #[serde(default, deserialize_with = "lenient::texts")]
        needs: Vec<String>,
        #[serde(default, deserialize_with = "lenient::text")]
        after: String,
        #[serde(default)]
        checks: Vec<NewCheck>,
        /// The model the step runs on (empty: the plan's default), as the plan's own steps name theirs.
        #[serde(default, deserialize_with = "lenient::text")]
        model: String,
    },
    /// A step's contract changes: only the parts given.
    ChangeStep {
        #[serde(deserialize_with = "lenient::text")]
        step: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        goal: Option<String>,
        #[serde(default)]
        requirements: Option<Vec<String>>,
        #[serde(default, deserialize_with = "lenient::some_texts")]
        needs: Option<Vec<String>>,
        #[serde(default)]
        add_checks: Vec<NewCheck>,
        #[serde(default, deserialize_with = "lenient::ids")]
        remove_checks: Vec<i64>,
    },
    /// The step becomes a parent with these sub-steps (numbered by the runner); it is done when they are.
    SplitStep {
        #[serde(deserialize_with = "lenient::text")]
        step: String,
        sub_steps: Vec<SubStep>,
    },
    /// The step (and its sub-steps) leave the plan.
    DropStep {
        #[serde(deserialize_with = "lenient::text")]
        step: String,
    },
    /// A remembered owner decision (a grant or a "no", `v2_grants`) is taken back: it holds no longer, anywhere.
    Forget {
        #[serde(deserialize_with = "lenient::id")]
        id: i64,
        #[serde(default)]
        words: String,
    },
    /// A brief line added, replaced or removed (the goal replaced). `steps`: the steps the line bears on (paused).
    Brief {
        part: String,
        #[serde(default)]
        add: String,
        #[serde(default)]
        remove: String,
        #[serde(default)]
        why: String,
        #[serde(default, deserialize_with = "lenient::texts")]
        steps: Vec<String>,
    },
}

/// The exact change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// The step becomes a parent with these sub-steps; it is done when they are.
    Split { sub_steps: Vec<SubStep> },
    /// The step's check is wrong: replaced by another, or removed.
    Check {
        #[serde(deserialize_with = "lenient::id")]
        check_id: i64,
        why: String,
        replace: Option<NewCheck>,
        /// The fault in short, in the proposer's words ("check runs on the live database"): one owner yes for all like
        /// this covers every card with the same fault, read by meaning (PLAN-JUDGE-CHAT step 3). Empty on old cards.
        #[serde(default)]
        fault: String,
    },
    /// The owner's change asked in chat: its edits, applied together.
    Edits { edits: Vec<Edit> },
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
    /// proposed / applied / declined / superseded
    pub status: String,
}

const COLS: &str = "id, plan_id, step_id, run_id, proposed_by, why, card, body, status";

fn row(r: &Row) -> Res<PlanChange> {
    let body: String = r.get(7)?;
    let change = serde_json::from_str(&body).unwrap_or(Change::Split {
        sub_steps: Vec::new(),
    });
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
    let taken: Vec<String> = db::steps(db, step.plan_id)?
        .into_iter()
        .map(|s| s.number)
        .collect();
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

/// The next whole step number: one past the highest the plan has (archived steps count).
pub fn next_whole(db: &Db, plan_id: i64) -> Res<i64> {
    let high = db::steps(db, plan_id)?
        .iter()
        .filter_map(|s| {
            s.number
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<i64>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    Ok(high + 1)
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
                let goal = if s.goal.is_empty() {
                    String::new()
                } else {
                    format!(": {}", s.goal)
                };
                lines.push(format!(
                    "- {} {}{goal} (done when {})",
                    s.number,
                    s.title,
                    checks.join(" and ")
                ));
            }
            lines.join("\n")
        }
        Change::Check {
            check_id,
            why,
            replace,
            fault,
        } => {
            let old = db::checks(db, step.plan_id, Some(step.id))?
                .into_iter()
                .find(|c| c.id == *check_id)
                .map(|c| super::view::check_words(&c))
                .unwrap_or_else(|| format!("check {check_id}"));
            let line = match replace {
                Some(n) => format!(
                    "Step {}: replace the check \"{old}\" with \"{}\", because {why}",
                    step.number,
                    n.words()
                ),
                None => format!(
                    "Step {}: remove the check \"{old}\", because {why}",
                    step.number
                ),
            };
            if fault.trim().is_empty() {
                line
            } else {
                format!("{line}\nFault: {}", fault.trim())
            }
        }
        Change::Edits { edits } => edits_card(db, step.plan_id, edits)?,
    })
}

fn part_words(part: &str) -> &'static str {
    match part {
        "goal" => "the brief's goal",
        "design" => "the brief's Design",
        "constraints" => "the brief's Constraints",
        "not_doing" => "the brief's Not doing",
        _ => "the brief's Done when",
    }
}

fn step_named(all: &[Step], number: &str) -> Option<Step> {
    all.iter().find(|s| s.number == number).cloned()
}

/// The edits in plain words, one line each.
pub fn edits_card(db: &Db, plan_id: i64, edits: &[Edit]) -> Res<String> {
    let all = db::steps(db, plan_id)?;
    let mut lines = Vec::new();
    let decisions = db::plan_project(db, plan_id)
        .and_then(|project| db::decisions_of_project(db, &project))
        .unwrap_or_default();
    for e in edits {
        lines.push(match e {
            Edit::Forget { id, .. } => match decisions.iter().find(|g| g.id == *id) {
                Some(g) => format!("Take back: {}; from now on it is asked again", g.reminder()),
                None => format!("Take back remembered decision {id}"),
            },
            Edit::AddStep {
                number,
                title,
                goal,
                needs,
                after,
                checks,
                ..
            } => {
                let place = if after.is_empty() {
                    " at the end".to_string()
                } else {
                    format!(" after step {after}")
                };
                let goal = if goal.is_empty() {
                    String::new()
                } else {
                    format!(": {goal}")
                };
                let needs = if needs.is_empty() {
                    String::new()
                } else {
                    format!(" (needs {})", needs.join(", "))
                };
                let checks: Vec<String> = checks.iter().map(NewCheck::words).collect();
                let done = if checks.is_empty() {
                    String::new()
                } else {
                    format!(" (done when {})", checks.join(" and "))
                };
                format!("Add step {number} {title}{place}{goal}{needs}{done}")
            }
            Edit::ChangeStep {
                step,
                title,
                goal,
                requirements,
                needs,
                add_checks,
                remove_checks,
            } => {
                let s = step_named(&all, step);
                let name = s
                    .as_ref()
                    .map_or(String::new(), |s| format!(" ({})", s.title));
                let mut parts = Vec::new();
                if let Some(t) = title {
                    parts.push(format!("title \"{t}\""));
                }
                if let Some(g) = goal {
                    parts.push(format!("goal \"{g}\""));
                }
                if let Some(r) = requirements {
                    let items: Vec<String> = r
                        .iter()
                        .enumerate()
                        .map(|(i, x)| format!("{}. {x}", i + 1))
                        .collect();
                    parts.push(format!("requirements {}", items.join(" ")));
                }
                if let Some(n) = needs {
                    parts.push(if n.is_empty() {
                        "needs no other step".into()
                    } else {
                        format!("needs {}", n.join(", "))
                    });
                }
                for id in remove_checks {
                    let old = match &s {
                        Some(s) => db::checks(db, plan_id, Some(s.id))?
                            .into_iter()
                            .find(|c| c.id == *id)
                            .map(|c| super::view::check_words(&c)),
                        None => None,
                    };
                    parts.push(format!(
                        "remove the check \"{}\"",
                        old.unwrap_or_else(|| format!("check {id}"))
                    ));
                }
                for c in add_checks {
                    parts.push(format!("add the check \"{}\"", c.words()));
                }
                format!("Change step {step}{name}: {}", parts.join("; "))
            }
            Edit::SplitStep { step, sub_steps } => match step_named(&all, step) {
                Some(s) => card(
                    db,
                    &s,
                    &Change::Split {
                        sub_steps: sub_steps.clone(),
                    },
                )?,
                None => format!("Split step {step}"),
            },
            Edit::DropStep { step } => {
                let s = step_named(&all, step);
                let name = s
                    .as_ref()
                    .map_or(String::new(), |s| format!(" ({})", s.title));
                let subs: Vec<String> = match &s {
                    Some(s) => family(&all, s.id)
                        .into_iter()
                        .filter(|id| *id != s.id)
                        .filter_map(|id| all.iter().find(|x| x.id == id))
                        .map(|x| x.number.clone())
                        .collect(),
                    None => Vec::new(),
                };
                let subs = if subs.is_empty() {
                    String::new()
                } else {
                    format!(" and its sub-steps {}", subs.join(", "))
                };
                format!("Drop step {step}{name}{subs} from the plan")
            }
            Edit::Brief {
                part,
                add,
                remove,
                why,
                ..
            } => {
                let why = if why.is_empty() {
                    String::new()
                } else {
                    format!(" (why: {why})")
                };
                let p = part_words(part);
                if part == "goal" {
                    format!("{p} becomes \"{add}\"{why}", p = capital(p))
                } else if !add.is_empty() && !remove.is_empty() {
                    format!("In {p}: \"{remove}\" becomes \"{add}\"{why}")
                } else if !add.is_empty() {
                    format!("Add to {p}: \"{add}\"{why}")
                } else {
                    format!("Remove from {p}: \"{remove}\"{why}")
                }
            }
        });
    }
    Ok(lines.join("\n"))
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// A step and every sub-step under it.
fn family(all: &[Step], id: i64) -> Vec<i64> {
    let mut out = vec![id];
    let mut i = 0;
    while i < out.len() {
        let p = out[i];
        out.extend(all.iter().filter(|s| s.parent_id == Some(p)).map(|s| s.id));
        i += 1;
    }
    out
}

fn same_line(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn brief_list<'a>(brief: &'a db::Brief, part: &str) -> Vec<&'a str> {
    match part {
        "design" => brief.design.iter().map(|d| d.text.as_str()).collect(),
        "constraints" => brief.constraints.iter().map(String::as_str).collect(),
        "not_doing" => brief.not_doing.iter().map(String::as_str).collect(),
        "done_when" => brief.done_when.iter().map(String::as_str).collect(),
        _ => Vec::new(),
    }
}

/// What is wrong with the edits (one line each, joined), or None when they can be applied as they are.
pub fn problems(db: &Db, plan_id: i64, edits: &[Edit]) -> Res<Option<String>> {
    let all = db::steps(db, plan_id)?;
    let brief = db::plan_get(db, plan_id)?.brief;
    let mut out: Vec<String> = Vec::new();
    if edits.is_empty() {
        out.push("it names no edit".into());
    }
    let known = |n: &str, out: &mut Vec<String>| -> Option<Step> {
        match step_named(&all, n) {
            Some(s) if s.archived => {
                out.push(format!("step {n} is archived and cannot change"));
                None
            }
            Some(s) => Some(s),
            None => {
                out.push(format!("the plan has no step {n}"));
                None
            }
        }
    };
    let checks_ok = |cs: &[NewCheck], out: &mut Vec<String>| {
        for c in cs {
            if let Some(p) = c.problem() {
                out.push(p);
            }
        }
    };
    let decisions = db::plan_project(db, plan_id)
        .and_then(|project| db::decisions_of_project(db, &project))
        .unwrap_or_default();
    for e in edits {
        match e {
            Edit::Forget { id, .. } => {
                if !decisions.iter().any(|g| g.id == *id) {
                    out.push(format!(
                        "this project has no remembered decision {id} in force"
                    ));
                }
            }
            Edit::AddStep {
                title,
                needs,
                after,
                checks,
                ..
            } => {
                if title.trim().is_empty() {
                    out.push("a new step needs a title".into());
                }
                if !after.is_empty() {
                    known(after, &mut out);
                }
                for n in needs {
                    known(n, &mut out);
                }
                checks_ok(checks, &mut out);
            }
            Edit::ChangeStep {
                step,
                title,
                goal,
                requirements,
                needs,
                add_checks,
                remove_checks,
            } => {
                let s = known(step, &mut out);
                if title.is_none()
                    && goal.is_none()
                    && requirements.is_none()
                    && needs.is_none()
                    && add_checks.is_empty()
                    && remove_checks.is_empty()
                {
                    out.push(format!("the change to step {step} changes nothing"));
                }
                if title.as_deref().is_some_and(|t| t.trim().is_empty()) {
                    out.push(format!("step {step}'s title cannot be empty"));
                }
                for n in needs.iter().flatten() {
                    if n == step {
                        out.push(format!("step {step} cannot need itself"));
                    } else {
                        known(n, &mut out);
                    }
                }
                if let Some(s) = &s {
                    let owned: Vec<i64> = db::checks(db, plan_id, Some(s.id))?
                        .iter()
                        .map(|c| c.id)
                        .collect();
                    for id in remove_checks.iter().filter(|id| !owned.contains(id)) {
                        out.push(format!("step {step} has no check {id}"));
                    }
                }
                checks_ok(add_checks, &mut out);
            }
            Edit::SplitStep { step, sub_steps } => {
                known(step, &mut out);
                if sub_steps.is_empty() {
                    out.push(format!("a split of step {step} names its sub-steps"));
                }
                for s in sub_steps {
                    if s.title.trim().is_empty() {
                        out.push(format!("each sub-step of step {step} needs a title"));
                    }
                    if s.checks.is_empty() {
                        out.push(format!("each sub-step of step {step} needs at least one check (\"{}\" has none)", s.title));
                    }
                    checks_ok(&s.checks, &mut out);
                }
            }
            Edit::DropStep { step } => {
                if let Some(s) = known(step, &mut out)
                    && s.status == Status::Dropped
                {
                    out.push(format!("step {step} is dropped already"));
                }
            }
            Edit::Brief {
                part,
                add,
                remove,
                steps,
                ..
            } => {
                if !BRIEF_PARTS.contains(&part.as_str()) {
                    out.push(format!(
                        "a brief edit's part is one of {} (not \"{part}\")",
                        BRIEF_PARTS.join(", ")
                    ));
                    continue;
                }
                if part == "goal" && add.trim().is_empty() {
                    out.push("a new goal needs its words".into());
                }
                if add.trim().is_empty() && remove.trim().is_empty() {
                    out.push(format!(
                        "the edit of {} adds and removes nothing",
                        part_words(part)
                    ));
                }
                if part != "goal"
                    && !remove.trim().is_empty()
                    && !brief_list(&brief, part)
                        .iter()
                        .any(|l| same_line(l, remove))
                {
                    out.push(format!("{} has no line \"{remove}\"", part_words(part)));
                }
                for n in steps {
                    known(n, &mut out);
                }
            }
        }
    }
    out.dedup();
    Ok(if out.is_empty() {
        None
    } else {
        Some(out.join("; "))
    })
}

/// Gives the numbers the runner hands out: the next whole numbers for new steps, the next letters for sub-steps.
fn number_edits(db: &Db, plan_id: i64, edits: &mut [Edit]) -> Res<()> {
    let mut next = next_whole(db, plan_id)?;
    let all = db::steps(db, plan_id)?;
    for e in edits.iter_mut() {
        match e {
            Edit::AddStep { number, .. } => {
                *number = next.to_string();
                next += 1;
            }
            Edit::SplitStep { step, sub_steps } => {
                if let Some(s) = step_named(&all, step) {
                    let numbers = sub_numbers(db, &s, sub_steps.len())?;
                    for (sub, n) in sub_steps.iter_mut().zip(numbers) {
                        sub.number = n;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The steps a change touches (each with its sub-steps): the ones it changes, splits or drops, its step for the
/// doctor's changes, and the steps a brief edit names. A step it adds touches nothing that runs.
pub fn touches(db: &Db, c: &PlanChange) -> Res<Vec<i64>> {
    let all = db::steps(db, c.plan_id)?;
    let mut out: Vec<i64> = Vec::new();
    let mut add = |ids: Vec<i64>| {
        for id in ids {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    };
    match &c.change {
        Change::Split { .. } | Change::Check { .. } => {
            if let Some(id) = c.step_id {
                add(family(&all, id));
            }
        }
        Change::Edits { edits } => {
            for e in edits {
                match e {
                    Edit::ChangeStep { step, .. }
                    | Edit::SplitStep { step, .. }
                    | Edit::DropStep { step } => {
                        if let Some(s) = step_named(&all, step) {
                            add(family(&all, s.id));
                        }
                    }
                    Edit::Brief { steps, .. } => {
                        for n in steps {
                            if let Some(s) = step_named(&all, n) {
                                add(family(&all, s.id));
                            }
                        }
                    }
                    Edit::AddStep { .. } | Edit::Forget { .. } => {}
                }
            }
        }
    }
    Ok(out)
}

/// The steps a change adds (number, title): until it is decided they are in no row of the plan, so a run that ends
/// with it waiting names them.
pub fn added(c: &PlanChange) -> Vec<(String, String)> {
    match &c.change {
        Change::Edits { edits } => edits
            .iter()
            .filter_map(|e| match e {
                Edit::AddStep { number, title, .. } => Some((number.clone(), title.clone())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn insert(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    run_id: Option<&str>,
    by: &str,
    why: &str,
    card: &str,
    change: &Change,
) -> Res<PlanChange> {
    let body = serde_json::to_string(change).unwrap_or_else(|_| "{}".into());
    let c = db.conn();
    c.execute(
        "INSERT INTO v2_changes (plan_id, step_id, run_id, proposed_by, why, card, body, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'proposed', ?8)",
        params![plan_id, step_id, run_id, by, why, card, body, now()],
    )?;
    let id = c.last_insert_rowid();
    drop(c);
    let pc = get(db, id)?;
    let touched = touches(db, &pc)?;
    db::timeline_add(
        db,
        plan_id,
        run_id,
        step_id,
        by,
        PROPOSED_EVENT,
        &format!(
            "plan change {id}: {}; it waits for the owner's confirm",
            card.replace('\n', "; ")
        ),
        &json!({"change_id": id, "card": card, "touches": touched}),
    )?;
    Ok(pc)
}

/// Proposes a change to a step. Nothing in the plan changes: the row waits for the owner's confirm. Sub-steps get
/// their numbers here, so the card shows them.
pub fn propose(
    db: &Db,
    step: &Step,
    run_id: Option<&str>,
    by: &str,
    why: &str,
    mut change: Change,
) -> Res<PlanChange> {
    if let Change::Split { sub_steps } = &mut change {
        let numbers = sub_numbers(db, step, sub_steps.len())?;
        for (s, n) in sub_steps.iter_mut().zip(numbers) {
            s.number = n;
        }
    }
    if let Change::Edits { edits } = &mut change {
        number_edits(db, step.plan_id, edits)?;
    }
    let card = card(db, step, &change)?;
    insert(
        db,
        step.plan_id,
        Some(step.id),
        run_id,
        by,
        why,
        &card,
        &change,
    )
}

/// Proposes the owner's edits (check them with `problems` first). The numbers the runner gives are on the card.
pub fn propose_edits(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    by: &str,
    why: &str,
    mut edits: Vec<Edit>,
) -> Res<PlanChange> {
    number_edits(db, plan_id, &mut edits)?;
    let card = edits_card(db, plan_id, &edits)?;
    let all = db::steps(db, plan_id)?;
    let first = edits.iter().find_map(|e| match e {
        Edit::ChangeStep { step, .. } | Edit::SplitStep { step, .. } | Edit::DropStep { step } => {
            step_named(&all, step).map(|s| s.id)
        }
        _ => None,
    });
    insert(
        db,
        plan_id,
        first,
        run_id,
        by,
        why,
        &card,
        &Change::Edits { edits },
    )
}

pub fn get(db: &Db, id: i64) -> Res<PlanChange> {
    db.conn().query_row(
        &format!("SELECT {COLS} FROM v2_changes WHERE id = ?1"),
        [id],
        row,
    )
}

/// Every change of the plan, oldest first.
pub fn all(db: &Db, plan_id: i64) -> Res<Vec<PlanChange>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {COLS} FROM v2_changes WHERE plan_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map([plan_id], row)?;
    rows.collect()
}

/// The changes that wait for the owner's confirm.
pub fn pending(db: &Db, plan_id: i64) -> Res<Vec<PlanChange>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {COLS} FROM v2_changes WHERE plan_id = ?1 AND status = 'proposed' ORDER BY id"
    ))?;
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

/// Whether the change is a lesson of a run's retro (`retro.rs`): it waits for the owner's confirm like any other
/// change, but holds no step (the step runs on its brief as it is), and it closes by itself once no step of the plan
/// is left to run (`close_stale_lessons`).
pub fn is_lesson(c: &PlanChange) -> bool {
    c.proposed_by == super::retro::PROPOSED_BY
}

/// The waiting change that holds a step (it touches it), if any: the run does not work the step until it is decided.
/// A retro's lesson holds no step (`is_lesson`).
pub fn holding(db: &Db, step: &Step) -> Res<Option<PlanChange>> {
    for c in pending(db, step.plan_id)? {
        if !is_lesson(&c) && touches(db, &c)?.contains(&step.id) {
            return Ok(Some(c));
        }
    }
    Ok(None)
}

fn close(db: &Db, id: i64, status: &str) -> Res<()> {
    db.conn().execute(
        "UPDATE v2_changes SET status = ?2, decided_at = ?3 WHERE id = ?1",
        params![id, status, now()],
    )?;
    Ok(())
}

fn as_new(s: &Step) -> NewStep {
    NewStep {
        number: s.number.clone(),
        title: s.title.clone(),
        section: s.section.clone(),
        note: s.note.clone(),
        status: Some(s.status),
        goal: s.goal.clone(),
        requirements: s.requirements.clone(),
        design: s.design.clone(),
        details: s.details.clone(),
        model: s.model.clone(),
        needs: s.needs.clone(),
        parent_id: s.parent_id,
        done_note: s.done_note.clone(),
        archived: s.archived,
    }
}

/// Adds the sub-steps under the step with their checks.
fn split(db: &Db, step: &Step, sub_steps: &[SubStep], done: &mut Vec<String>) -> Res<()> {
    let taken: Vec<String> = db::steps(db, step.plan_id)?
        .into_iter()
        .map(|s| s.number)
        .collect();
    let mut fresh = sub_numbers(db, step, sub_steps.len())?.into_iter();
    for s in sub_steps {
        // A number taken since the proposal (another change) gets the next free one.
        let number = if s.number.is_empty() || taken.contains(&s.number) {
            fresh.next().unwrap_or_default()
        } else {
            s.number.clone()
        };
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
    Ok(())
}

fn reopen_done(db: &Db, step: &Step, done: &mut Vec<String>) -> Res<()> {
    if step.status == Status::Done {
        db::step_set_status(db, step.id, Status::Open)?;
        done.push(format!("step {} reopened", step.number));
    }
    Ok(())
}

/// One edit of the owner's change, applied.
pub(crate) fn apply_edit(db: &Db, plan_id: i64, e: &Edit, done: &mut Vec<String>) -> Res<()> {
    let found = |n: &str| db::step_by_number(db, plan_id, n);
    match e {
        Edit::Forget { id, words } => {
            let project = db::plan_project(db, plan_id)?;
            let words = if words.trim().is_empty() {
                "taken back in the plan chat"
            } else {
                words.trim()
            };
            if let Some(g) =
                super::blockers::take_back(db, &project, plan_id, None, None, *id, words)?
            {
                done.push(format!("taken back: {}", g.reminder()));
            }
        }
        Edit::AddStep {
            number,
            title,
            goal,
            requirements,
            needs,
            after,
            checks,
            model,
        } => {
            let taken: Vec<String> = db::steps(db, plan_id)?
                .into_iter()
                .map(|s| s.number)
                .collect();
            let number = if number.is_empty() || taken.contains(number) {
                next_whole(db, plan_id)?.to_string()
            } else {
                number.clone()
            };
            let after = if after.is_empty() {
                None
            } else {
                found(after)?
            };
            let section = match &after {
                Some(a) => a.section.clone(),
                None => db::steps(db, plan_id)?
                    .last()
                    .map(|s| s.section.clone())
                    .unwrap_or_default(),
            };
            let new = NewStep {
                number,
                title: title.clone(),
                section,
                goal: goal.clone(),
                requirements: requirements.clone(),
                needs: needs.clone(),
                model: model.trim().to_string(),
                ..Default::default()
            };
            let s = match &after {
                Some(a) => db::step_add_after(db, plan_id, a.id, &new)?,
                None => db::step_add(db, plan_id, &new)?,
            };
            for c in checks {
                db::check_add(db, plan_id, Some(s.id), &c.kind, &c.spec)?;
            }
            done.push(format!("added step {} {}", s.number, s.title));
        }
        Edit::ChangeStep {
            step,
            title,
            goal,
            requirements,
            needs,
            add_checks,
            remove_checks,
        } => {
            let Some(s) = found(step)? else {
                done.push(format!("step {step} is no longer in the plan: not changed"));
                return Ok(());
            };
            let mut n = as_new(&s);
            let mut what = Vec::new();
            if let Some(t) = title {
                n.title = t.clone();
                what.push(format!("title \"{t}\""));
            }
            if let Some(g) = goal {
                n.goal = g.clone();
                what.push(format!("goal \"{g}\""));
            }
            if let Some(r) = requirements {
                n.requirements = r.clone();
                what.push(format!("{} requirements", r.len()));
            }
            if let Some(x) = needs {
                n.needs = x.clone();
                what.push(if x.is_empty() {
                    "needs no other step".into()
                } else {
                    format!("needs {}", x.join(", "))
                });
            }
            db::step_update(db, s.id, &n)?;
            let owned: Vec<i64> = db::checks(db, plan_id, Some(s.id))?
                .iter()
                .map(|c| c.id)
                .collect();
            for id in remove_checks.iter().filter(|id| owned.contains(id)) {
                db::check_remove(db, *id)?;
                what.push(format!("removed check {id}"));
            }
            for c in add_checks {
                let added = db::check_add(db, plan_id, Some(s.id), &c.kind, &c.spec)?;
                what.push(format!("added check {} ({})", added.id, c.words()));
            }
            done.push(format!("step {} changed: {}", s.number, what.join(", ")));
            reopen_done(db, &s, done)?;
        }
        Edit::SplitStep { step, sub_steps } => {
            let Some(s) = found(step)? else {
                done.push(format!("step {step} is no longer in the plan: not split"));
                return Ok(());
            };
            split(db, &s, sub_steps, done)?;
            reopen_done(db, &s, done)?;
        }
        Edit::DropStep { step } => {
            let Some(s) = found(step)? else {
                return Ok(());
            };
            let all = db::steps(db, plan_id)?;
            for id in family(&all, s.id) {
                let x = db::step_get(db, id)?;
                if x.status != Status::Dropped && !x.archived {
                    db::step_set_status(db, id, Status::Dropped)?;
                    done.push(format!("step {} dropped", x.number));
                }
            }
        }
        Edit::Brief {
            part,
            add,
            remove,
            why,
            ..
        } => {
            let mut brief = db::plan_get(db, plan_id)?.brief;
            let (add, remove) = (add.trim(), remove.trim());
            if part == "goal" {
                brief.goal = add.to_string();
                done.push(format!("brief, goal: {add}"));
            } else {
                if !remove.is_empty() {
                    match part.as_str() {
                        "design" => brief.design.retain(|d| !same_line(&d.text, remove)),
                        "constraints" => brief.constraints.retain(|c| !same_line(c, remove)),
                        "not_doing" => brief.not_doing.retain(|c| !same_line(c, remove)),
                        _ => brief.done_when.retain(|c| !same_line(c, remove)),
                    }
                    done.push(format!(
                        "brief, {}, removed: {remove}",
                        part.replace('_', " ")
                    ));
                }
                if !add.is_empty() {
                    match part.as_str() {
                        "design" => brief.design.push(Decision {
                            text: add.to_string(),
                            why: if why.is_empty() {
                                "the owner's plan change".into()
                            } else {
                                why.clone()
                            },
                        }),
                        "constraints" => brief.constraints.push(add.to_string()),
                        "not_doing" => brief.not_doing.push(add.to_string()),
                        _ => brief.done_when.push(add.to_string()),
                    }
                    done.push(format!("brief, {}: {add}", part.replace('_', " ")));
                }
            }
            db::plan_set_brief(db, plan_id, &brief)?;
        }
    }
    Ok(())
}

/// Applies a proposed change on the owner's confirm: the sub-steps are added under the step with their checks, the
/// check is replaced or removed, or the owner's edits are made; every step it touched that was held, set aside or at
/// work is open again (a changed or split step that was done too), so the run works it. Answers what changed, one line
/// each. The caller writes the plan's view again (`confirm` does).
pub fn apply(db: &Db, id: i64, run_id: Option<&str>) -> Res<Vec<String>> {
    let pc = get(db, id)?;
    if pc.status != "proposed" {
        return Ok(Vec::new());
    }
    let touched = touches(db, &pc)?;
    let mut done = Vec::new();
    match &pc.change {
        Change::Split { sub_steps } => {
            let Some(step_id) = pc.step_id else {
                close(db, id, "applied")?;
                return Ok(Vec::new());
            };
            split(db, &db::step_get(db, step_id)?, sub_steps, &mut done)?;
        }
        Change::Check {
            check_id, replace, ..
        } => {
            let Some(step_id) = pc.step_id else {
                close(db, id, "applied")?;
                return Ok(Vec::new());
            };
            let step = db::step_get(db, step_id)?;
            let owned = db::checks(db, step.plan_id, Some(step.id))?
                .iter()
                .any(|c| c.id == *check_id);
            if owned {
                db::check_remove(db, *check_id)?;
                done.push(format!("removed check {check_id}"));
            }
            if let Some(n) = replace {
                let c = db::check_add(db, step.plan_id, Some(step.id), &n.kind, &n.spec)?;
                done.push(format!("added check {} ({})", c.id, n.words()));
            }
        }
        Change::Edits { edits } => {
            for e in edits {
                apply_edit(db, pc.plan_id, e, &mut done)?;
            }
        }
    }
    for sid in &touched {
        let s = db::step_get(db, *sid)?;
        if matches!(s.status, Status::SetAside | Status::Working) {
            db::step_set_status(db, s.id, Status::Open)?;
            done.push(format!("step {} reopened", s.number));
        }
    }
    close(db, id, "applied")?;
    super::runjudge::plan_changed(
        db,
        pc.plan_id,
        run_id,
        &touched,
        &format!("the owner confirmed plan change {id}: {}", done.join("; ")),
    )?;
    db::timeline_add(
        db,
        pc.plan_id,
        run_id,
        pc.step_id,
        "owner",
        APPLIED_EVENT,
        &format!("plan change {id} confirmed: {}", done.join("; ")),
        &json!({"change_id": id, "done": done, "touches": touched}),
    )?;
    Ok(done)
}

/// The owner said no: the change is closed and the plan stays as it is.
pub fn decline(db: &Db, id: i64, run_id: Option<&str>) -> Res<()> {
    end_unapplied(
        db,
        id,
        run_id,
        "declined",
        DECLINED_EVENT,
        "owner",
        "declined: the plan stays as it is",
    )
}

fn end_unapplied(
    db: &Db,
    id: i64,
    run_id: Option<&str>,
    status: &str,
    event: &str,
    actor: &str,
    said: &str,
) -> Res<()> {
    let pc = get(db, id)?;
    if pc.status != "proposed" {
        return Ok(());
    }
    let touched = touches(db, &pc)?;
    close(db, id, status)?;
    db::timeline_add(
        db,
        pc.plan_id,
        run_id,
        pc.step_id,
        actor,
        event,
        &format!("plan change {id} {said}"),
        &json!({"change_id": id, "touches": touched}),
    )?;
    Ok(())
}

/// Closes a waiting change as superseded by the runner, with `said` (after "plan change N") on its timeline line.
pub fn supersede(db: &Db, id: i64, run_id: Option<&str>, said: &str) -> Res<()> {
    end_unapplied(
        db,
        id,
        run_id,
        "superseded",
        SUPERSEDED_EVENT,
        "runner",
        said,
    )
}

/// Closes the retro's waiting lessons that are no longer needed: no step of the plan is left to run (every step is
/// done, dropped or archived). A lesson is a brief line, and a brief line bears on every step still to run, not only
/// on the steps the retro saw it in, so a run stopped with steps waiting closes none. A lesson about the whole plan,
/// naming no step, stays. Each is closed as superseded with a timeline line, so its Inbox item goes at the next
/// `sync`. Answers the closed changes' ids.
pub fn close_stale_lessons(db: &Db, plan_id: i64, run_id: Option<&str>) -> Res<Vec<i64>> {
    let mut closed = Vec::new();
    let left_to_run = db::steps(db, plan_id)?.iter().any(|s| {
        !(matches!(s.status, Status::Done | Status::Dropped | Status::Skipped) || s.archived)
    });
    if left_to_run {
        return Ok(closed);
    }
    for c in pending(db, plan_id)?.iter().filter(|c| is_lesson(c)) {
        if !touches(db, c)?.is_empty() {
            end_unapplied(
                db,
                c.id,
                run_id,
                "superseded",
                SUPERSEDED_EVENT,
                "runner",
                "is no longer needed: every step of the plan is done",
            )?;
            closed.push(c.id);
        }
    }
    Ok(closed)
}

// --- pausing and resuming -----------------------------------------------------------------------------------------

/// What the step at work is told when a change touches it (sent into its running turn), and asked at the end of its
/// turn when it did not stop already.
pub fn hold_message(step: &Step, c: &PlanChange) -> String {
    format!(
        "{HOLD_MARK}, and plan change {} touches step {} ({}), the step you are working on. Stop at a safe point: \
         finish the edit you are making so no file is left half-written or broken, and start nothing new. Then write \
         the handover with handover_write (all eight parts; Next action is the very next thing to do), so the step can \
         go on from it once the owner has decided. Do not call step_ready. Then stop and answer \"Handed over\". If you \
         are not working on step {}, ignore this.)",
        c.id, step.number, step.title, step.number
    )
}

/// The step was told to stop for a change the owner then left as it was: it goes on in the same session.
pub fn go_on_message(step: &Step, c: &PlanChange) -> String {
    format!(
        "(Jagnar: plan change {} was left as it was; the plan did not change. Go on with step {} from where you \
         stopped, in this session.)",
        c.id, step.number
    )
}

fn steps_words(numbers: &[String]) -> String {
    match numbers.len() {
        0 => "no step".into(),
        1 => format!("step {}", numbers[0]),
        _ => format!("steps {}", numbers.join(", ")),
    }
}

/// Pauses what a proposed change touches: a step at work is told (through the run's controls) to stop at a safe point
/// and write its handover; the run skips the others until the change is decided (`holding`). Every other step goes on.
/// The timeline says which steps wait.
pub fn hold(
    db: &Db,
    controls: Option<&Controls>,
    c: &PlanChange,
    run_id: Option<&str>,
) -> Res<Vec<String>> {
    let touched = touches(db, c)?;
    let mut paused = Vec::new();
    for id in &touched {
        let s = db::step_get(db, *id)?;
        if matches!(s.status, Status::Done | Status::Dropped | Status::Skipped) || s.archived {
            continue;
        }
        if s.status == Status::Working {
            if let Some(ctl) = controls {
                ctl.tell_agent(&hold_message(&s, c));
            }
            db::timeline_add(
                db,
                c.plan_id,
                run_id,
                Some(s.id),
                "runner",
                HOLD_ASKED_EVENT,
                &format!(
                    "step {}: plan change {} touches it; its session stops at a safe point and writes its handover",
                    s.number, c.id
                ),
                &json!({"change_id": c.id, "told": controls.is_some()}),
            )?;
        }
        paused.push(s.number.clone());
    }
    let reason = if paused.is_empty() {
        format!("plan change {} pauses no step; every step goes on", c.id)
    } else {
        format!(
            "plan change {} pauses {} until you decide; every other step goes on",
            c.id,
            steps_words(&paused)
        )
    };
    db::timeline_add(
        db,
        c.plan_id,
        run_id,
        c.step_id,
        "runner",
        PAUSED_EVENT,
        &reason,
        &json!({"change_id": c.id, "paused": paused}),
    )?;
    Ok(paused)
}

/// The newest change event about a step since an event id (the step's start): the change as it is now. The runner
/// reads it at the end of each of the step's turns, its safe point.
pub fn touching(db: &Db, plan_id: i64, step_id: i64, since: i64) -> Res<Option<PlanChange>> {
    let newest = db::timeline(db, plan_id, since)?
        .into_iter()
        .rev()
        .find(|e| {
            [
                PROPOSED_EVENT,
                APPLIED_EVENT,
                DECLINED_EVENT,
                SUPERSEDED_EVENT,
            ]
            .contains(&e.event.as_str())
                && e.data["touches"]
                    .as_array()
                    .is_some_and(|t| t.iter().any(|x| x.as_i64() == Some(step_id)))
        });
    match newest.and_then(|e| e.data["change_id"].as_i64()) {
        Some(id) => get(db, id).map(Some),
        None => Ok(None),
    }
}

/// Whether the step was told to stop for a change since an event id.
pub fn told(db: &Db, plan_id: i64, step_id: i64, since: i64) -> Res<bool> {
    Ok(db::timeline(db, plan_id, since)?
        .iter()
        .any(|e| e.event == HOLD_ASKED_EVENT && e.step_id == Some(step_id)))
}

/// Why a step starts from its handover when it stopped for a plan change (its newest stop with a handover came after
/// every start but the one now beginning, which the runner writes just before it reads this): what came of the
/// change. None when it did not stop for one. A "waits for the change" line written while it was skipped does not
/// hide the stop.
pub fn resume_why(db: &Db, step: &Step) -> Res<Option<String>> {
    let mut starts = 0;
    let mut stop = None;
    for e in db::timeline(db, step.plan_id, 0)?
        .into_iter()
        .rev()
        .filter(|e| e.step_id == Some(step.id))
    {
        if e.event == "step_started" {
            starts += 1;
            if starts > 1 {
                break;
            }
        } else if e.event == HELD_EVENT && e.data["handover"].as_bool() == Some(true) {
            stop = Some(e);
            break;
        }
    }
    let Some(e) = stop else {
        return Ok(None);
    };
    let Some(id) = e.data["change_id"].as_i64() else {
        return Ok(None);
    };
    let c = get(db, id)?;
    Ok(Some(match c.status.as_str() {
        "applied" => {
            let done = db::timeline(db, step.plan_id, e.id)?
                .into_iter()
                .find(|x| x.event == APPLIED_EVENT && x.data["change_id"].as_i64() == Some(id))
                .and_then(|x| {
                    x.data["done"].as_array().map(|d| {
                        d.iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                })
                .unwrap_or_else(|| c.card.replace('\n', "; "));
            format!(
                "it stopped at a safe point for plan change {id}, which the owner confirmed: {done}. The step's contract \
                 below is the changed one"
            )
        }
        "proposed" => format!("it stopped at a safe point for plan change {id}, which still waits"),
        _ => format!(
            "it stopped at a safe point for plan change {id}, which was left as it was: the plan did not change"
        ),
    }))
}

/// The steps a decided change paused go on: the timeline says which (from their handovers when they have one).
fn resumed(db: &Db, c: &PlanChange, run_id: Option<&str>) -> Res<Vec<String>> {
    let mut going = Vec::new();
    for id in touches(db, c)? {
        let s = db::step_get(db, id)?;
        if s.status == Status::Open && !s.archived && holding(db, &s)?.is_none() {
            going.push(s.number.clone());
        }
    }
    let what = if c.status == "applied" {
        "confirmed"
    } else {
        "left as it was"
    };
    let reason = if going.is_empty() {
        format!(
            "plan change {} {what}; no paused step waits for it now",
            c.id
        )
    } else {
        let (verb, whose) = if going.len() == 1 {
            ("goes", "its")
        } else {
            ("go", "their")
        };
        format!(
            "plan change {} {what}; {} {verb} on (from {whose} handover when there is one)",
            c.id,
            steps_words(&going)
        )
    };
    db::timeline_add(
        db,
        c.plan_id,
        run_id,
        c.step_id,
        "runner",
        RESUMED_EVENT,
        &reason,
        &json!({"change_id": c.id, "steps": going}),
    )?;
    Ok(going)
}

// --- the card and the Inbox -----------------------------------------------------------------------------------------

/// The Inbox key of a change's item.
pub fn key(change_id: i64) -> String {
    format!("{CHANGE_KEY_PREFIX}{change_id}")
}

/// What the change means beyond its edits: done steps opened again, later steps that wait for a dropped one, and which
/// steps are paused now (a step at work stops at a safe point); every other step goes on.
pub fn impacts(db: &Db, c: &PlanChange) -> Res<Vec<String>> {
    let all = db::steps(db, c.plan_id)?;
    let mut lines = Vec::new();
    if let Change::Edits { edits } = &c.change {
        for e in edits {
            match e {
                Edit::ChangeStep { step, .. } | Edit::SplitStep { step, .. } => {
                    if step_named(&all, step).is_some_and(|s| s.status == Status::Done) {
                        lines.push(format!("Step {step} is done: it is opened again and checked against the change."));
                    }
                }
                Edit::DropStep { step } => {
                    for s in all.iter().filter(|s| {
                        s.needs.contains(step)
                            && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
                            && !s.archived
                    }) {
                        lines.push(format!("Step {} needs step {step}, which this drops: it waits until its Needs change.", s.number));
                    }
                }
                _ => {}
            }
        }
    }
    let mut paused = Vec::new();
    for id in touches(db, c)? {
        let Some(s) = all.iter().find(|s| s.id == id) else {
            continue;
        };
        if matches!(s.status, Status::Done | Status::Dropped | Status::Skipped) || s.archived {
            continue;
        }
        paused.push(if s.status == Status::Working {
            format!(
                "step {} (at work now: it stops at a safe point and writes its handover)",
                s.number
            )
        } else {
            format!("step {}", s.number)
        });
    }
    if c.status == "proposed" && is_lesson(c) {
        lines.push("A lesson from a run's retro: no step waits for it; it closes by itself once no step of the plan is left to run.".into());
    } else if c.status == "proposed" {
        lines.push(if paused.is_empty() {
            "No step is paused for it; every step goes on.".into()
        } else {
            format!(
                "Paused until you decide: {}. Every other step goes on.",
                paused.join(", ")
            )
        });
    }
    Ok(lines)
}

/// The card as the owner sees it: the change, what it means, and the question.
pub fn shown(db: &Db, c: &PlanChange) -> Res<String> {
    let mut t = c.card.clone();
    let more = impacts(db, c)?;
    if !more.is_empty() {
        t.push('\n');
        t.push_str(&more.join("\n"));
    }
    t.push_str("\nConfirm?");
    Ok(t)
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max).collect::<String>())
}

fn item(db: &Db, c: &PlanChange) -> Res<NewItem> {
    let plan = db::plan_get(db, c.plan_id)?;
    let by = match c.proposed_by.as_str() {
        "doctor" => " (the doctor's)",
        "owner" => "",
        _ => " (proposed)",
    };
    let step = match c.step_id {
        Some(id) => format!(" for step {}", db::step_get(db, id)?.number),
        None => String::new(),
    };
    let mut body = shown(db, c)?;
    if !c.why.is_empty() {
        body.push_str(&format!("\n\nWhy: {}", c.why));
    }
    body.push_str(
        "\n\nSay yes to make it, no to leave the plan as it is, or what to change in it.",
    );
    Ok(NewItem {
        kind_of: "answer".into(),
        kind: "run".into(),
        title: format!("Plan change{step}{by}: confirm?"),
        text: cut(&body, ITEM_TEXT),
        key: Some(key(c.id)),
        open: Some(json!({"view": "plan", "plan_id": c.plan_id, "change_id": c.id})),
        form: Some(json!({
            "type": "plan_change", "change_id": c.id, "card": c.card,
            "answers": ["confirm", "leave the plan as it is"], "chat": true,
        })),
        source: Some(
            json!({"project": plan.project_id, "plan": plan.file, "run": c.run_id, "change": c.id}),
        ),
    })
}

/// Keeps the Inbox in step with the changes: one item for each waiting change (made when missing), none for a decided
/// one. Answers what could not be done in the Inbox, one line each.
pub fn sync(db: &Db, inbox: &dyn Inbox, plan_id: i64, run_id: Option<&str>) -> Res<Vec<String>> {
    let mut problems = Vec::new();
    close_stale_lessons(db, plan_id, run_id)?;
    for c in all(db, plan_id)? {
        let k = key(c.id);
        if c.status != "proposed" {
            if let Err(e) = inbox.resolve(&k) {
                problems.push(format!(
                    "plan change {}: its Inbox item could not be removed: {e}",
                    c.id
                ));
            }
            continue;
        }
        match inbox.by_key(&k) {
            Ok(Some(_)) => {}
            Ok(None) => match put_item(db, inbox, &c) {
                Ok(_) => {
                    db::timeline_add(
                        db,
                        plan_id,
                        run_id,
                        c.step_id,
                        "runner",
                        ASKED_EVENT,
                        &format!("Inbox item made for plan change {}", c.id),
                        &json!({"change_id": c.id}),
                    )?;
                }
                Err(e) => problems.push(format!("plan change {}: no Inbox item: {e}", c.id)),
            },
            Err(e) => problems.push(format!(
                "plan change {}: the Inbox could not be read: {e}",
                c.id
            )),
        }
    }
    Ok(problems)
}

fn put_item(db: &Db, inbox: &dyn Inbox, c: &PlanChange) -> Result<InboxItem, String> {
    let it = item(db, c).map_err(|e| e.to_string())?;
    inbox.add(&it)
}

// --- the plan's chat ------------------------------------------------------------------------------------------------

/// Where the plan's chat works: the database, the Inbox (the core's, `blockers::EnvInbox`, in a run), the plan agent's
/// model (Jagnar core's free models when it cannot answer), the running run's controls (a step at work is told through
/// them to stop at a safe point; None when no run is going), the run the chat belongs to, and the plan's view file
/// (written again after a change is applied; None: the caller writes it).
pub struct Chat<'a> {
    pub db: &'a Db,
    pub inbox: &'a dyn Inbox,
    pub reader: Reader<'a>,
    pub controls: Option<&'a Controls>,
    pub run_id: Option<&'a str>,
    pub view: Option<PathBuf>,
}

/// What the owner's words in the plan's chat led to.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The card (what changes, what it means, what is paused), waiting for the owner's confirm.
    Card(String),
    /// Asked again, plainer: the words were not clear, could not be made an exact change, or no model read them.
    /// Nothing changed.
    Ask(String),
    /// The plan agent answered a question. Nothing changed.
    Talk(String),
    /// A rule for the whole plan was saved at once (no card): "Saved for this plan: <the rule>".
    Saved(String),
    /// Confirmed and applied: what changed, one line each.
    Applied(Vec<String>),
    /// Left as it was: the plan did not change.
    Left(String),
    /// PLAN-JUDGE-CHAT step 5 (the judge tab): the owner's words were passed to the steps at work ("Told step N: ...").
    Told(String),
    /// PLAN-JUDGE-CHAT step 5: the judge asks the owner (a question card that is an Inbox item at once).
    Asked(String),
}

impl Answer {
    /// What the chat shows.
    pub fn words(&self) -> String {
        match self {
            Answer::Card(t)
            | Answer::Ask(t)
            | Answer::Talk(t)
            | Answer::Saved(t)
            | Answer::Left(t)
            | Answer::Told(t)
            | Answer::Asked(t) => t.clone(),
            Answer::Applied(done) => format!("Done: {}.", done.join("; ")),
        }
    }
}

/// What the plan agent read in the owner's words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// change / rule / confirm / decline / talk / unclear
    pub meaning: String,
    /// For rule: the rule as one line.
    pub rule: String,
    /// For confirm: the yes is for every check change card with the same fault.
    pub all: bool,
    /// For all: the other open check change cards with the same fault.
    pub same: Vec<i64>,
    pub edits: Vec<Edit>,
    /// Edits were given that could not be read: why.
    pub unreadable: Option<String>,
    pub why: String,
    pub answer: String,
    pub plainer: String,
    /// The judge tab only (PLAN-JUDGE-CHAT step 5): for tell, the steps at work and what each must hear
    /// (step number, words).
    pub tell: Vec<(String, String)>,
    /// The judge tab only: for ask, the judge's question to the owner and the answers it offers.
    pub question: String,
    pub options: Vec<String>,
    /// The judge tab only: the words answer the judge's question that is still open.
    pub answers_question: bool,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Step numbers given as numbers are read as their text ("step": 5 is step "5").
fn numbers_as_text(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match k.as_str() {
                    "step" | "after" | "number" if x.is_number() => {
                        *x = Value::String(x.to_string())
                    }
                    "needs" | "steps" => {
                        if let Value::Array(a) = x {
                            for n in a.iter_mut().filter(|n| n.is_number()) {
                                *n = Value::String(n.to_string());
                            }
                        }
                    }
                    _ => numbers_as_text(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(numbers_as_text),
        _ => {}
    }
}

/// The plan agent's answer, read. None when it cannot be read (then the owner is asked again).
pub fn parse_reading(answer: &str) -> Option<Reading> {
    let v = crate::plan::js::json_in(answer)?;
    let meaning = v.get("meaning")?.as_str()?.trim().to_lowercase();
    if ![
        "change", "rule", "confirm", "decline", "talk", "unclear", "step", "tell", "ask",
    ]
    .contains(&meaning.as_str())
    {
        return None;
    }
    let (edits, unreadable) = match v.get("edits") {
        None | Some(Value::Null) => (Vec::new(), None),
        Some(e) => {
            let mut e = e.clone();
            numbers_as_text(&mut e);
            match serde_json::from_value::<Vec<Edit>>(e) {
                Ok(edits) => (edits, None),
                Err(err) => (Vec::new(), Some(err.to_string())),
            }
        }
    };
    Some(Reading {
        meaning,
        rule: text(&v, "rule"),
        all: v["all"].as_bool().unwrap_or(false),
        same: v["same"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_i64().or_else(|| x.as_str()?.trim().parse().ok()))
                    .collect()
            })
            .unwrap_or_default(),
        edits,
        unreadable,
        why: text(&v, "why"),
        answer: text(&v, "answer"),
        plainer: text(&v, "plainer"),
        tell: v["tell"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| {
                        let n = match &t["step"] {
                            Value::String(s) => s.trim().to_string(),
                            Value::Number(n) => n.to_string(),
                            _ => return None,
                        };
                        let words = text(t, "words");
                        (!n.is_empty() && !words.is_empty()).then_some((n, words))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        question: text(&v, "question"),
        options: v["options"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|o| o.as_str().map(|t| t.trim().to_string()))
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        answers_question: v["answers_question"].as_bool().unwrap_or(false),
    })
}

/// The plan as the plan agent reads it: the brief and every step with its state, Needs and checks (with their ids).
pub fn plan_text(db: &Db, plan_id: i64) -> Res<String> {
    let plan = db::plan_get(db, plan_id)?;
    let b = &plan.brief;
    let mut lines = vec![
        format!("Plan: {}", plan.title),
        "Brief:".to_string(),
        format!("- goal: {}", b.goal),
    ];
    for d in &b.design {
        lines.push(format!(
            "- design: {}{}",
            d.text,
            if d.why.is_empty() {
                String::new()
            } else {
                format!(" (why: {})", d.why)
            }
        ));
    }
    for (part, list) in [
        ("constraints", &b.constraints),
        ("not_doing", &b.not_doing),
        ("done_when", &b.done_when),
    ] {
        for l in list {
            lines.push(format!("- {part}: {l}"));
        }
    }
    lines.push("Steps:".into());
    for s in db::steps(db, plan_id)?.iter().filter(|s| !s.archived) {
        let indent = if s.parent_id.is_some() { "  " } else { "" };
        let needs = if s.needs.is_empty() {
            String::new()
        } else {
            format!(" (needs {})", s.needs.join(", "))
        };
        let model = if s.model.trim().is_empty() {
            String::new()
        } else {
            format!(" (model {})", s.model.trim())
        };
        lines.push(format!(
            "{indent}- {} {} [{}]{needs}{model}",
            s.number,
            s.title,
            s.status.as_str()
        ));
        if !s.goal.is_empty() {
            lines.push(format!("{indent}  goal: {}", s.goal));
        }
        for (i, r) in s.requirements.iter().enumerate() {
            lines.push(format!("{indent}  {}. {r}", i + 1));
        }
        for c in db::checks(db, plan_id, Some(s.id))? {
            lines.push(format!(
                "{indent}  check {}: {}",
                c.id,
                super::view::check_words(&c)
            ));
        }
    }
    Ok(lines.join("\n"))
}

/// The plan agent's question: the plan as it is, the card waiting (if any), how edits are written, the chat so far and
/// the owner's words.
pub fn planner_prompt(
    db: &Db,
    plan_id: i64,
    waiting: Option<&PlanChange>,
    chat: &str,
    words: &str,
) -> Res<String> {
    let mut p = format!("The plan as it is now:\n{}\n\n", plan_text(db, plan_id)?);
    match waiting {
        Some(c) => {
            p.push_str(&format!(
                "The plan change card waiting for the owner's confirm (change {}):\n{}\n\n",
                c.id, c.card
            ));
            if fault_of(c).is_some() {
                let others = same_fault_candidates(db, plan_id, c.id)?;
                if !others.is_empty() {
                    p.push_str(&format!(
                        "The other open check change cards, with their faults (for a yes for all like this):\n{}\n\n",
                        others.join("\n")
                    ));
                }
            }
        }
        None => p.push_str("No plan change card is waiting.\n\n"),
    }
    p.push_str(EDITS_HELP);
    p.push('\n');
    let decisions = db::plan_project(db, plan_id)
        .and_then(|project| db::decisions_of_project(db, &project))
        .map(|l| db::decision_lines(&l))
        .unwrap_or_default();
    if !decisions.is_empty() {
        p.push_str(&format!(
            "\nThe owner's remembered decisions in this project (grants and no's the runner follows; mention the one the \
             talk is about, with when it was given; to take one back, a forget edit):\n{decisions}\n"
        ));
    }
    if !chat.trim().is_empty() {
        p.push_str(&format!("\nThe chat so far:\n{}\n", chat.trim()));
    }
    p.push_str(&format!("\nThe owner says:\n{words}\n"));
    Ok(p)
}

/// The plan's chat so far, oldest first, the newest part kept when it is long.
pub fn transcript(db: &Db, plan_id: i64) -> Res<String> {
    let mut lines = Vec::new();
    for e in db::timeline(db, plan_id, 0)? {
        let t = e.data["text"]
            .as_str()
            .unwrap_or(&e.reason)
            .trim()
            .to_string();
        match e.event.as_str() {
            OWNER_EVENT => lines.push(format!("Owner: {t}")),
            ANSWER_EVENT => lines.push(format!("Jagnar: {t}")),
            _ => {}
        }
    }
    let all = lines.join("\n");
    let n = all.chars().count();
    Ok(if n <= CHAT_TEXT {
        all
    } else {
        format!("…{}", all.chars().skip(n - CHAT_TEXT).collect::<String>())
    })
}

fn ask_again(waiting: Option<&PlanChange>, plainer: &str) -> String {
    if !plainer.is_empty() {
        return plainer.to_string();
    }
    match waiting {
        Some(c) => format!(
            "Should I make this change? {} Say yes to make it, no to leave the plan as it is, or what to change in it.",
            c.card.replace('\n', "; ")
        ),
        None => "What should change in the plan? Name the steps or the brief lines, and what they should become.".into(),
    }
}

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

/// The owner's words in the plan's chat (the run's chat, the plan's, or a change's Inbox item: `about` names the
/// change), read by the plan agent by their meaning. A change becomes its card, with the steps it touches paused at
/// once; with a card waiting, a clear yes applies it, a clear no leaves the plan as it is, and a new change takes its
/// place. Talk is answered and changes nothing; anything unclear, unreadable or with no model is asked again plainer.
pub fn say(chat: &Chat, plan_id: i64, about: Option<i64>, words: &str) -> Result<Answer, String> {
    Ok(say_in(chat, plan_id, about, words, Mode::Plan)?
        .expect("every reading is answered unless passed on"))
}

/// What the plan agent adds to its instructions for words typed in the chat of a step the run stopped at (F54): the
/// owner may be talking to that step's agent, which keeps the words then.
const STOPPED_STEP_SYSTEM: &str = " These words were typed in the chat of a step that the run stopped at. Words about \
that step itself (why it stopped, how to fix it, what it did, its work, going on with it) are not about the plan: \
answer {\"meaning\": \"step\"} for them. Use \"change\" only when the owner clearly asks to add, drop or change a step \
or the brief, \"confirm\" or \"decline\" only for a card waiting, \"talk\" only for a question about the plan as a whole.";

/// `say` for words typed in a stopped step's chat (F54): the plan agent reads them by their meaning as in a live run.
/// A change, or a yes or no to the card waiting, is answered as `say` does (None otherwise: the words are the step's
/// own, or could not be read, and go to the step's session, where the owner talks to its agent and the run goes on only
/// on their word). Nothing is recorded in the plan's chat for words passed on.
pub fn say_for_stopped_step(
    chat: &Chat,
    plan_id: i64,
    words: &str,
) -> Result<Option<Answer>, String> {
    say_in(chat, plan_id, None, words, Mode::StoppedStep)
}

/// Where the owner's words in the plan's chat were said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    /// The plan's chat (a run chat's words about the plan, a change's Inbox item, a finished run's session).
    Plan,
    /// The chat of a step the run stopped at (F54): only plan words are the plan chat's.
    StoppedStep,
    /// The plan's judge tab (PLAN-JUDGE-CHAT step 5, `judgechat.rs`): the same chat, read with the whole plan record,
    /// and it may also pass words to the steps at work and ask the owner with a question card.
    Judge,
}

pub(crate) fn say_in(
    chat: &Chat,
    plan_id: i64,
    about: Option<i64>,
    words: &str,
    mode: Mode,
) -> Result<Option<Answer>, String> {
    let stopped_step = mode == Mode::StoppedStep;
    let judge = mode == Mode::Judge;
    let db = chat.db;
    let words = words.trim();
    let waiting = match about {
        Some(id) => {
            Some(get(db, id).map_err(e)?).filter(|c| c.status == "proposed" && c.plan_id == plan_id)
        }
        None => pending(db, plan_id).map_err(e)?.pop(),
    };
    let history = transcript(db, plan_id).map_err(e)?;
    let own_words = |db: &Db| {
        db::timeline_add(
            db,
            plan_id,
            chat.run_id,
            waiting.as_ref().and_then(|c| c.step_id),
            "owner",
            OWNER_EVENT,
            words,
            &json!({"text": words, "change_id": waiting.as_ref().map(|c| c.id)}),
        )
        .map_err(e)
    };
    if !stopped_step {
        own_words(db)?;
    }
    let mut prompt = planner_prompt(db, plan_id, waiting.as_ref(), &history, words).map_err(e)?;
    let open_question = if judge {
        super::judgechat::open_question(chat, plan_id)?
    } else {
        None
    };
    if judge {
        // The whole plan record goes before the owner's words.
        let record = super::judgechat::record(db, plan_id, open_question.as_ref()).map_err(e)?;
        let at = prompt.rfind("\nThe owner says:\n").unwrap_or(prompt.len());
        prompt.insert_str(at, &format!("\n{record}"));
    }
    let r = &chat.reader;
    let system = match mode {
        Mode::StoppedStep => format!("{PLANNER_SYSTEM}{STOPPED_STEP_SYSTEM}"),
        Mode::Judge => format!("{PLANNER_SYSTEM}{}", super::judgechat::TALK_SYSTEM),
        Mode::Plan => PLANNER_SYSTEM.to_string(),
    };
    let read = super::handover::ask_small(
        r.env,
        r.setup,
        r.model,
        &system,
        "Runner: reading your words about the plan",
        &prompt,
    );
    let (by, reading) = match read {
        Ok((by, t, _)) => (by, parse_reading(&t)),
        Err(err) => (format!("no model ({err})"), None),
    };
    if stopped_step
        && !reading.as_ref().is_some_and(|r| {
            matches!(r.meaning.as_str(), "change" | "confirm" | "decline")
                && (r.meaning == "change" || waiting.is_some())
        })
    {
        return Ok(None);
    }
    if stopped_step {
        own_words(db)?;
    }
    let said = reading
        .as_ref()
        .map_or("could not be read".to_string(), |r| r.meaning.clone());
    db::timeline_add(
        db,
        plan_id,
        chat.run_id,
        None,
        "runner",
        READ_EVENT,
        &format!("the owner's words about the plan read as {said} (by {by})"),
        &json!({"by": by, "meaning": reading.as_ref().map(|r| r.meaning.clone())}),
    )
    .map_err(e)?;
    let w = waiting.as_ref();
    // The judge tab: words that answer the judge's open question close its card in the chat and the Inbox.
    if let (Some(q), Some(r)) = (&open_question, &reading)
        && r.answers_question
    {
        super::judgechat::answered(chat, plan_id, q, words, "chat")?;
    }
    let out = match reading {
        None => Answer::Ask(ask_again(w, "")),
        Some(r) => match r.meaning.as_str() {
            "tell" if judge => super::judgechat::tell(chat, plan_id, &r.tell, words)?,
            "ask" if judge && !r.question.is_empty() => {
                super::judgechat::ask(chat, plan_id, &r.question, &r.options)?
            }
            "change" => propose_asked(chat, plan_id, w, r)?,
            "rule" if !r.rule.is_empty() => save_rule(chat, plan_id, &r.rule, &r.edits)?,
            "confirm" if w.is_some_and(|c| r.all && fault_of(c).is_some()) => {
                confirm_all(chat, w.expect("waiting"), &r.same, words)?
            }
            "confirm" if w.is_some() => confirm(chat, w.map(|c| c.id).unwrap_or_default())?,
            "decline" if w.is_some() => leave(chat, w.map(|c| c.id).unwrap_or_default())?,
            "talk" if !r.answer.is_empty() => Answer::Talk(checks::tail(&r.answer, 4000)),
            _ => Answer::Ask(ask_again(w, &r.plainer)),
        },
    };
    let t = out.words();
    db::timeline_add(
        db,
        plan_id,
        chat.run_id,
        None,
        "runner",
        ANSWER_EVENT,
        &checks::tail(&t, 400),
        &json!({"text": t}),
    )
    .map_err(e)?;
    Ok(Some(out))
}

/// A rule the owner said for the whole plan (PLAN-JUDGE-CHAT step 1): not a plan change, so no card. It is saved at
/// once as the owner's fact, which every later step's packet shows as settled (handover.rs), and a step at work in the
/// run is told it now through the run's controls. Said again, it is not saved twice.
fn save_rule(chat: &Chat, plan_id: i64, rule: &str, edits: &[Edit]) -> Result<Answer, String> {
    let db = chat.db;
    let rule = rule.trim();
    let checks = rule_checks(db, plan_id, edits).map_err(e)?;
    let known = db::facts(db, plan_id)
        .map_err(e)?
        .iter()
        .any(|f| f.kind == super::runjudge::OWNER_FACT && f.text.trim().eq_ignore_ascii_case(rule));
    if !known {
        db::fact_add(db, plan_id, None, super::runjudge::OWNER_FACT, rule, "").map_err(e)?;
    }
    let working: Vec<String> = db::steps(db, plan_id)
        .map_err(e)?
        .into_iter()
        .filter(|s| s.status == Status::Working && !s.archived)
        .map(|s| s.number)
        .collect();
    let told = !known && !working.is_empty() && chat.controls.is_some();
    if told && let Some(ctl) = chat.controls {
        let fitted = if checks.is_empty() {
            String::new()
        } else {
            format!(
                " The plan's checks were changed to match it: {}.",
                checks.join("; ")
            )
        };
        ctl.tell_agent(&format!(
            "(Jagnar: the owner's rule for the whole plan, said just now in the plan's chat (settled: follow it from \
             here, and change work you already did that goes against it; never ask the owner for this again): \
             {rule}){fitted}"
        ));
    }
    let said = if checks.is_empty() {
        format!("{SAVED_LEAD}{rule}")
    } else {
        format!(
            "{SAVED_LEAD}{rule}. Checks changed to match: {}",
            checks.join("; ")
        )
    };
    db::timeline_add(
        db,
        plan_id,
        chat.run_id,
        None,
        "owner",
        RULE_EVENT,
        &said,
        &json!({"rule": rule, "again": known, "told": told, "working": working, "checks": checks}),
    )
    .map_err(e)?;
    Ok(Answer::Saved(said))
}

/// The plan checks a rule makes wrong, changed with it (no card: the owner's rule settles them). Only check edits on
/// steps not done count (a done step's checks already passed); anything else the reading gave, or edits that cannot
/// be applied, are left out. What changed, one line per step.
fn rule_checks(db: &Db, plan_id: i64, edits: &[Edit]) -> Res<Vec<String>> {
    let mut done = Vec::new();
    for edit in edits {
        let Edit::ChangeStep {
            step,
            title: None,
            goal: None,
            requirements: None,
            needs: None,
            add_checks,
            remove_checks,
        } = edit
        else {
            continue;
        };
        if add_checks.is_empty() && remove_checks.is_empty() {
            continue;
        }
        let open = db::step_by_number(db, plan_id, step)?
            .is_some_and(|s| s.status != Status::Done && !s.archived);
        if !open || problems(db, plan_id, std::slice::from_ref(edit))?.is_some() {
            continue;
        }
        apply_edit(db, plan_id, edit, &mut done)?;
    }
    Ok(done)
}

/// A change read in the owner's words: checked, then proposed in place of the one waiting, its steps paused and its
/// item made. Edits that cannot be read or applied are asked again, with what is wrong.
fn propose_asked(
    chat: &Chat,
    plan_id: i64,
    waiting: Option<&PlanChange>,
    r: Reading,
) -> Result<Answer, String> {
    let db = chat.db;
    if let Some(why) = &r.unreadable {
        let ask = if r.plainer.is_empty() {
            "Say it again, naming the steps and what they should become.".to_string()
        } else {
            r.plainer.clone()
        };
        return Ok(Answer::Ask(format!(
            "I could not make that into an exact change ({why}). {ask}"
        )));
    }
    if let Some(p) = problems(db, plan_id, &r.edits).map_err(e)? {
        let ask = if r.plainer.is_empty() {
            "Say it again, naming the steps and what they should become.".to_string()
        } else {
            r.plainer.clone()
        };
        return Ok(Answer::Ask(format!(
            "I could not make that into an exact change: {p}. {ask}"
        )));
    }
    // The new change takes the waiting one's place (it was said as the whole change again).
    if let Some(old) = waiting {
        end_unapplied(
            db,
            old.id,
            chat.run_id,
            "superseded",
            SUPERSEDED_EVENT,
            "owner",
            "was replaced by the owner's newer change",
        )
        .map_err(e)?;
    }
    let why = if r.why.is_empty() {
        "asked by the owner in chat".to_string()
    } else {
        r.why.clone()
    };
    let c = propose_edits(db, plan_id, chat.run_id, "owner", &why, r.edits).map_err(e)?;
    hold(db, chat.controls, &c, chat.run_id).map_err(e)?;
    sync_items(chat, plan_id)?;
    Ok(Answer::Card(shown(db, &c).map_err(e)?))
}

/// The owner confirmed a waiting change (a button, or words that clearly agree): it is applied, its item removed at
/// once, the view written again, and the steps it paused go on.
pub fn confirm(chat: &Chat, change_id: i64) -> Result<Answer, String> {
    let db = chat.db;
    let c = get(db, change_id).map_err(|err| format!("no plan change {change_id}: {err}"))?;
    if c.status != "proposed" {
        return Err(format!("Plan change {change_id} is already {}.", c.status));
    }
    let done = apply(db, change_id, chat.run_id).map_err(e)?;
    let gone = chat.inbox.resolve(&key(change_id));
    let c = get(db, change_id).map_err(e)?;
    resumed(db, &c, chat.run_id).map_err(e)?;
    write_view(chat, c.plan_id)?;
    gone.map_err(|err| {
        format!("plan change {change_id} applied; its Inbox item could not be removed: {err}")
    })?;
    Ok(Answer::Applied(done))
}

/// The fault of a check change card, when it has one.
pub fn fault_of(c: &PlanChange) -> Option<String> {
    match &c.change {
        Change::Check { fault, .. } if !fault.trim().is_empty() => Some(fault.trim().to_string()),
        _ => None,
    }
}

/// The other open check change cards of the plan that carry a fault, one line each, for the plan agent to match.
fn same_fault_candidates(db: &Db, plan_id: i64, but: i64) -> Res<Vec<String>> {
    let mut lines = Vec::new();
    for c in pending(db, plan_id)? {
        let Some(fault) = fault_of(&c).filter(|_| c.id != but) else {
            continue;
        };
        let step = match c.step_id {
            Some(id) => format!(" (step {})", db::step_get(db, id)?.number),
            None => String::new(),
        };
        lines.push(format!("- change {}{step}: fault: {fault}", c.id));
    }
    Ok(lines)
}

/// The owner's yes for every check change card like the waiting one (PLAN-JUDGE-CHAT step 3): the waiting card and
/// the open cards the plan agent read as having the same fault are confirmed, and the fault with the owner's words is
/// saved as the owner's fact for the plan, so a later card with the same fault is settled without him
/// (`settle_same_fault`).
fn confirm_all(
    chat: &Chat,
    waiting: &PlanChange,
    same: &[i64],
    words: &str,
) -> Result<Answer, String> {
    let db = chat.db;
    let fault = fault_of(waiting).unwrap_or_default();
    let mut done = match confirm(chat, waiting.id)? {
        Answer::Applied(d) => d,
        other => return Ok(other),
    };
    for id in same.iter().filter(|id| **id != waiting.id) {
        let Ok(c) = get(db, *id) else { continue };
        if c.plan_id != waiting.plan_id || c.status != "proposed" || fault_of(&c).is_none() {
            continue;
        }
        if let Answer::Applied(d) = confirm(chat, c.id)? {
            done.push(format!("plan change {} (the same fault)", c.id));
            done.extend(d);
        }
    }
    let text = format!(
        "{SAME_FAULT_LEAD}{fault}{SAME_FAULT_SAID}{}\")",
        words.trim()
    );
    let known = db::facts(db, waiting.plan_id).map_err(e)?.iter().any(|f| {
        f.kind == super::runjudge::OWNER_FACT
            && saved_fault(&f.text).is_some_and(|s| s.eq_ignore_ascii_case(&fault))
    });
    if !known {
        db::fact_add(
            db,
            waiting.plan_id,
            None,
            super::runjudge::OWNER_FACT,
            &text,
            "",
        )
        .map_err(e)?;
    }
    db::timeline_add(
        db,
        waiting.plan_id,
        chat.run_id,
        None,
        "owner",
        RULE_EVENT,
        &format!("{SAVED_LEAD}yes for every check change with the fault \"{fault}\""),
        &json!({"rule": text, "again": known, "fault": fault, "changes": same}),
    )
    .map_err(e)?;
    done.push(format!(
        "saved for this plan: yes for every check change with the fault \"{fault}\""
    ));
    Ok(Answer::Applied(done))
}

/// The fault of the owner's fact for a yes for all like this, if it is one.
fn saved_fault(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(SAME_FAULT_LEAD)?;
    Some(
        rest.rfind(SAME_FAULT_SAID)
            .map_or(rest, |i| &rest[..i])
            .trim(),
    )
}

/// A check change card just proposed (by the doctor, in a run) whose fault the owner already said yes for all to is
/// applied at once, with no Inbox item and no question (PLAN-JUDGE-CHAT step 3). The same words match at once; other
/// words are read by the reader's model by meaning. No saved yes for all, no fault, no model or no match: None, and the
/// card waits for the owner as before. Some: what was applied (its steps are open again).
pub fn settle_same_fault(
    db: &Db,
    reader: &Reader,
    c: &PlanChange,
    run_id: Option<&str>,
) -> Res<Option<Vec<String>>> {
    let Some(fault) = fault_of(c).filter(|_| c.status == "proposed") else {
        return Ok(None);
    };
    let saved: Vec<(i64, String, String)> = db::facts(db, c.plan_id)?
        .into_iter()
        .filter(|f| f.kind == super::runjudge::OWNER_FACT)
        .filter_map(|f| saved_fault(&f.text).map(|s| (f.id, s.to_string(), f.text.clone())))
        .collect();
    if saved.is_empty() {
        return Ok(None);
    }
    let found = match saved
        .iter()
        .find(|(_, s, _)| s.eq_ignore_ascii_case(&fault))
    {
        Some(f) => Some(f.clone()),
        None => {
            let list: Vec<String> = saved
                .iter()
                .map(|(id, s, _)| format!("{id}: {s}"))
                .collect();
            let prompt = format!(
                "The faults the owner said yes to for every check change like it:\n{}\n\nThe new check change:\n{}\nIts fault: {fault}\n",
                list.join("\n"),
                c.card
            );
            let read = super::handover::ask_small(
                reader.env,
                reader.setup,
                reader.model,
                SAME_FAULT_SYSTEM,
                "Runner: is this the fault you said yes to for all?",
                &prompt,
            );
            let same = read
                .ok()
                .and_then(|(_, t, _)| crate::plan::js::json_in(&t))
                .and_then(|v| v["same"].as_i64());
            same.and_then(|id| saved.iter().find(|(f, _, _)| *f == id).cloned())
        }
    };
    let Some((fact_id, _, text)) = found else {
        return Ok(None);
    };
    let done = apply(db, c.id, run_id)?;
    db::timeline_add(
        db,
        c.plan_id,
        run_id,
        c.step_id,
        "runner",
        SETTLED_EVENT,
        &format!(
            "plan change {} settled by the owner's yes for all like this ({text}): {}",
            c.id,
            done.join("; ")
        ),
        &json!({"change_id": c.id, "fact_id": fact_id, "fault": fault, "done": done}),
    )?;
    Ok(Some(done))
}

/// The owner said no to a waiting change: the plan stays as it is, its item goes at once, and the steps it paused go
/// on as they were.
pub fn leave(chat: &Chat, change_id: i64) -> Result<Answer, String> {
    let db = chat.db;
    let c = get(db, change_id).map_err(|err| format!("no plan change {change_id}: {err}"))?;
    if c.status != "proposed" {
        return Err(format!("Plan change {change_id} is already {}.", c.status));
    }
    decline(db, change_id, chat.run_id).map_err(e)?;
    let gone = chat.inbox.resolve(&key(change_id));
    let c = get(db, change_id).map_err(e)?;
    let going = resumed(db, &c, chat.run_id).map_err(e)?;
    gone.map_err(|err| {
        format!("plan change {change_id} left; its Inbox item could not be removed: {err}")
    })?;
    let steps = if going.is_empty() {
        String::new()
    } else {
        format!(
            " {} go{} on as before.",
            capital(&steps_words(&going)),
            if going.len() == 1 { "es" } else { "" }
        )
    };
    Ok(Answer::Left(format!("Left the plan as it is.{steps}")))
}

/// The Inbox made to match the changes; what it could not take is a timeline line (nothing else waits on it).
fn sync_items(chat: &Chat, plan_id: i64) -> Result<(), String> {
    for p in sync(chat.db, chat.inbox, plan_id, chat.run_id).map_err(e)? {
        db::timeline_add(
            chat.db,
            plan_id,
            chat.run_id,
            None,
            "runner",
            "inbox_failed",
            &p,
            &json!({}),
        )
        .map_err(e)?;
    }
    Ok(())
}

fn write_view(chat: &Chat, plan_id: i64) -> Result<(), String> {
    if let Some(path) = &chat.view {
        super::view::write(chat.db, plan_id, path, chat.run_id).map_err(e)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
