// Runner v2's cards answered through the master (PLAN-RUNNER-V2 step 29b). A blocker's Inbox item and a plan change's
// item are answered with what they offer, here, so the answer acts on the blocker or the change: a picked answer
// becomes its resolution card, a confirm applies it, a secret goes to the credential store only, and the owner's own
// words are read by their meaning (never by a word list). A plain `inbox_answer` on such an item is refused (it would
// close the item without acting); see `v2_card_key`.
//
// One command, `plan_run_v2_answer`, with `blockerId` or `changeId` and what the owner did (`act`):
// - blocker: `choose` (`index`, counted from 0, and `value` for an answer that needs the owner's words), `confirm`,
//   `reply` (`words`) and `secret` (`value`; typed on the computer only, the phone never sends one);
// - change: `confirm`, `leave` and `say` (`words`).
// It answers `{"kind": …, "text": …}`: card / ask / declined / resolved / do_here for a blocker, card / ask / talk /
// applied / left for a change. `do_here` means the step goes on in its chat (the blocker's chat on the computer).
//
// "The step was worked in its chat" (`blockers::worked_in_chat`) is never an owner command: it is said by the runner
// only after its own check passed, so no answer here can close a blocker without that check.

use super::{Master, s};
use crate::inbox::{BLOCKER_KEY_PREFIX, CHANGE_KEY_PREFIX};
use crate::plan::turn::TurnSetup;
use crate::plan::v2::blockers::{self, EnvInbox, Reader, Reply};
use crate::plan::v2::change::{self, Answer, Chat};
use crate::plan::v2::{db as v2db, handover, runjudge, view};
use crate::projects;
use serde_json::{Value, json};
use std::path::PathBuf;

/// Whether an Inbox key is a runner v2 card's (a blocker or a plan change), answered only through
/// `plan_run_v2_answer`.
pub(super) fn v2_card_key(key: Option<&str>) -> bool {
    key.is_some_and(|k| k.starts_with(BLOCKER_KEY_PREFIX) || k.starts_with(CHANGE_KEY_PREFIX))
}

/// What `inbox_answer` says for a v2 card.
pub(super) const V2_CARD_REFUSED: &str = "This question is a plan run's card: answer it with its own answers (the \
     Inbox card's buttons, or plan_run_v2_answer), so the answer acts on the run. A plain answer would close it without \
     acting.";

fn reply_json(r: &Reply) -> Value {
    let kind = match r {
        Reply::Card(_) => "card",
        Reply::Ask(_) => "ask",
        Reply::Declined(_) => "declined",
        Reply::Resolved(_) => "resolved",
        Reply::DoHere(_) => "do_here",
    };
    json!({"kind": kind, "text": r.words()})
}

fn answer_json(a: &Answer) -> Value {
    let kind = match a {
        Answer::Card(_) => "card",
        Answer::Ask(_) => "ask",
        Answer::Talk(_) => "talk",
        Answer::Saved(_) => "saved",
        Answer::Applied(_) => "applied",
        Answer::Left(_) => "left",
        Answer::Told(_) => "told",
        Answer::Asked(_) => "asked",
    };
    json!({"kind": kind, "text": a.words()})
}

const RUN_GOES_ON: &str = "The run goes on.";

impl Master {
    /// `plan_run_v2_answer` (see the top of this file).
    pub(super) fn v2_answer(&self, project_id: &str, args: &Value) -> Result<Value, String> {
        let act = s(args, "act");
        let env = self.run_env(project_id)?;
        let inbox = EnvInbox(&env);
        let root = PathBuf::from(projects::get(&self.db, project_id)?.path);
        // The reader of the owner's words: the machine's agent's small model (Jagnar core's free models when it
        // cannot answer), or the model the window names.
        let agent = Some(s(args, "agent"))
            .filter(|a| !a.is_empty())
            .or_else(|| {
                crate::settings::get_all(&self.db)
                    .ok()
                    .and_then(|m| m.get("agent").and_then(Value::as_str).map(str::to_string))
            })
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "claude-code".into());
        let setup = TurnSetup {
            provider: agent,
            ruled: true,
            ..Default::default()
        };
        let model = Some(s(args, "model"))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| handover::small_model(&setup, ""));

        if let Some(id) = args["blockerId"].as_i64() {
            let b = v2db::blocker_get(&self.db, id).map_err(|e| format!("No blocker {id}: {e}"))?;
            let plan = v2db::plan_get(&self.db, b.plan_id).map_err(|e| e.to_string())?;
            if plan.project_id != project_id {
                return Err(format!("Blocker {id} is not in this project."));
            }
            // A reply the reader cannot read goes to the plan's judge, when the plan has one (step 49b).
            let judge_model = runjudge::known_model(&self.db, b.plan_id);
            let reader = Reader {
                env: &env,
                setup: &setup,
                model: &model,
                judge: (!judge_model.is_empty()).then(|| runjudge::Judge {
                    db: &self.db,
                    env: &env,
                    setup: &setup,
                    plan_id: b.plan_id,
                    model: judge_model.clone(),
                    root: root.clone(),
                    log_file: Some(
                        self.dir
                            .join("judge")
                            .join(format!("plan-{}.log", b.plan_id)),
                    ),
                }),
            };
            let run = b.run_id.as_deref();
            let reply = match act.as_str() {
                "choose" => {
                    let index = args["index"].as_u64().ok_or("Which answer? (index)")? as usize;
                    blockers::choose(&self.db, &inbox, id, index, &s(args, "value"), run)?
                }
                "confirm" => blockers::confirm(&self.db, &inbox, id, run)?,
                "reply" => {
                    blockers::reply(&self.db, &inbox, &reader, id, s(args, "words").trim(), run)?
                }
                "secret" => {
                    let put = |project: &str, name: &str, value: &str| {
                        crate::secrets::set(project, name, value)
                    };
                    blockers::answer_secret(&self.db, &inbox, &put, id, &s(args, "value"), run)?
                }
                other => return Err(format!("A blocker is not answered with \"{other}\".")),
            };
            // Retro lessons the owner's answer settles no longer wait for his confirm (the plan's judge reads them
            // by meaning; best effort: the answer stands either way).
            if matches!(reply, Reply::Resolved(_))
                && let Some(j) = &reader.judge
            {
                let _ = blockers::close_settled_lessons(j, id, run);
            }
            if matches!(reply, Reply::Resolved(_) | Reply::DoHere(_)) {
                // In the copy the plan's run works in, when it has one: the run checks its view there.
                let at = super::plan_runs::v2_view_root(&self.db, project_id, &plan.file, &root);
                let _ = view::write(&self.db, plan.id, &at.join(&plan.file), run);
            }
            let mut out = reply_json(&reply);
            // The run this blocker came from ended waiting for it (only set-aside steps were left): settled, the run
            // starts again from its kept start, so the reopened step runs again as the card said.
            if matches!(reply, Reply::Resolved(_)) && run.is_some() {
                self.v2_run_goes_on(project_id, &plan.file, b.step_id, RUN_GOES_ON, &mut out);
            }
            return Ok(out);
        }

        if let Some(id) = args["changeId"].as_i64() {
            let c = change::get(&self.db, id).map_err(|e| format!("No plan change {id}: {e}"))?;
            let plan = v2db::plan_get(&self.db, c.plan_id).map_err(|e| e.to_string())?;
            if plan.project_id != project_id {
                return Err(format!("Plan change {id} is not in this project."));
            }
            // A step at work that a new change touches is told to stop at a safe point through the run's controls.
            let shared = self
                .runs
                .busy(project_id)
                .then(|| self.runs.shared(project_id));
            let chat = Chat {
                db: &self.db,
                inbox: &inbox,
                reader: Reader {
                    env: &env,
                    setup: &setup,
                    model: &model,
                    judge: None,
                },
                controls: shared.as_ref().map(|s| &s.controls),
                run_id: c.run_id.as_deref(),
                view: Some(
                    super::plan_runs::v2_view_root(&self.db, project_id, &plan.file, &root)
                        .join(&plan.file),
                ),
            };
            let open_before = self.v2_open_steps(plan.id);
            let answer = match act.as_str() {
                "confirm" => change::confirm(&chat, id)?,
                "leave" => change::leave(&chat, id)?,
                "say" => change::say(&chat, plan.id, Some(id), &s(args, "words"))?,
                other => return Err(format!("A plan change is not answered with \"{other}\".")),
            };
            let mut out = answer_json(&answer);
            // As for a blocker: a change of a run that ended waiting for it goes on once it is applied.
            if matches!(answer, Answer::Applied(_)) && c.run_id.is_some() {
                self.v2_run_goes_on(project_id, &plan.file, c.step_id, RUN_GOES_ON, &mut out);
            } else if matches!(answer, Answer::Applied(_)) {
                // F54: a card of the plan's chat after a run (no run of its own): its new open steps run.
                self.v2_new_steps_run(project_id, &plan, &open_before, &mut out);
            }
            return Ok(out);
        }
        Err("Which card? (blockerId or changeId)".into())
    }

    /// `plan_run_session_say` (F54): words typed in a session of a plan's run (a step's chat or the plan judge's) after the
    /// run ended go to the plan's chat like during a run, read by their meaning: a change becomes its card for the
    /// owner's confirm, and a yes or no answers the card waiting. `{"routed": false}` when the session is no session of
    /// a plan that still exists (the window keeps it a plain session); while a run is going the window's own run-chat
    /// path is the one that takes the words.
    pub(super) fn v2_session_say(&self, project_id: &str, args: &Value) -> Result<Value, String> {
        let words = s(args, "text").trim().to_string();
        let Some(plan) = v2db::plan_of_session(&self.db, project_id, &s(args, "sessionId"))
            .map_err(|e| e.to_string())?
            .filter(|_| !words.is_empty())
        else {
            return Ok(json!({"routed": false}));
        };
        let env = self.run_env(project_id)?;
        let project = projects::get(&self.db, project_id)?;
        let inbox = EnvInbox(&env);
        let agent = Some(s(args, "agent"))
            .filter(|a| !a.is_empty())
            .or_else(|| {
                crate::settings::get_all(&self.db)
                    .ok()
                    .and_then(|m| m.get("agent").and_then(Value::as_str).map(str::to_string))
            })
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "claude-code".into());
        let setup = TurnSetup {
            provider: agent,
            ruled: true,
            ..Default::default()
        };
        let model = handover::small_model(&setup, "");
        let shared = self
            .runs
            .busy(project_id)
            .then(|| self.runs.shared(project_id));
        let view_root = super::plan_runs::v2_view_root(
            &self.db,
            project_id,
            &plan.file,
            &PathBuf::from(&project.path),
        );
        let chat = Chat {
            db: &self.db,
            inbox: &inbox,
            reader: Reader {
                env: &env,
                setup: &setup,
                model: &model,
                judge: None,
            },
            controls: shared.as_ref().map(|s| &s.controls),
            run_id: None,
            view: Some(view_root.join(&plan.file)),
        };
        // A stopped step's chat (`stopped`): the plan agent reads the words, and only a plan change (or a yes or no to
        // the card waiting) is the plan chat's; the step's own words stay in its session.
        let open_before = self.v2_open_steps(plan.id);
        let answer = if args["stopped"].as_bool() == Some(true) {
            match change::say_for_stopped_step(&chat, plan.id, &words)? {
                Some(a) => a,
                None => return Ok(json!({"routed": false})),
            }
        } else {
            change::say(&chat, plan.id, None, &words)?
        };
        let mut out = answer_json(&answer);
        if matches!(answer, Answer::Applied(_)) {
            self.v2_new_steps_run(project_id, &plan, &open_before, &mut out);
        }
        out["routed"] = json!(true);
        out["plan"] = json!(plan.file);
        Ok(out)
    }

    /// The review list of a runner v2 plan answered with the owner's words: they go to the plan's chat, read by their
    /// meaning, and a change card waits for the owner's confirm (the plan file is only a view: a step written into it
    /// would be lost). True when the item was a v2 plan's list ("All fine" needs nothing more).
    pub(super) fn v2_review_answered(&self, item: &crate::inbox::InboxItem) -> bool {
        let Some(src) = item.source.as_ref().filter(|s| s["kind"] == "review") else {
            return false;
        };
        let (pid, file) = (s(src, "projectId"), s(src, "file"));
        let Ok(Some(plan)) = v2db::plan_find(&self.db, &pid, &file) else {
            return false;
        };
        let words = item
            .answer
            .as_ref()
            .map(|a| s(a, "text").trim().to_string())
            .unwrap_or_default();
        if words.is_empty() {
            return true;
        }
        let said = format!("After looking at what the review list asked: {words}");
        let Ok(env) = self.run_env(&pid) else {
            return true;
        };
        let Ok(project) = projects::get(&self.db, &pid) else {
            return true;
        };
        let inbox = EnvInbox(&env);
        let agent = crate::settings::get_all(&self.db)
            .ok()
            .and_then(|m| m.get("agent").and_then(Value::as_str).map(str::to_string))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "claude-code".into());
        let setup = TurnSetup {
            provider: agent,
            ruled: true,
            ..Default::default()
        };
        let model = handover::small_model(&setup, "");
        let shared = self.runs.busy(&pid).then(|| self.runs.shared(&pid));
        let chat = Chat {
            db: &self.db,
            inbox: &inbox,
            reader: Reader {
                env: &env,
                setup: &setup,
                model: &model,
                judge: None,
            },
            controls: shared.as_ref().map(|s| &s.controls),
            run_id: None,
            view: Some(
                super::plan_runs::v2_view_root(
                    &self.db,
                    &pid,
                    &plan.file,
                    &PathBuf::from(project.path),
                )
                .join(&plan.file),
            ),
        };
        // A change card reaches the Inbox by itself; a question back or talk is said there too, so the owner sees it.
        let back = match change::say(&chat, plan.id, None, &said) {
            Ok(Answer::Card(_)) | Ok(Answer::Applied(_)) | Ok(Answer::Left(_)) => return true,
            Ok(a) => a.words().to_string(),
            Err(e) => format!("Your words could not be read ({e}). Say them in the plan's chat."),
        };
        let plan_name = plan
            .file
            .rsplit('/')
            .next()
            .unwrap_or(&plan.file)
            .to_string();
        let _ = crate::plan::env::RunEnv::inbox_add(
            &env,
            &crate::inbox::NewItem {
                kind_of: "info".into(),
                kind: "run".into(),
                title: format!("{plan_name}: about what you said after your look"),
                text: back,
                key: Some(format!("review-said:{pid}:{file}")),
                open: Some(json!({"label": "Open the plan", "view": "plan", "projectId": pid})),
                form: None,
                source: None,
            },
        );
        true
    }

    /// Runner v2: a settled card of a run that ended waiting for it starts the run again from the project's kept start;
    /// the answer says whether it went on. While a run is still going, the card's step (`step`; any step of the plan
    /// with none) is looked at again once the run lets go of the project: a run at its passes picks the step up
    /// itself, but one already ending (its retro and proposals after `run_ended`, STABLE-FLOWS step 42 on the Mac:
    /// the fruit answer came then and steps 4 and 5 never ran) does not, so a step still open then starts the run.
    pub(super) fn v2_run_goes_on(
        &self,
        project_id: &str,
        plan_file: &str,
        step: Option<i64>,
        on_text: &str,
        out: &mut Value,
    ) {
        if self.runs.busy(project_id) {
            let started = self.me().ok().and_then(|me| {
                me.v2_go_on_when_free(project_id.to_string(), plan_file.to_string(), Some(step))
            });
            if started.is_some() {
                out["goesOn"] = json!("when the run lets go");
            }
            return;
        }
        let Some(start) = self.v2_go_on(project_id, plan_file) else {
            return;
        };
        let no_stream = |_: &str| crate::sink::Sink::new(|_: Value| true);
        let args = json!({"projectId": project_id, "start": start});
        let (said, on) = match self.plan_run("plan_run_start", &args, &no_stream) {
            Ok(_) => (on_text.to_string(), true),
            Err(e) => (
                format!(
                    "The run could not go on by itself ({}); start it again from the plan.",
                    e.trim_end_matches('.')
                ),
                false,
            ),
        };
        out["text"] = json!(format!("{} {said}", s(out, "text")).trim().to_string());
        out["goesOn"] = json!(on);
    }

    /// After a step's chat settled its blocker: the run goes on as soon as the chat's own hold on the project's run
    /// handle ends (the chat runs on it; two runners never work one project at once).
    pub(super) fn v2_go_on_after_chat(
        self: &std::sync::Arc<Self>,
        project_id: String,
        plan_file: String,
    ) -> Option<std::thread::JoinHandle<Option<Value>>> {
        self.v2_go_on_when_free(project_id, plan_file, None)
    }

    /// Waits (as long as it takes, while the master lives) for the project's run handle to be let go, then goes on as
    /// `v2_run_goes_on`. With `open` set (an answer that came while a run was going), only when that step
    /// (`Some(None)`: any step of the plan) is still open then: a step the run took up itself needs nothing more. None
    /// (the thread's answer) when nothing was tried.
    pub(super) fn v2_go_on_when_free(
        self: &std::sync::Arc<Self>,
        project_id: String,
        plan_file: String,
        open: Option<Option<i64>>,
    ) -> Option<std::thread::JoinHandle<Option<Value>>> {
        let me = std::sync::Arc::downgrade(self);
        std::thread::Builder::new()
            .name(format!("jagnar-go-on-{project_id}"))
            .spawn(move || {
                // No time limit: a run's end (its retro and proposals, model calls) can take longer than a minute,
                // and an answer given then must not be lost. While the master lives, the handle is looked at every
                // 100 ms for the first minute, then every second.
                for i in 0u64.. {
                    let m = me.upgrade()?;
                    if !m.runs.busy(&project_id) {
                        if let Some(step) = open
                            && !m.v2_step_open(&project_id, &plan_file, step)
                        {
                            return None;
                        }
                        let mut out = json!({});
                        m.v2_run_goes_on(&project_id, &plan_file, None, RUN_GOES_ON, &mut out);
                        return Some(out);
                    }
                    drop(m);
                    let ms = if i < 600 { 100 } else { 1000 };
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                None
            })
            .ok()
    }
}

impl Master {
    /// The ids of the plan's steps that are open now.
    fn v2_open_steps(&self, plan_id: i64) -> Vec<i64> {
        use crate::plan::v2::db::Status;
        v2db::steps(&self.db, plan_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.status == Status::Open)
            .map(|s| s.id)
            .collect()
    }

    /// F54: a change of the plan's chat was applied with no run of its own (after a run). When it added or reopened
    /// steps (open now, not in `before`) and the plan's last run finished, a run starts for them with that run's kept
    /// start (agent, models, mode), and the answer says so. A stopped run is never restarted this way (the owner's word
    /// "continue" does that), and with no kept start the answer says the plan has new open steps to start.
    fn v2_new_steps_run(
        &self,
        project_id: &str,
        plan: &v2db::Plan,
        before: &[i64],
        out: &mut Value,
    ) {
        let added: Vec<String> = v2db::steps(&self.db, plan.id)
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.status == v2db::Status::Open && !before.contains(&s.id))
            .map(|s| s.number)
            .collect();
        if added.is_empty() {
            return;
        }
        let list = added.join(", ");
        let finished = v2db::run_last(&self.db, plan.id)
            .ok()
            .flatten()
            .is_some_and(|(_, status)| status == "finished");
        let on = format!("The run goes on with step {list}.");
        if finished
            && (self.runs.busy(project_id) || self.v2_go_on(project_id, &plan.file).is_some())
        {
            self.v2_run_goes_on(project_id, &plan.file, None, &on, out);
            if out["goesOn"].is_boolean() || out["goesOn"].is_string() {
                return;
            }
        }
        let said = format!(
            "The plan has new open steps ({list}); start the run from the plan to run {}.",
            if added.len() == 1 { "it" } else { "them" }
        );
        out["text"] = json!(format!("{} {said}", s(out, "text")).trim().to_string());
    }

    /// The step (`None`: any step of the project's plan `plan_file`) is open: not taken up, done, set aside or dropped.
    fn v2_step_open(&self, project_id: &str, plan_file: &str, step: Option<i64>) -> bool {
        use crate::plan::v2::db::Status;
        if let Some(id) = step {
            return v2db::step_get(&self.db, id).is_ok_and(|s| s.status == Status::Open);
        }
        // The plan's file as kept (the card's own plan row gave it).
        v2db::plan_find(&self.db, project_id, plan_file)
            .ok()
            .flatten()
            .and_then(|p| v2db::steps(&self.db, p.id).ok())
            .is_some_and(|all| all.iter().any(|s| s.status == Status::Open))
    }
}

impl Master {
    /// `plan_run_v2_chat`: the owner's `words` in a blocker's chat, or `doHere` (with `screen` for a confirmed "on my
    /// screen" card). With no run going in the project, the chat runs on the project's run handle (Stop reaches its
    /// attempt, its agent events go to the run's watchers, its lines go to the blocker's run's timeline) and this
    /// answers `{"kind": "started"}` at once. While a run is going, words are read as an answer only (as
    /// `plan_run_v2_answer`'s `reply`) and "do it here" waits for the run to end: two runners never work the same
    /// project at once.
    pub(super) fn v2_chat(
        &self,
        project_id: &str,
        args: &Value,
        stream: super::Streams,
    ) -> Result<Value, String> {
        use crate::plan::v2::start::{self, ChatAsk};
        let id = args["blockerId"]
            .as_i64()
            .ok_or("Which blocker? (blockerId)")?;
        let b = v2db::blocker_get(&self.db, id).map_err(|e| format!("No blocker {id}: {e}"))?;
        let plan = v2db::plan_get(&self.db, b.plan_id).map_err(|e| e.to_string())?;
        if plan.project_id != project_id {
            return Err(format!("Blocker {id} is not in this project."));
        }
        blockers::open_blocker(&self.db, id)?;
        let words = s(args, "words").trim().to_string();
        let do_here = args["doHere"].as_bool() == Some(true);
        if self.runs.busy(project_id) {
            if do_here {
                return Err(
                    "A run is going on in this project; the step can be done here once it ends."
                        .into(),
                );
            }
            let mut a = args.clone();
            a["act"] = json!("reply");
            return self.v2_answer(project_id, &a);
        }
        if !do_here && words.is_empty() {
            return Err("Say something to the step's chat.".into());
        }
        let ask = if do_here {
            ChatAsk::DoHere {
                words,
                screen: args["screen"].as_bool() == Some(true),
            }
        } else {
            ChatAsk::Say(words)
        };
        // The run's setup: the project's kept start (the window's last one), on the blocker's plan.
        let name = projects::get(&self.db, project_id)?.name;
        let kept = super::cli_plan::kept_start(&self.dir, project_id).map_err(|_| {
            "This computer has not run a plan yet, so the step's chat does not know which agent and models to use. Start \
             one plan run from a Jagnar window on it once."
                .to_string()
        })?;
        let settings = Value::Object(crate::settings::get_all(&self.db)?);
        let start = super::cli_plan::with_current_agent(
            super::cli_plan::start_from(kept, &name, &plan.file, None, None),
            &settings,
        );
        let mut setup = super::plan_runs::start_of(&json!({"start": start}))?.setup();
        // Never a new copy for a chat: only a copy-first run's copy still being worked on takes it there.
        setup.options.copy_first = Some(false);
        if let Some(why) = crate::agent::missing(&setup.provider) {
            return Err(why);
        }
        if let Some(name) = super::opt(args, "onEvent").filter(|n| !n.is_empty()) {
            self.watchers.add(project_id, stream(&name));
        }
        let me = self.me()?;
        let p = project_id.to_string();
        let from_run = b.run_id.is_some();
        let plan_file = plan.file.clone();
        self.runs
            .start_run(project_id, self.watchers.clone(), move |sh| {
                let out = {
                    let mut env = me.run_env(&p)?;
                    // A blocker of a copy-first run is worked on in that run's copy while the copy is open.
                    let copy = super::plan_runs::copy_first_start(&mut env, &mut setup)?;
                    let place = super::plan_runs::v2_place(&env, copy);
                    start::chat_v2(&env.db, &env, sh, setup, place, id, ask)
                };
                // Settled in the chat (STABLE-FLOWS 0.1.86, Mac): the run this blocker came from goes on, as after an
                // answer given in the Inbox, once this chat has let go of the project's run handle.
                let settled = v2db::blocker_get(&me.db, id).is_ok_and(|b| b.status == "resolved");
                if settled && from_run {
                    let _ = me.v2_go_on_after_chat(p, plan_file);
                }
                out
            })?;
        Ok(
            json!({"kind": "started", "text": "The step's chat is at work; what it says comes in the run's timeline."}),
        )
    }
}

/// The judge tab's commands (docs/PLAN-JUDGE-CHAT.md step 5, plan/v2/judgechat.rs). Both name the plan by `planId`
/// (or by its `file`) in `projectId`:
/// - `plan_judge_say` {projectId, planId | file, words}: the owner's words to the plan's judge, while the plan runs or
///   after it finished. Answers `{"kind", "text", "planId", "lastId"}`, kind = talk / saved / told / asked / card /
///   applied / left / ask (see `answer_json`); `lastId` is the plan's newest timeline id. The project's run watchers
///   (`plan_run_watch`) get `{"kind": "judge", "planId", "lastId"}` so an open tab reads its new lines.
/// - `plan_judge_timeline` {projectId, planId | file, after}: the tab's judge-level lines after timeline id `after`,
///   oldest first: `{"lines": [{id, at, kind, state, step, text, itemId}], "lastId"}` (judgechat::Line).
impl Master {
    fn judge_plan(&self, project_id: &str, args: &Value) -> Result<v2db::Plan, String> {
        let plan = match args["planId"].as_i64() {
            Some(id) => v2db::plan_get(&self.db, id).map_err(|e| format!("No plan {id}: {e}"))?,
            None => v2db::plan_find(&self.db, project_id, &s(args, "file"))
                .map_err(|e| e.to_string())?
                .ok_or("This plan is not a v2 plan.")?,
        };
        if plan.project_id != project_id {
            return Err(format!("Plan {} is not in this project.", plan.id));
        }
        Ok(plan)
    }

    /// `plan_judge_say` (see above). `answering`: the Inbox key of the judge question the words answer (an Inbox answer).
    pub(super) fn v2_judge_say(
        &self,
        project_id: &str,
        args: &Value,
        answering: Option<&str>,
    ) -> Result<Value, String> {
        use crate::plan::v2::judgechat;
        let plan = self.judge_plan(project_id, args)?;
        let words = s(args, "words").trim().to_string();
        if words.is_empty() {
            return Err("Say something to the judge.".into());
        }
        let env = self.run_env(project_id)?;
        let project = projects::get(&self.db, project_id)?;
        let inbox = EnvInbox(&env);
        let agent = crate::settings::get_all(&self.db)
            .ok()
            .and_then(|m| m.get("agent").and_then(Value::as_str).map(str::to_string))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "claude-code".into());
        let setup = TurnSetup {
            provider: agent,
            ruled: true,
            ..Default::default()
        };
        // The judge's own model when the plan has had a judge, else the machine agent's small model.
        let model = Some(runjudge::known_model(&self.db, plan.id))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| handover::small_model(&setup, ""));
        // While a run goes, a step at work hears the judge's words through the run's controls.
        let shared = self
            .runs
            .busy(project_id)
            .then(|| self.runs.shared(project_id));
        let run_id = v2db::run_last(&self.db, plan.id)
            .ok()
            .flatten()
            .filter(|(_, status)| shared.is_some() && status == "running")
            .map(|(id, _)| id);
        let view_root = super::plan_runs::v2_view_root(
            &self.db,
            project_id,
            &plan.file,
            &PathBuf::from(&project.path),
        );
        let chat = Chat {
            db: &self.db,
            inbox: &inbox,
            reader: Reader {
                env: &env,
                setup: &setup,
                model: &model,
                judge: None,
            },
            // Only this plan's run: a run of another plan in the project never hears these words.
            controls: shared
                .as_ref()
                .filter(|_| run_id.is_some())
                .map(|s| &s.controls),
            run_id: run_id.as_deref(),
            view: Some(view_root.join(&plan.file)),
        };
        let open_before = self.v2_open_steps(plan.id);
        let answer = match answering {
            Some(key) => judgechat::answer_from_inbox(&chat, plan.id, key, &words)?,
            None => judgechat::say(&chat, plan.id, &words)?,
        };
        let mut out = answer_json(&answer);
        if matches!(answer, Answer::Applied(_)) && run_id.is_none() {
            self.v2_new_steps_run(project_id, &plan, &open_before, &mut out);
        }
        let last = judgechat::timeline(&self.db, plan.id, 0)
            .map(|p| p.last_id)
            .unwrap_or(0);
        out["planId"] = json!(plan.id);
        out["lastId"] = json!(last);
        self.watchers.judge(project_id, plan.id, last);
        Ok(out)
    }

    /// `plan_judge_timeline` (see above).
    pub(super) fn v2_judge_timeline(
        &self,
        project_id: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let plan = self.judge_plan(project_id, args)?;
        let after = args["after"].as_i64().unwrap_or(0);
        super::to(
            crate::plan::v2::judgechat::timeline(&self.db, plan.id, after)
                .map_err(|e| e.to_string()),
        )
    }
}

#[cfg(test)]
#[path = "master_v2_answer_tests.rs"]
mod tests;
