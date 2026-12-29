//! The plan's judge tab (docs/PLAN-JUDGE-CHAT.md step 5): the owner talks to the plan's judge while the plan runs and
//! after it finished, and the tab shows judge-level lines only.
//!
//! - **One chat, not a second brain** (`say`). The owner's words go to the plan's own chat (`change::say_in`, mode
//!   `Judge`), read by their meaning with the whole plan record (`record`: brief, steps and their states, the owner's
//!   rules, the steps at work, the judge's newest log entries, the judge's open question). So one sentence can get a
//!   plain answer (talk), save a rule for the whole plan (step 1), propose a plan change card (confirmed in the chat or
//!   the Inbox), answer a card waiting, and here also reach a step at work (`tell`, step 2's `tell_at_work`) or make
//!   the judge ask the owner (`ask`).
//! - **One question, two places** (`ask`, `answered`, `answer_from_inbox`). The judge's question is an Inbox item at
//!   once (key `QUESTION_KEY`, the chat card's form), answered in the tab or in the Inbox and gone from both.
//! - **Kept per plan.** The owner's words and the replies are the plan chat's timeline lines (`change::OWNER_EVENT`,
//!   `change::ANSWER_EVENT`), so the tab shows them again after a restart.
//! - **The tab's lines** (`timeline`): a whitelist of timeline events mapped to judge-level kinds; a step's own work
//!   never shows.

use super::change::{self, Answer, Chat, Mode};
use super::db::{self, Event, Res, Status};
use super::runjudge::{self, AtWork};
use crate::inbox::NewItem;
use serde::Serialize;
use serde_json::{Value, json};

/// What the plan agent's role gets in the judge tab (after `change::PLANNER_SYSTEM`).
pub const TALK_SYSTEM: &str = " Here you are also this plan's judge: the owner talks with you in the plan's judge tab, \
while the plan runs or after it finished, as in any chat. The whole plan record is in the question (the owner's rules, \
the steps at work, your newest log entries, your open question). Two more meanings here: \"tell\", with \"tell\": \
[{\"step\": \"<the number of a step at work listed>\", \"words\": \"<what its agent must hear, in the owner's sense, as \
one clear instruction>\"}], for words about a step at work (named, or plainly meant from what it does) that ask no plan \
change and are no rule for every later step; and \"ask\", with \"question\" (one short question to the owner) and \
\"options\" (up to four short answers, or []), only when you need the owner's word to go on (for example which step \
at work the words are for) and the record does not settle it. With any meaning, \"answers_question\": true when your \
question listed as open is answered by these words. For \"talk\", answer from the record, and say plainly when the \
record does not tell.";

/// The Inbox key of a judge question: `judge-question:<plan id>:<n>`.
pub const QUESTION_KEY: &str = "judge-question:";
/// The judge asked the owner in the judge tab (its question card is an Inbox item).
pub const ASKED_EVENT: &str = "judge_chat_asked";
/// The judge's question was answered (in the tab or the Inbox), or a newer one took its place.
pub const ANSWERED_EVENT: &str = "judge_chat_answered";
/// The judge's newest log entries the talk turn reads (older ones are in its log file).
const LOG_LINES: usize = 12;

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

/// The owner's words in the judge tab: the plan's chat, read with the whole plan record (see the top of this file).
pub fn say(chat: &Chat, plan_id: i64, words: &str) -> Result<Answer, String> {
    Ok(change::say_in(chat, plan_id, None, words, Mode::Judge)?
        .expect("every reading in the judge tab is answered"))
}

/// The plan record the judge tab's turn reads besides the plan itself: the owner's rules, the steps at work, the
/// judge's newest log entries and its question still open.
pub fn record(db: &crate::store::Db, plan_id: i64, open: Option<&Event>) -> Res<String> {
    let steps = db::steps(db, plan_id)?;
    let mut p = String::from(
        "The owner's rules and facts for this plan (settled; never ask them again):\n",
    );
    let owner: Vec<String> = db::facts(db, plan_id)?
        .into_iter()
        .filter(|f| f.kind == runjudge::OWNER_FACT)
        .map(|f| format!("- {}", f.text))
        .collect();
    p.push_str(&if owner.is_empty() {
        "none\n".to_string()
    } else {
        format!("{}\n", owner.join("\n"))
    });
    p.push_str("\nSteps at work now (\"tell\" reaches their agent at its next turn):\n");
    let working: Vec<String> = steps
        .iter()
        .filter(|s| s.status == Status::Working && !s.archived)
        .map(|s| format!("- step {}: {}", s.number, s.title))
        .collect();
    p.push_str(&if working.is_empty() {
        "none (no step is at work: tell no step)\n".to_string()
    } else {
        format!("{}\n", working.join("\n"))
    });
    let log = runjudge::log(db, plan_id)?;
    p.push_str("\nYour newest log entries as the plan's judge (oldest first):\n");
    if log.is_empty() {
        p.push_str("none\n");
    }
    for entry in log.iter().skip(log.len().saturating_sub(LOG_LINES)) {
        p.push_str(&format!("{}\n", entry.line(&steps)));
    }
    if let Some(q) = open {
        p.push_str(&format!(
            "\nYour question to the owner, still open: {}\n",
            question_words(&q.data)
        ));
    }
    Ok(p)
}

fn question_words(data: &Value) -> String {
    let q = data["question"].as_str().unwrap_or_default();
    let options: Vec<&str> = data["options"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if options.is_empty() {
        q.to_string()
    } else {
        format!("{q} ({})", options.join(" / "))
    }
}

/// The judge's question still open in the plan's judge tab: its asked line, while no answer line follows it and its
/// Inbox item is open.
pub fn open_question(chat: &Chat, plan_id: i64) -> Result<Option<Event>, String> {
    let lines = db::timeline(chat.db, plan_id, 0).map_err(e)?;
    let Some(asked) = lines.iter().rev().find(|l| l.event == ASKED_EVENT).cloned() else {
        return Ok(None);
    };
    let key = asked.data["key"].as_str().unwrap_or_default().to_string();
    if lines
        .iter()
        .any(|l| l.id > asked.id && l.event == ANSWERED_EVENT && l.data["key"] == key.as_str())
    {
        return Ok(None);
    }
    let open = chat.inbox.by_key(&key)?.is_some_and(|i| i.status == "open");
    Ok(open.then_some(asked))
}

/// The judge asks the owner: one question card that is an Inbox item at once (the chat card's form, so the Inbox
/// shows the same card), and a line in the tab. A question still open is closed first: one open question a plan.
pub fn ask(
    chat: &Chat,
    plan_id: i64,
    question: &str,
    options: &[String],
) -> Result<Answer, String> {
    let db = chat.db;
    if let Some(old) = open_question(chat, plan_id)? {
        answered(chat, plan_id, &old, "", "superseded")?;
    }
    let plan = db::plan_get(db, plan_id).map_err(e)?;
    let n = db::timeline(db, plan_id, 0)
        .map_err(e)?
        .iter()
        .filter(|l| l.event == ASKED_EVENT)
        .count()
        + 1;
    let key = format!("{QUESTION_KEY}{plan_id}:{n}");
    let data = json!({"question": question, "options": options});
    let words = question_words(&data);
    let item = NewItem {
        kind_of: "answer".into(),
        kind: "run".into(),
        title: format!("The judge of {} asks you", plan.title),
        text: words.clone(),
        key: Some(key.clone()),
        open: Some(json!({"view": "plan", "plan_id": plan_id, "judge": true})),
        form: Some(json!({
            "type": "chat-question",
            "questions": [{
                "question": question,
                "header": "Judge",
                "options": options.iter().map(|o| json!({"label": o, "description": ""})).collect::<Vec<_>>(),
                "multiSelect": false,
            }],
            "ended": false,
            "chat": format!("Judge: {}", plan.title),
            "text": "Your answer",
            "choices": [{"id": "go", "label": "Send answer"}],
        })),
        source: Some(json!({
            "kind": "judge-question", "project": plan.project_id, "plan": plan.file, "planId": plan_id,
        })),
    };
    let added = chat.inbox.add(&item)?;
    db::timeline_add(
        db,
        plan_id,
        chat.run_id,
        None,
        "judge",
        ASKED_EVENT,
        &format!("The judge asks: {words}"),
        &json!({"key": key, "item_id": added.id, "question": question, "options": options}),
    )
    .map_err(e)?;
    Ok(Answer::Asked(words))
}

/// The judge's question `q` answered (`by`: "chat", "inbox"), or closed for a newer one ("superseded"): a line in the
/// tab, and its Inbox item goes (an Inbox answer has already answered it there).
pub fn answered(chat: &Chat, plan_id: i64, q: &Event, words: &str, by: &str) -> Result<(), String> {
    let key = q.data["key"].as_str().unwrap_or_default();
    if by != "inbox" {
        chat.inbox.resolve(key)?;
    }
    let text = match by {
        "superseded" => "The judge's question was replaced by a newer one.".to_string(),
        "inbox" => format!("Answered in the Inbox: {words}"),
        _ => format!("Answered: {words}"),
    };
    db::timeline_add(
        chat.db,
        plan_id,
        chat.run_id,
        None,
        "owner",
        ANSWERED_EVENT,
        &text,
        &json!({"key": key, "item_id": q.data["item_id"], "by": by, "answer": words,
                "question": q.data["question"]}),
    )
    .map_err(e)?;
    Ok(())
}

/// The owner answered the judge's question in the Inbox (the item is answered there already): the tab gets the answer
/// line, and the judge reads the answer as the owner's words in its tab (it may save a rule, tell a step, propose a
/// change or answer).
pub fn answer_from_inbox(
    chat: &Chat,
    plan_id: i64,
    key: &str,
    words: &str,
) -> Result<Answer, String> {
    let words = words.trim();
    let asked = db::timeline(chat.db, plan_id, 0)
        .map_err(e)?
        .into_iter()
        .rev()
        .find(|l| l.event == ASKED_EVENT && l.data["key"] == key)
        .ok_or("This judge question is not this plan's.")?;
    let done = db::timeline(chat.db, plan_id, asked.id)
        .map_err(e)?
        .iter()
        .any(|l| l.event == ANSWERED_EVENT && l.data["key"] == key);
    if done {
        return Err("This question was answered already.".into());
    }
    answered(chat, plan_id, &asked, words, "inbox")?;
    let q = asked.data["question"].as_str().unwrap_or_default();
    say(
        chat,
        plan_id,
        &format!("My answer to your question \"{q}\": {words}"),
    )
}

/// The owner's words for steps at work, as the judge put them: each goes to its step's live session (step 2's
/// `tell_at_work`). With no run going or no step at work, nothing is passed on and the reply says so.
pub fn tell(
    chat: &Chat,
    plan_id: i64,
    tells: &[(String, String)],
    said: &str,
) -> Result<Answer, String> {
    let working: Vec<db::Step> = db::steps(chat.db, plan_id)
        .map_err(e)?
        .into_iter()
        .filter(|s| s.status == Status::Working && !s.archived)
        .collect();
    let Some(controls) = chat.controls.filter(|_| !working.is_empty()) else {
        return Ok(Answer::Talk(
            "No step is at work now, so I passed nothing on. Say it as a rule if every later step must follow it, or \
             as a change to the plan."
                .into(),
        ));
    };
    let at_work: Vec<AtWork> = working
        .into_iter()
        .map(|step| AtWork {
            step,
            lane: None,
            controls,
        })
        .collect();
    let told = runjudge::tell_at_work(chat.db, plan_id, chat.run_id, said, &[], tells, &at_work)
        .map_err(e)?;
    if told.is_empty() {
        let numbers: Vec<&str> = at_work.iter().map(|a| a.step.number.as_str()).collect();
        return Ok(Answer::Ask(format!(
            "Which step is it for? At work now: step {}.",
            numbers.join(", step ")
        )));
    }
    Ok(Answer::Told(format!(
        "Told step {}: its agent hears it at its next turn, and the step goes on.",
        told.join(", step ")
    )))
}

// --- the tab's lines -------------------------------------------------------------------------------------------------

/// One judge-level line of the tab.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    /// The timeline id (the next read asks for lines after the page's `lastId`).
    pub id: i64,
    /// Seconds.
    pub at: i64,
    /// step_started / step_done / blocked / asked / told / rule_saved / change / question / chat.
    pub kind: &'static str,
    /// Within the kind: blocked: blocked / settled; asked: asked / answered; told: told / replied / which;
    /// rule_saved: saved / passed_on; change: proposed / confirmed / declined / settled / superseded;
    /// question: open / answered; chat: owner / judge.
    pub state: &'static str,
    /// The step's number, when the line is about a step.
    pub step: Option<String>,
    pub text: String,
    /// For a question: its Inbox item.
    pub item_id: Option<String>,
}

/// A page of the tab's lines, oldest first, and the newest timeline id read (`lastId`: ask for lines after it next,
/// so the step work left out is never read again).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub lines: Vec<Line>,
    pub last_id: i64,
}

/// The timeline events the tab shows, as (kind, state). Anything else (a step's tools, checks, reviews, the runner's
/// bookkeeping) is left out.
pub fn kind_of(event: &str) -> Option<(&'static str, &'static str)> {
    Some(match event {
        "step_started" => ("step_started", "started"),
        "step_done" => ("step_done", "done"),
        "step_blocked" => ("blocked", "blocked"),
        super::blockers::JUDGE_SETTLED_EVENT => ("blocked", "settled"),
        super::tools::JUDGE_ASKED_EVENT => ("asked", "asked"),
        super::run::asks::JUDGE_ANSWERED_EVENT => ("asked", "answered"),
        runjudge::TOLD_STEP_EVENT => ("told", "told"),
        runjudge::STEP_DID_EVENT => ("told", "replied"),
        runjudge::ASKS_WHICH_EVENT => ("told", "which"),
        change::RULE_EVENT => ("rule_saved", "saved"),
        runjudge::PASSED_ON_EVENT => ("rule_saved", "passed_on"),
        change::PROPOSED_EVENT => ("change", "proposed"),
        change::APPLIED_EVENT => ("change", "confirmed"),
        change::DECLINED_EVENT => ("change", "declined"),
        change::SETTLED_EVENT => ("change", "settled"),
        change::SUPERSEDED_EVENT => ("change", "superseded"),
        ASKED_EVENT | super::blockers::ASKED_EVENT => ("question", "open"),
        ANSWERED_EVENT | super::blockers::RESOLVED_EVENT => ("question", "answered"),
        change::OWNER_EVENT => ("chat", "owner"),
        change::ANSWER_EVENT => ("chat", "judge"),
        _ => return None,
    })
}

/// The tab's lines after timeline id `after_id` (0: from the start), oldest first: judge-level lines only.
pub fn timeline(db: &crate::store::Db, plan_id: i64, after_id: i64) -> Res<Page> {
    let steps = db::steps(db, plan_id)?;
    let events = db::timeline(db, plan_id, after_id)?;
    let last_id = events.last().map_or(after_id, |l| l.id);
    let mut lines: Vec<Line> = Vec::new();
    for ev in events {
        let Some((kind, state)) = kind_of(&ev.event) else {
            continue;
        };
        let text = match kind {
            "chat" => ev.data["text"].as_str().unwrap_or(&ev.reason).to_string(),
            _ => ev.reason.clone(),
        };
        // The judge's reply to a rule is the rule's own "Saved for this plan" line: shown once.
        if (kind, state) == ("chat", "judge")
            && lines
                .iter()
                .rev()
                .find(|l| l.kind != "chat" || l.state != "owner")
                .is_some_and(|l| l.kind == "rule_saved" && l.text.trim() == text.trim())
        {
            continue;
        }
        let item_id = match ev.data["item_id"].as_str() {
            Some(id) => Some(id.to_string()),
            None if kind == "question" => ev.data["blocker_id"]
                .as_i64()
                .and_then(|b| db::blocker_get(db, b).ok())
                .and_then(|b| b.inbox_id),
            None => None,
        };
        lines.push(Line {
            id: ev.id,
            at: ev.at,
            kind,
            state,
            step: ev
                .step_id
                .and_then(|id| steps.iter().find(|s| s.id == id))
                .map(|s| s.number.clone()),
            text,
            item_id,
        });
    }
    Ok(Page { lines, last_id })
}

#[cfg(test)]
#[path = "judgechat_tests.rs"]
mod tests;
