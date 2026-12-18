//! The blocked step's chat (docs/RUNNER-V2.md section 8, "No work outside the run"; PLAN-RUNNER-V2 step 20). The
//! Inbox chat about a blocker is the blocker's chat, attached to the run the blocker came from:
//!
//! - **Read by meaning.** Everything the owner says is read by a model (`blockers::read`, with the chat so far): an
//!   answer, a confirm or a decline of the card goes to the blocker (`blockers::act_on`); a question or a remark is
//!   talk; a go-ahead to do the work here is work. Unclear, or no model: asked again plainer, never guessed. The code
//!   keeps no word list.
//! - **Under the run's gate and grants.** The chat's agent works in one session per blocker, with the runner's tools,
//!   under the step's gate (`grants::Gate::for_step`): what the gate refuses there is refused here too, and said in the
//!   timeline. While it talks it is in the agent's read-only mode, so nothing is fixed on the side.
//! - **In the run's timeline.** The owner's words, the chat's answers, what the gate refused and what the chat's
//!   attempt did are lines of the blocker's run.
//! - **"Do it here" is the step's next attempt.** The chat's session works the step as the run's own attempts do
//!   (`Runner::chat_work`): the same contract, checks, loop guard, doctor and handover. When it says it is done, the
//!   runner checks it (stages a-g); the chat cannot mark the step done. Done: the blocker is resolved and its item goes
//!   at once. A new blocker raised in the chat supersedes the one it was about.
//! - **"I can do it on your screen now."** An owner action the chat's screen hands can do offers it; the owner's
//!   confirm grants the screen for the step (`blockers::Act::OnScreen`) and the chat does the guided steps as the
//!   step's next attempt, its session with Jagnar's own tools.
//!
//! No counters anywhere: the owner may talk, be asked again or send the chat to work as often as he likes.

use super::blockers::{self, EnvInbox, Reply};
use super::checks;
use super::db::{self, Blocker, Status, Step};
use super::handover;
use super::run::{ChatStart, RunConfig, Runner, Worked};
use crate::agent::AgentEvent;
use crate::plan::env::RunEnv;
use crate::plan::turn::{Controls, TurnOutcome};
use crate::store::Db;
use serde_json::json;
use std::collections::HashSet;

/// The owner's words in a blocker's chat.
pub const OWNER_EVENT: &str = "chat_owner";
/// The chat's side: its agent's answer, or what reading the owner's words led to (a card, a plainer question).
pub const ANSWER_EVENT: &str = "chat_answered";
/// The owner's go-ahead: the chat works as the step's next attempt.
pub const ATTEMPT_EVENT: &str = "chat_attempt";
/// How the chat's attempt ended (done, set aside, stopped).
pub const ENDED_EVENT: &str = "chat_attempt_ended";
/// The chat's agent said the step is ready while it only talked: not taken, nothing checked.
pub const NOT_ATTEMPT_EVENT: &str = "chat_not_attempt";
/// The words the chat's first message starts with while it talks (tests find it by them).
pub const TALK_MARK: &str = "(Jagnar: this is the chat about a blocked step.";
/// The words the attempt's first message starts with.
pub const WORK_MARK: &str = "(Jagnar: the owner said in this chat to go ahead and do it here.";
/// The agent's permission mode while the chat talks: read-only.
pub const TALK_MODE: &str = "plan";

const CHAT_TEXT: usize = 6000;

/// What the owner's words in the chat led to.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Read as an answer, a confirm or a decline (or not read clearly): what the blocker did (`blockers::Reply`).
    Blocker(Reply),
    /// Talk: the chat's agent answered. Nothing changed.
    Answer(String),
    /// "Do it here": the chat worked as the step's next attempt; how the runner found it.
    Worked(Attempted),
}

impl Said {
    /// What the chat shows.
    pub fn words(&self) -> String {
        match self {
            Said::Blocker(r) => r.words(),
            Said::Answer(a) => a.clone(),
            Said::Worked(a) => a.message.clone(),
        }
    }
}

/// How the chat's attempt ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attempted {
    /// `done` (the runner's check passed), `set_aside` (blocked again, or the step could not be done), `stopped` (the
    /// owner stopped it; the question stands), `held` (a plan change touches the step: it stopped at a safe point and
    /// waits for the change) or `busy` (a run is working the step right now; nothing was done).
    pub status: String,
    /// One plain sentence for the chat.
    pub message: String,
    /// The session the attempt ended in.
    pub session: String,
}

/// The blocker's chat for one thing the owner says: read by its meaning, then the blocker's answer, the chat's agent
/// answering, or the chat working as the step's next attempt. `cfg` is the run's setup; its run is the blocker's run
/// (the chat is attached to it).
pub fn say(
    db: &Db,
    cfg: RunConfig,
    env: &dyn RunEnv,
    controls: &Controls,
    blocker_id: i64,
    words: &str,
    forward: &mut dyn FnMut(&AgentEvent),
) -> Result<Said, String> {
    let (b, step) = blockers::open_blocker(db, blocker_id)?;
    let mut r = runner(db, cfg, env, controls, &b)?;
    let said = checks::hide(words.trim(), &r.cfg.vars);
    let history = transcript(db, &b).map_err(e)?;
    owner_line(&r, b.id, &step, &said)?;
    let model = handover::small_model(&r.cfg.setup, &r.cfg.model);
    let run_id = r.cfg.run_id.clone();
    let m = {
        let reader = blockers::Reader {
            env,
            setup: &r.cfg.setup,
            model: &model,
            judge: Some(r.judge()),
        };
        blockers::read(db, &reader, &b, &step, &said, &history, Some(&run_id))?
    };
    let out = match m.as_ref().map(|m| m.meaning.as_str()) {
        Some("work") => Said::Worked(attempt(&mut r, &b, &step, &said, false, forward)?),
        Some("talk") => {
            // A question back about the judge's consultation is the judge's to answer (step 50).
            let judged = (b.raised_by == "judge")
                .then(|| blockers::consult(&r.judge(), &b, &step, &said, &history, Some(&run_id)))
                .flatten();
            match judged {
                Some(t) => {
                    say_back(&r, &b, &step, &t)?;
                    Said::Answer(t)
                }
                None => Said::Answer(talk(&mut r, &b, &step, &said, forward)?),
            }
        }
        _ => match blockers::act_on(db, &EnvInbox(env), &b, m, Some(&run_id))? {
            Reply::DoHere(done) => {
                say_back(&r, &b, &step, &Reply::DoHere(done.clone()).words())?;
                Said::Worked(attempt(&mut r, &b, &step, &said, true, forward)?)
            }
            reply => {
                say_back(&r, &b, &step, &reply.words())?;
                // Retro lessons his answer settles no longer wait for his confirm (best effort: the answer stands).
                if matches!(reply, Reply::Resolved(_)) {
                    let _ = blockers::close_settled_lessons(&r.judge(), b.id, Some(&run_id));
                }
                Said::Blocker(reply)
            }
        },
    };
    Ok(out)
}

/// "Do it here" given directly (the chat's button, or the screen card confirmed with the Inbox's button, which answers
/// `Reply::DoHere`): the chat works as the step's next attempt. `screen`: with the screen hands, for an owner action's
/// guided steps.
#[allow(clippy::too_many_arguments)]
pub fn do_here(
    db: &Db,
    cfg: RunConfig,
    env: &dyn RunEnv,
    controls: &Controls,
    blocker_id: i64,
    words: &str,
    screen: bool,
    forward: &mut dyn FnMut(&AgentEvent),
) -> Result<Attempted, String> {
    let (b, step) = blockers::open_blocker(db, blocker_id)?;
    let mut r = runner(db, cfg, env, controls, &b)?;
    let said = checks::hide(words.trim(), &r.cfg.vars);
    if !said.is_empty() {
        owner_line(&r, b.id, &step, &said)?;
    }
    attempt(&mut r, &b, &step, &said, screen, forward)
}

/// The owner's words, a line of the blocker's run by the owner.
fn owner_line(r: &Runner, blocker_id: i64, step: &Step, said: &str) -> Result<(), String> {
    db::timeline_add(
        &r.db,
        step.plan_id,
        Some(&r.cfg.run_id),
        Some(step.id),
        "owner",
        OWNER_EVENT,
        &format!("blocker {blocker_id}: {said}"),
        &json!({"blocker_id": blocker_id, "text": said}),
    )
    .map_err(e)?;
    Ok(())
}

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

/// The runner the chat works with: the run's setup, attached to the blocker's run.
fn runner<'a>(
    db: &Db,
    mut cfg: RunConfig,
    env: &'a dyn RunEnv,
    controls: &'a Controls,
    b: &Blocker,
) -> Result<Runner<'a>, String> {
    if let Some(run) = b.run_id.as_ref().filter(|r| !r.is_empty()) {
        cfg.run_id = run.clone();
    }
    Runner::new(db, b.plan_id, cfg, env, controls).map_err(e)
}

/// The chat's side of what reading the owner's words led to, kept in the timeline (the chat so far reads it).
fn say_back(r: &Runner, b: &Blocker, step: &Step, text: &str) -> Result<(), String> {
    r.line(
        Some(step.id),
        ANSWER_EVENT,
        &format!("blocker {}: {text}", b.id),
        json!({"blocker_id": b.id, "text": text}),
    )
    .map_err(e)
}

fn of_blocker(ev: &db::Event, b: &Blocker) -> bool {
    ev.data["blocker_id"].as_i64() == Some(b.id)
}

/// The chat so far, oldest first, the newest part kept when it is long.
pub fn transcript(db: &Db, b: &Blocker) -> db::Res<String> {
    let mut lines = Vec::new();
    for ev in db::timeline(db, b.plan_id, 0)? {
        if !of_blocker(&ev, b) {
            continue;
        }
        let text = ev.data["text"]
            .as_str()
            .unwrap_or(&ev.reason)
            .trim()
            .to_string();
        match ev.event.as_str() {
            OWNER_EVENT => lines.push(format!("Owner: {text}")),
            ANSWER_EVENT => lines.push(format!("Jagnar: {text}")),
            ENDED_EVENT => lines.push(format!("Jagnar (the attempt ended): {text}")),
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

/// The chat's session (the newest it worked in) and what it cost so far.
pub fn session_of(db: &Db, b: &Blocker) -> db::Res<(Option<String>, f64)> {
    Ok(db::timeline(db, b.plan_id, 0)?
        .iter()
        .rev()
        .filter(|ev| of_blocker(ev, b) && matches!(ev.event.as_str(), ANSWER_EVENT | ENDED_EVENT))
        .find_map(|ev| {
            let id = ev.data["session_id"].as_str().filter(|s| !s.is_empty())?;
            Some((
                Some(id.to_string()),
                ev.data["session_cost"].as_f64().unwrap_or(0.0),
            ))
        })
        .unwrap_or((None, 0.0)))
}

fn open_for(db: &Db, step: &Step) -> db::Res<HashSet<i64>> {
    Ok(db::blockers_open(db, step.plan_id)?
        .iter()
        .filter(|b| b.step_id == Some(step.id))
        .map(|b| b.id)
        .collect())
}

/// A blocker the chat raised for the step supersedes the one it was about (its item goes with it).
fn supersede(
    r: &Runner,
    b: &Blocker,
    step: &Step,
    before: &HashSet<i64>,
) -> Result<Option<i64>, String> {
    let new = open_for(&r.db, step)
        .map_err(e)?
        .into_iter()
        .filter(|id| !before.contains(id))
        .max();
    if let Some(n) = new
        && db::blocker_get(&r.db, b.id).map_err(e)?.status == "open"
    {
        blockers::drop_blocker(
            &r.db,
            &EnvInbox(r.env),
            b.id,
            Some(&r.cfg.run_id),
            &format!("superseded by blocker {n}, raised in its chat"),
        )?;
    }
    Ok(new)
}

fn plan_file_note(db: &Db, plan_id: i64) -> db::Res<String> {
    let file = db::plan_get(db, plan_id)?.file;
    Ok(if file.is_empty() {
        String::new()
    } else {
        format!(" Do not edit {file}: it is the plan's view and only the runner writes it.")
    })
}

/// The chat's first message while it talks: what it is (no attempt yet, read-only, under the run's gate), the question,
/// the step's packet and the owner's words.
pub fn talk_prompt(db: &Db, b: &Blocker, step: &Step, said: &str) -> db::Res<String> {
    let packet = handover::start(db, step.id)?;
    Ok(format!(
        "{TALK_MARK} Step {}: {} is set aside on blocker {}, and the owner talks with you about it here. This is not an \
         attempt at the step yet: answer the owner, and look things up when it helps. You only read here: nothing is \
         changed in this chat until the owner says to go ahead and do it here, and do not call step_ready. Everything \
         you do is under the run's gate and grants (a grant the owner has not given is refused here too) and in the \
         run's timeline. When the owner says to do it here, you work as the step's next attempt and the runner checks \
         it like any other.{})\n\nThe question with the owner:\n{}\n\n{packet}\n\nThe owner says:\n{said}",
        step.number,
        step.title,
        b.id,
        plan_file_note(db, step.plan_id)?,
        blockers::question(b, step),
    ))
}

/// The chat's next message while it talks.
pub fn talk_next(said: &str) -> String {
    format!(
        "The owner says:\n{said}\n\n(Jagnar: still the blocker's chat; you only read and answer until the owner says to do it here.)"
    )
}

/// The attempt's first message: the go-ahead, the contract (the runner checks; the chat cannot mark the step done),
/// the blocker and the step's packet; for the screen, the guided steps.
pub fn work_prompt(db: &Db, b: &Blocker, step: &Step, said: &str, screen: bool) -> db::Res<String> {
    let packet = handover::start(db, step.id)?;
    let owner = if said.is_empty() {
        String::new()
    } else {
        format!(" The owner's words: \"{said}\".")
    };
    let hands = if screen {
        format!(
            " The owner is at the screen and confirmed: do these guided steps on his screen with screen_act (granted for \
             this step), then go on with the step:\n{}\n",
            blockers::guided_steps(&b.detail)
        )
    } else {
        String::new()
    };
    Ok(format!(
        "{WORK_MARK}{owner} You now work on step {}: {} as its next attempt, with the runner's tools ({}): the same \
         contract, checks and handover as any attempt, under the run's gate and grants (a grant the owner has not given \
         is still refused; ask for it with grant_request). You cannot mark the step done yourself: when you think it is \
         done, finish with step_ready, giving each claim and its proof, and the runner checks the step itself. If \
         something only the owner can give still stops you, call step_blocked with what you tried. {} {}{}){hands}\n\nThe \
         blocker this chat is about:\n{}\n\n{packet}",
        step.number,
        step.title,
        super::tools::SERVER_NAME,
        super::tools::DECIDE_RULE,
        super::tools::TEST_DATA_RULE,
        plan_file_note(db, step.plan_id)?,
        blockers::question(b, step),
    ))
}

/// Talk: the chat's agent answers in the blocker's session, read-only, under the step's gate and grants.
fn talk(
    r: &mut Runner,
    b: &Blocker,
    step: &Step,
    said: &str,
    forward: &mut dyn FnMut(&AgentEvent),
) -> Result<String, String> {
    let (session, _) = session_of(&r.db, b).map_err(e)?;
    let prompt = match &session {
        None => talk_prompt(&r.db, b, step, said).map_err(e)?,
        Some(_) => talk_next(said),
    };
    let before = open_for(&r.db, step).map_err(e)?;
    let mark = db::timeline(&r.db, b.plan_id, 0)
        .map_err(e)?
        .last()
        .map_or(0, |ev| ev.id);
    let t = r
        .chat_talk(step, session.as_deref(), &prompt, TALK_MODE, forward)
        .map_err(e)?;
    let sid = t.session_id.clone().or(session).unwrap_or_default();
    let cost = t.last.as_ref().map_or(0.0, |l| l.cost_usd);
    let result = t
        .last
        .as_ref()
        .and_then(|l| l.result.clone())
        .unwrap_or_default();
    let answer = match t.outcome {
        TurnOutcome::Error => {
            let why = if t.note.is_empty() {
                "its session failed".to_string()
            } else {
                t.note.clone()
            };
            format!("The chat's agent could not answer: {why}. Say it again to try once more.")
        }
        _ if result.trim().is_empty() => {
            "The chat's agent gave no answer. Say it again to try once more.".to_string()
        }
        _ => checks::hide(result.trim(), &r.cfg.vars),
    };
    // What the chat did through the runner's tools while it talked: a ready step is not taken (it is no attempt).
    let ready = db::timeline(&r.db, b.plan_id, mark)
        .map_err(e)?
        .iter()
        .any(|ev| ev.step_id == Some(step.id) && ev.event == "step_ready");
    if ready {
        r.line(
            Some(step.id),
            NOT_ATTEMPT_EVENT,
            &format!(
                "step {}: the chat said the step is ready while it only talked; not taken and nothing checked: the chat \
                 works the step only once you say to do it here",
                step.number
            ),
            json!({"blocker_id": b.id, "session_id": sid}),
        )
        .map_err(e)?;
    }
    supersede(r, b, step, &before)?;
    r.sync_blockers().map_err(e)?;
    r.line(
        Some(step.id),
        ANSWER_EVENT,
        &format!("blocker {}: {}", b.id, checks::tail(&answer, 400)),
        json!({"blocker_id": b.id, "text": answer, "session_id": sid, "session_cost": cost, "by": "agent"}),
    )
    .map_err(e)?;
    Ok(answer)
}

/// "Do it here": the chat's session works the step as its next attempt (`Runner::chat_work`); only the runner's
/// check makes it done. Then the blocker is settled by what happened: resolved when the step is done, superseded by a
/// blocker the chat raised, left open (the step set aside again) otherwise.
fn attempt(
    r: &mut Runner,
    b: &Blocker,
    step: &Step,
    said: &str,
    screen: bool,
    forward: &mut dyn FnMut(&AgentEvent),
) -> Result<Attempted, String> {
    let step = db::step_get(&r.db, step.id).map_err(e)?;
    let (session, spent) = session_of(&r.db, b).map_err(e)?;
    let n = step.number.clone();
    if step.status == Status::Working {
        let message = format!(
            "Step {n} is being worked by the run right now; the chat can work it once the run has set it aside."
        );
        say_back(r, b, &step, &message)?;
        return Ok(Attempted {
            status: "busy".into(),
            message,
            session: session.unwrap_or_default(),
        });
    }
    let prompt = work_prompt(&r.db, b, &step, said, screen).map_err(e)?;
    r.line(
        Some(step.id),
        ATTEMPT_EVENT,
        &format!(
            "step {n}: you said to do it here; the chat works as the step's next attempt{}, under the run's gate and \
             grants, and the runner checks it like any other",
            if screen { " on your screen" } else { "" }
        ),
        json!({"blocker_id": b.id, "session_id": session, "screen": screen}),
    )
    .map_err(e)?;
    let before = open_for(&r.db, &step).map_err(e)?;
    if screen {
        // The screen hands are Jagnar's own tools; the gate lets them through only with the grant the owner confirmed.
        r.cfg.setup.index_tools = true;
    }
    let start = ChatStart {
        session: session.clone(),
        prompt,
        blocker_id: b.id,
        spent,
    };
    let worked = r.chat_work(&step, start, forward).map_err(e)?;
    let last = db::own_attempts(&r.db, step.id)
        .map_err(e)?
        .into_iter()
        .rev()
        .find(|a| a.run_id == r.cfg.run_id);
    let sid = last
        .as_ref()
        .map(|a| a.session_id.clone())
        .filter(|s| !s.is_empty())
        .or(session.clone())
        .unwrap_or_default();
    // The session's cost so far: its talk before the attempt (when it is the chat's own) and its attempts.
    let before_cost = if session.as_deref() == Some(sid.as_str()) {
        spent
    } else {
        0.0
    };
    let cost = before_cost + session_attempts_cost(r, &step, &sid);
    if worked == Worked::Paused && !sid.is_empty() {
        // The chat holds no agent while the owner is away: no Resume here, the chat takes it up again.
        r.env.agent_stop(&sid);
    }
    let raised = supersede(r, b, &step, &before)?;
    let open = db::blocker_get(&r.db, b.id).map_err(e)?.status == "open";
    let (status, message) = match worked {
        Worked::Done => {
            let how = format!("step {n} was done in its chat and the runner's check passed");
            if open {
                blockers::worked_in_chat(&r.db, &EnvInbox(r.env), b.id, Some(&r.cfg.run_id), &how)?;
            }
            let note = db::step_get(&r.db, step.id).map_err(e)?.done_note;
            (
                "done",
                format!("Step {n} is done: the runner checked it. {note}")
                    .trim()
                    .to_string(),
            )
        }
        Worked::Waiting => {
            let how = format!(
                "step {n}'s prep was done in its chat and the runner's check passed; the step waits for the owner"
            );
            if open {
                blockers::worked_in_chat(&r.db, &EnvInbox(r.env), b.id, Some(&r.cfg.run_id), &how)?;
            }
            (
                "done",
                format!("Step {n}'s prep is done: the runner checked it. The step waits for you."),
            )
        }
        Worked::SetAside => {
            let why = r
                .report()
                .set_aside
                .last()
                .map(|(_, w)| w.clone())
                .unwrap_or_default();
            let next = match raised {
                Some(id) => format!(" It asks you again (blocker {id})."),
                None => " The question stands.".to_string(),
            };
            (
                "set_aside",
                format!("Step {n} is set aside again: {why}.{next}"),
            )
        }
        Worked::Held => (
            "held",
            format!(
                "Step {n} stopped at a safe point for a plan change; it goes on from its handover once the change is decided. The question stands."
            ),
        ),
        Worked::Stopped | Worked::Paused => {
            if open {
                db::step_set_status(&r.db, step.id, Status::SetAside).map_err(e)?;
            }
            (
                "stopped",
                format!(
                    "Stopped. Step {n} waits for its question again; what was done so far stays."
                ),
            )
        }
    };
    r.sync_blockers().map_err(e)?;
    r.write_view().map_err(e)?;
    r.line(
        Some(step.id),
        ENDED_EVENT,
        &format!("step {n}: the chat's attempt ended {status}: {message}"),
        json!({"blocker_id": b.id, "status": status, "text": message, "session_id": sid, "session_cost": cost}),
    )
    .map_err(e)?;
    Ok(Attempted {
        status: status.into(),
        message,
        session: sid,
    })
}

/// What the step's attempts in a session cost.
fn session_attempts_cost(r: &Runner, step: &Step, session: &str) -> f64 {
    db::attempts(&r.db, step.id)
        .map(|a| {
            a.iter()
                .filter(|a| a.session_id == session)
                .map(|a| a.cost)
                .sum()
        })
        .unwrap_or(0.0)
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
