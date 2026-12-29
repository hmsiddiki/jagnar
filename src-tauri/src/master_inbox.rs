// The master's Inbox (24z R2d part 3): a run on the master asks its questions in the master's own Inbox, so the
// desktop reads and answers that list with the same inbox_* commands its own window uses. A connection that wants
// the changes calls `inbox_watch` with a stream and gets `{"change": …, "item": …}` on it, the same payload as the
// desktop's "jagnar-inbox" event, until it goes away. The first answer anywhere still closes a question everywhere.

use super::{Master, Streams, opt, s, to};
use crate::inbox;
use crate::sink::Sink;
use serde_json::{Value, json};
use std::sync::Mutex;

/// The connections that follow the master's Inbox; one that no longer listens is dropped.
#[derive(Default)]
pub struct InboxWatchers(Mutex<Vec<Sink<Value>>>);

impl InboxWatchers {
    pub fn add(&self, sink: Sink<Value>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(sink);
    }

    pub fn send(&self, v: &Value) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|sink| sink.send(v.clone()).is_ok());
    }

    /// Sends to every follower and says how many still listen.
    pub fn reach(&self, v: &Value) -> usize {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|sink| sink.send(v.clone()).is_ok());
        all.len()
    }
}

impl Master {
    fn inbox_changed(&self, change: &str, item: Option<&inbox::InboxItem>) {
        self.inbox_watchers
            .send(&json!({"change": change, "item": item}));
    }

    /// The `inbox_*` commands.
    pub(super) fn inbox(&self, cmd: &str, args: &Value, stream: Streams) -> Result<Value, String> {
        let db = &self.db;
        match cmd {
            "inbox_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.inbox_watchers.add(stream(&name));
                }
                to(inbox::list(db))
            }
            "inbox_list" => to(inbox::list(db)),
            "inbox_add" => {
                // A note the window writes about this machine's own work (unsaved text kept here whose file no
                // longer opens), so the Inbox lists it under this machine, as if the master had written it.
                let item: inbox::NewItem = serde_json::from_value(args["item"].clone())
                    .map_err(|e| format!("Not an Inbox item: {e}"))?;
                // Through the teller, as every new item: the phones are woken by it too (mobile step 11).
                let (added, new) = inbox::add_new(db, &item)?;
                self.inbox_teller()(&json!({"change": "add", "item": added, "new": new}));
                to(Ok(added))
            }
            "inbox_answer" => {
                // Who answered: the desktop says which of its windows (or later "phone").
                let by = opt(args, "by")
                    .filter(|b| !b.is_empty())
                    .unwrap_or_else(|| "desktop".into());
                let answer = args["answer"].clone();
                // A runner v2 card (blocker or plan change) is answered through plan_run_v2_answer only.
                let item_key = match (opt(args, "id"), opt(args, "key")) {
                    (Some(id), _) => inbox::get(db, &id)?.and_then(|i| i.key),
                    (None, key) => key,
                };
                // A step's "waits for you" alert: the answer acts as the Plan view's buttons do (the alert goes then).
                if let Some((plan_id, step_id, act)) = item_key
                    .as_deref()
                    .and_then(|k| crate::plan::v2::ownerstep::alert_answer(k, &answer))
                {
                    return self.answer_owner_step(
                        item_key.as_deref().unwrap_or(""),
                        plan_id,
                        step_id,
                        act,
                        &answer,
                        &by,
                    );
                }
                if super::v2_answer::v2_card_key(item_key.as_deref()) {
                    return Err(super::v2_answer::V2_CARD_REFUSED.into());
                }
                // A plan judge's question (PLAN-JUDGE-CHAT 5): the answer goes to the judge tab's chat.
                if item_key
                    .as_deref()
                    .is_some_and(|k| k.starts_with(crate::plan::v2::judgechat::QUESTION_KEY))
                    && let Some(item) = inbox::list(db)?.into_iter().find(|i| i.key == item_key)
                {
                    return self.answer_judge_question(&item, &answer, &by);
                }
                // A chat's question card (PLAN-JUDGE-CHAT 4): the answers go to its agent first, as the chat card's do.
                if item_key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("chat-question:"))
                    && let Some(item) = inbox::list(db)?.into_iter().find(|i| i.key == item_key)
                {
                    return self.answer_chat_question(&item, &answer, &by);
                }
                let done = match (opt(args, "id"), opt(args, "key")) {
                    (Some(id), _) => inbox::answer(db, &id, &answer, &by)?,
                    (None, Some(key)) => inbox::answer_key(db, &key, &answer, &by)?,
                    _ => return Err("Which question?".into()),
                };
                if let Some(item) = &done {
                    self.inbox_changed("answer", Some(item));
                    self.answered(item);
                }
                to(Ok(done))
            }
            "inbox_close" => {
                let id = s(args, "id");
                let closed = inbox::close(db, &id)?;
                if closed {
                    self.inbox_changed("close", inbox::get(db, &id)?.as_ref());
                }
                to(Ok(closed))
            }
            "inbox_resolve" => {
                let gone = inbox::resolve(db, &s(args, "key"))?;
                if gone {
                    self.inbox_changed("remove", None);
                }
                to(Ok(gone))
            }
            "inbox_mark_read" => {
                // No id: every item read but open questions (as on the desktop).
                let changed = inbox::mark_read(db, opt(args, "id").as_deref())?;
                if changed {
                    self.inbox_changed("read", None);
                }
                to(Ok(changed))
            }
            "inbox_remove" => {
                let gone = inbox::remove(db, &s(args, "id"))?;
                if gone {
                    self.inbox_changed("remove", None);
                }
                to(Ok(gone))
            }
            "inbox_clear" => {
                let gone = inbox::clear(db)?;
                if gone {
                    self.inbox_changed("remove", None);
                }
                to(Ok(gone))
            }
            // A window's old list (kept in its own storage before 24u part 4), moved in once.
            "inbox_import" => {
                let items: Vec<inbox::OldItem> =
                    serde_json::from_value(args["items"].clone()).map_err(|e| e.to_string())?;
                let n = inbox::import(db, &items)?;
                if n > 0 {
                    self.inbox_changed("add", None);
                }
                to(Ok(n))
            }
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }

    /// The Inbox answer to a chat's question card: its answers go to the session's agent as the chat card's do (an
    /// agent that ended is started again with them), so the card in the chat shows answered; then the item is answered
    /// and goes. Null when it was answered already; an error (the item stays) when no answer was given or the agent
    /// could not take it.
    fn answer_chat_question(
        &self,
        item: &inbox::InboxItem,
        answer: &Value,
        by: &str,
    ) -> Result<Value, String> {
        let db = &self.db;
        let Some((session_id, request_id)) = crate::agent_exit::chat_question_of(item) else {
            return Err("Which question?".into());
        };
        if item.status != "open" {
            return to(Ok(None::<inbox::InboxItem>));
        }
        let answers = crate::agent_exit::inbox_answers(item.form.as_ref(), answer)?;
        self.agents
            .answer_or_resume(db, &session_id, &request_id, &answers, |prompt| {
                self.agents.resume(db, &session_id, prompt, "window")
            })?;
        let done = inbox::answer(db, &item.id, answer, by)?;
        if let Some(answered) = &done {
            self.inbox_changed("answer", Some(answered));
        }
        self.question_answered(&request_id);
        to(Ok(done))
    }

    /// The Inbox answer to a judge question (key `judgechat::QUESTION_KEY`): the item is answered there, then the
    /// plan's judge reads the answer as the owner's words in its tab. The words: the typed text, else the card's
    /// answers.
    fn answer_judge_question(
        &self,
        item: &crate::inbox::InboxItem,
        answer: &Value,
        by: &str,
    ) -> Result<Value, String> {
        let src = item.source.clone().unwrap_or(Value::Null);
        let (project_id, plan_id) = (s(&src, "project"), src["planId"].as_i64());
        let plan_id = plan_id.ok_or("Which plan? (the item names none)")?;
        if item.status != "open" {
            return Err("This question was answered already.".into());
        }
        let mut words = s(answer, "text").trim().to_string();
        if words.is_empty()
            && let Some(given) = answer["answers"].as_object()
        {
            words = given
                .values()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("; ");
        }
        if words.is_empty() {
            return Err("Give an answer.".into());
        }
        let done = inbox::answer(&self.db, &item.id, answer, by)?;
        if let Some(answered) = &done {
            self.inbox_changed("answer", Some(answered));
        }
        let key = item.key.clone().unwrap_or_default();
        self.v2_judge_say(
            &project_id,
            &json!({"planId": plan_id, "words": words}),
            Some(&key),
        )
    }

    /// The answer to a step's "waits for you" alert: the owner's act on the step (I did it, or let the run do it).
    /// Answers the item as answered, so the window that sent it knows it counted.
    fn answer_owner_step(
        &self,
        key: &str,
        plan_id: i64,
        step_id: i64,
        act: crate::plan::v2::ownerstep::Act,
        answer: &Value,
        by: &str,
    ) -> Result<Value, String> {
        use crate::plan::v2::db as v2db;
        let db = &self.db;
        let mut item = inbox::list(db)?
            .into_iter()
            .find(|i| i.key.as_deref() == Some(key))
            .ok_or("This question was answered already.")?;
        let plan = v2db::plan_get(db, plan_id).map_err(|e| e.to_string())?;
        let step = v2db::step_get(db, step_id).map_err(|e| e.to_string())?;
        self.v2_owner_step(&plan.project_id, plan.id, &plan.file, &step.number, act)?;
        item.status = "answered".into();
        item.answer = Some(answer.clone());
        item.answered_by = Some(by.to_string());
        to(Ok(item))
    }

    /// An answered question that changes how its project works (where reviews get changes from) is applied here, as
    /// on the desktop. A held step's answer needs nothing more: the run reads it from the Inbox.
    fn answered(&self, item: &inbox::InboxItem) {
        if self.home_install_answered(item)
            || self.reminder_answered(item)
            || self.agent_job_answered(item)
            || self.task_start_answered(item)
        {
            return;
        }
        // PLAN-ACCOUNT-DEVICES 4: Yes or No to a new device of the account (a call to the site: not on this thread).
        if item
            .source
            .as_ref()
            .is_some_and(|s| s["kind"] == "device-approve")
        {
            if let Some(me) = self.me.get().and_then(|w| w.upgrade()) {
                let item = item.clone();
                std::thread::spawn(move || {
                    me.with_device_trust(|c| crate::device_trust::answered(c, &item));
                    let _ = crate::inbox::resolve(&me.db, item.key.as_deref().unwrap_or(""));
                    me.inbox_changed("remove", None);
                });
            }
            return;
        }
        // O1-M: a Yes or No to a device asking for the memory key (a call to the site: not on the answering thread).
        if item
            .source
            .as_ref()
            .is_some_and(|s| s["kind"] == "memory-key-request")
        {
            if let Some(me) = self.me.get().and_then(|w| w.upgrade()) {
                let item = item.clone();
                std::thread::spawn(move || {
                    me.with_memory_account(|c| crate::memory_account::answered(c, &item));
                    let _ = crate::inbox::resolve(&me.db, item.key.as_deref().unwrap_or(""));
                    me.inbox_changed("remove", None);
                });
            }
            return;
        }
        let Some(pid) = item
            .source
            .as_ref()
            .and_then(|s| s.get("projectId"))
            .and_then(Value::as_str)
        else {
            return;
        };
        // The plan's judge asked whether to keep how the owner decides (runner v2 step 51).
        if crate::plan::v2::ways::answered(&self.db, item) {
            self.go_on_after_answer(item);
            return;
        }
        // A runner v2 plan's review list: the owner's words go to the plan's chat (a model reads them: not on the
        // answering thread).
        if item.source.as_ref().is_some_and(|s| s["kind"] == "review")
            && let Some(me) = self.me.get().and_then(|w| w.upgrade())
            && crate::plan::v2::db::plan_find(
                &self.db,
                pid,
                s(item.source.as_ref().unwrap_or(&Value::Null), "file").as_str(),
            )
            .is_ok_and(|p| p.is_some())
        {
            let item = item.clone();
            std::thread::spawn(move || {
                me.v2_review_answered(&item);
            });
        } else if let Ok(env) = self.run_env(pid) {
            crate::plan::run::on_answer(&env, item);
        }
        // A run that waited for this answer through an update goes on now.
        self.go_on_after_answer(item);
    }
}
