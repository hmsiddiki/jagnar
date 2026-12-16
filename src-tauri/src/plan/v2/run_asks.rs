//! Step 49: a step's agent asks the plan's judge (`ask_judge`, or a decision or stuck blocker), never the owner
//! straight away. The tools keep the question (`tools::JUDGE_ASKED_EVENT`); when the turn ends the runner asks the
//! judge and passes its answer, with its reasons, into the same session. Only what the judge truly cannot decide
//! reaches the owner, as a blocker. With no answer from the judge, the rules before it stand: the agent decides what
//! can be undone and goes on, and a doctor's question goes to the owner.

use super::Runner;
use crate::plan::v2::db::{self, NewGrant, Res, Step};
use crate::plan::v2::runjudge::Verdict;
use crate::plan::v2::tools::{GRANT_PROGRAM, JUDGE_ASKED_EVENT};
use crate::plan::v2::{blockers, grants};
use serde_json::{Value, json};

/// The timeline line for the judge's answer to a step's question.
pub const JUDGE_ANSWERED_EVENT: &str = "judge_answered";

/// What the judge's answers to this turn's questions came to.
pub enum Answered {
    /// The session goes on with this message.
    GoOn(String),
    /// A question went to the owner as a blocker: the step waits.
    Owner(String),
    /// The owner stopped or paused the run while it waited for the plan's judge (step 52b).
    Halted,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

fn options(v: &Value) -> Vec<String> {
    v["options"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|o| o.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The options with the judge's recommendation first, and whether the first is its pick (1) or none was named (0).
pub fn recommended_first(mut options: Vec<String>, recommended: usize) -> (Vec<String>, usize) {
    if recommended == 0 || recommended > options.len() {
        return (options, 0);
    }
    let pick = options.remove(recommended - 1);
    options.insert(0, pick);
    (options, 1)
}

/// The blocker a doctor's question becomes when no judge answers it (as the doctor raised it before step 49), from
/// its `judge_asked` event's data.
pub fn doctor_raise(d: &Value) -> blockers::Raise {
    blockers::Raise {
        kind: text(d, "kind"),
        need: text(d, "question"),
        tried: text(d, "checked"),
        detail: d["detail"].clone(),
        by: "doctor".into(),
    }
}

impl Runner<'_> {
    /// Asks the judge each question the step's agent asked in this turn. Answers what to do next, and what the
    /// judge's answers cost.
    pub(super) fn judge_answers(
        &mut self,
        step: &Step,
        events: &[db::Event],
    ) -> Res<(Answered, f64)> {
        let mut said = Vec::new();
        let mut cost = 0.0;
        for e in events.iter().filter(|e| e.event == JUDGE_ASKED_EVENT) {
            let d = &e.data;
            let kind = text(d, "kind");
            if kind == GRANT_PROGRAM {
                let Some((answer, c)) = self.judge_grant(step, d)? else {
                    return Ok((Answered::Halted, cost));
                };
                cost += c;
                match answer {
                    Ok(l) => said.push(l),
                    Err(r) => return self.raise_to_owner(step, &r, cost),
                }
                continue;
            }
            if kind == blockers::ON_RECORD {
                let Some((answer, c)) = self.judge_on_record(step, d)? else {
                    return Ok((Answered::Halted, cost));
                };
                cost += c;
                match answer {
                    Ok(l) => said.push(l),
                    Err(r) => return self.raise_to_owner(step, &r, cost),
                }
                continue;
            }
            let question = text(d, "question");
            let doctor = d["doctor"].as_bool() == Some(true);
            let opts = options(d);
            let who = if doctor {
                "The doctor of step"
            } else {
                "The agent of step"
            };
            let ask = format!(
                "{who} {} asks you ({kind}); its session waits, and your answer goes to it as its next message. \
                 Answer \"decided\" with the answer and why when the plan, the owner's words, the project or a \
                 sensible default settles it; \"ask_owner\" only for what only the owner can settle.",
                step.number
            );
            let mut evidence = format!("The question: {question}\n");
            let checked = text(d, "checked");
            if !checked.is_empty() {
                evidence.push_str(&format!("What it already checked: {checked}\n"));
            }
            for (i, o) in opts.iter().enumerate() {
                evidence.push_str(&format!("Option {}: {o}\n", i + 1));
            }
            // What the owner already said and settled is his final word: a decision he made is not made again.
            let owner = blockers::owner_record(&self.db, self.plan_id)?;
            if !owner.is_empty() {
                evidence.push_str(&format!(
                    "\nWhat the owner already said and settled in this plan (his final word):\n{}\n",
                    blockers::record_text(&self.db, step, &owner)?
                ));
            }
            let asked = self.ask_judge(Some(step), "agent_question", &ask, &evidence, &question)?;
            let a = match asked {
                Ok(a) => a,
                // Stopped or paused while the run waited for the judge (it never goes on without it): the session
                // keeps its question, asked again when the step goes on.
                Err(_) => return Ok((Answered::Halted, cost)),
            };
            cost += a.cost;
            self.line(
                Some(step.id),
                JUDGE_ANSWERED_EVENT,
                &format!("step {}: \"{question}\": {}", step.number, a.verdict.line()),
                json!({"given": true, "kind": kind, "question": question, "verdict": a.verdict.kind(), "by": a.by,
                       "cost": a.cost, "entry": a.entry}),
            )?;
            match a.verdict {
                Verdict::Decided { answer, why, rests_on } => {
                    let mut l = format!("The plan's judge answers your question (\"{question}\"): {answer}");
                    if !why.is_empty() {
                        l.push_str(&format!("\nWhy: {why}"));
                    }
                    if !rests_on.is_empty() {
                        l.push_str(&format!("\nIt rests on: {rests_on}"));
                    }
                    said.push(l);
                }
                Verdict::Report { line } | Verdict::LeaveOpen { line } => {
                    said.push(format!("The plan's judge answers your question (\"{question}\"): {line}"));
                }
                Verdict::SendBack { what, rests_on } => said.push(format!(
                    "The plan's judge answers your question (\"{question}\"): {what}\nIt rests on: {rests_on}"
                )),
                Verdict::AskOwner { problem, checked: judged, options, recommended } => {
                    // Options make it a decision (the judge's pick first, step 50); without them the owner answers
                    // in words.
                    let kind = if options.is_empty() { "owner_action" } else { "decision" };
                    let detail = if options.is_empty() {
                        json!({"asks": problem})
                    } else {
                        let (options, first) = recommended_first(options, recommended);
                        json!({"options": options, "recommended": first})
                    };
                    let r = blockers::Raise {
                        kind: kind.into(),
                        need: problem,
                        tried: [checked.as_str(), judged.as_str()]
                            .iter()
                            .filter(|s| !s.is_empty())
                            .copied()
                            .collect::<Vec<_>>()
                            .join("; "),
                        detail,
                        by: "judge".into(),
                    };
                    return self.raise_to_owner(step, &r, cost);
                }
            }
        }
        said.push("Go on with the step from here.".into());
        Ok((Answered::GoOn(said.join("\n\n")), cost))
    }

    /// An owner's question from the step, checked against the record first: when the owner already answered it (the
    /// start form's chat, the run chat, an earlier answer, the brief), judged by meaning, the step gets his answer and
    /// goes on, and nothing is asked (Ok, the session's next message). Otherwise, or with no judge's answer that says
    /// so, the step's own blocker goes to the owner as before (Err). None when the run stopped while it waited.
    fn judge_on_record(
        &mut self,
        step: &Step,
        d: &Value,
    ) -> Res<Option<(Result<String, blockers::Raise>, f64)>> {
        let need = text(d, "question");
        let asks = blockers::asks(&d["detail"]);
        let owner = blockers::owner_record(&self.db, self.plan_id)?;
        let ask = format!(
            "The agent of step {} would ask the owner something only he can give; its session waits. Before he is \
             asked: did he already answer it in this plan? Check by meaning, in any language, the record below (his \
             words in the start form's chat and the run chat, his answers to earlier questions, the brief's Design \
             lines, the checks he agreed to) and the case. Answer \"decided\" with his answer as he gave it, and in \
             rests_on where he gave it, only when the record answers the question; never answer it from a default or \
             a guess of your own. Otherwise answer \"ask_owner\": the question goes to him as the agent asked it.",
            step.number
        );
        let mut evidence = format!("What the step needs from the owner: {need}\n");
        if !asks.is_empty() {
            evidence.push_str(&format!("The question it would ask him: {asks}\n"));
        }
        let tried = text(d, "checked");
        if !tried.is_empty() {
            evidence.push_str(&format!("What it already tried: {tried}\n"));
        }
        evidence.push_str(&format!(
            "\nThe record (what the owner already said and settled in this plan):\n{}\n",
            blockers::record_text(&self.db, step, &owner)?
        ));
        let about = if asks.is_empty() {
            need.clone()
        } else {
            asks.clone()
        };
        let Ok(a) = self.ask_judge(Some(step), blockers::ON_RECORD, &ask, &evidence, &about)?
        else {
            return Ok(None);
        };
        self.line(
            Some(step.id),
            JUDGE_ANSWERED_EVENT,
            &format!("step {}: already answered? \"{need}\": {}", step.number, a.verdict.line()),
            json!({"given": true, "kind": blockers::ON_RECORD, "question": need, "verdict": a.verdict.kind(),
                   "by": a.by, "cost": a.cost, "entry": a.entry}),
        )?;
        if let Verdict::Decided {
            answer, rests_on, ..
        } = a.verdict
        {
            self.line(
                Some(step.id),
                blockers::FROM_RECORD_EVENT,
                &format!(
                    "step {}: \"{need}\" was answered from the record, not asked: {answer}",
                    step.number
                ),
                json!({"question": need, "answer": answer, "rests_on": rests_on}),
            )?;
            let mut l = format!("The owner already answered this (\"{need}\"): {answer}");
            if !rests_on.is_empty() {
                l.push_str(&format!("\nWhere he said it: {rests_on}"));
            }
            l.push_str(
                "\nThis is the owner's final word: use it as he gave it and do not ask him again.",
            );
            return Ok(Some((Ok(l), a.cost)));
        }
        let r = blockers::Raise {
            kind: text(d, "blocked_kind"),
            need,
            tried,
            detail: d["detail"].clone(),
            by: "agent".into(),
        };
        Ok(Some((Err(r), a.cost)))
    }

    /// Step 49b: a command part the gate cannot read, asked by the step's agent. The judge's "allow" is a grant by the
    /// judge for this step (the session sees it at once); another answer goes to the agent as words (Ok). What the
    /// judge cannot settle, or no answer, is the grant blocker the owner was asked before (Err), and the step waits.
    fn judge_grant(
        &mut self,
        step: &Step,
        d: &Value,
    ) -> Res<Option<(Result<String, blockers::Raise>, f64)>> {
        let need = text(d, "question");
        let why = text(d, "checked");
        let target = text(&d["detail"], "target");
        let ask = format!(
            "The agent of step {} wants to run a command part the runner's gate cannot read, on this machine. \
             Answer \"decided\" with the answer exactly \"allow\" when running it here is safe and within the plan \
             (it reaches no other machine, sends nothing, spends no money, touches no account or secret, and harms \
             nothing outside the project); \"decided\" with what to do instead when it should not run; \
             \"ask_owner\" only when only the owner can say.",
            step.number
        );
        let evidence = format!("The command part: {target}\nWhy the step needs it: {why}\n");
        let about = format!("may it run {target} on this machine");
        let Ok(asked) = self.ask_judge(Some(step), GRANT_PROGRAM, &ask, &evidence, &about)? else {
            return Ok(None);
        };
        let (tried, cost) = {
            let a = asked;
            {
                self.line(
                    Some(step.id),
                    JUDGE_ANSWERED_EVENT,
                    &format!("step {}: may `{target}` run? {}", step.number, a.verdict.line()),
                    json!({"given": true, "kind": GRANT_PROGRAM, "question": need, "verdict": a.verdict.kind(),
                           "by": a.by, "cost": a.cost, "entry": a.entry}),
                )?;
                match a.verdict {
                    Verdict::Decided {
                        answer,
                        why: jwhy,
                        rests_on,
                    } => {
                        let allow = answer
                            .trim()
                            .trim_matches(|c: char| !c.is_alphanumeric())
                            .eq_ignore_ascii_case("allow");
                        if allow {
                            self.judge_allows(step, d, &target, &jwhy)?;
                            return Ok(Some((
                                Ok(format!(
                                    "The plan's judge allowed `{target}` for this step{}. Run it now.",
                                    if jwhy.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" ({jwhy})")
                                    }
                                )),
                                a.cost,
                            )));
                        }
                        let mut l = format!(
                            "The plan's judge answers your request to run `{target}`: {answer}"
                        );
                        if !jwhy.is_empty() {
                            l.push_str(&format!("\nWhy: {jwhy}"));
                        }
                        if !rests_on.is_empty() {
                            l.push_str(&format!("\nIt rests on: {rests_on}"));
                        }
                        return Ok(Some((Ok(l), a.cost)));
                    }
                    Verdict::Report { line }
                    | Verdict::LeaveOpen { line }
                    | Verdict::SendBack { what: line, .. } => {
                        return Ok(Some((
                            Ok(format!(
                                "The plan's judge answers your request to run `{target}`: {line}"
                            )),
                            a.cost,
                        )));
                    }
                    Verdict::AskOwner { checked, .. } => (checked, a.cost),
                }
            }
        };
        // As before the judge: the grant is asked once in the owner's Inbox, and the step waits for it.
        let r = blockers::Raise {
            kind: "grant".into(),
            need,
            tried: [why.as_str(), tried.as_str()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("; "),
            detail: d["detail"].clone(),
            by: "agent".into(),
        };
        Ok(Some((Err(r), cost)))
    }

    /// The judge's "allow": a grant by the judge for this step, one per part, seen at once by the waiting session.
    fn judge_allows(&mut self, step: &Step, d: &Value, target: &str, why: &str) -> Res<()> {
        let sid = text(d, "session_id");
        for part in target.split("; ").map(str::trim).filter(|p| !p.is_empty()) {
            let g = db::grant_add(
                &self.db,
                self.plan_id,
                &NewGrant {
                    step_id: Some(step.id),
                    target_kind: "program",
                    target: part,
                    action: "run",
                    granted_by: "judge",
                    why,
                },
            )?;
            if !sid.is_empty() {
                grants::session_add_grant(&sid, g);
            }
        }
        Ok(())
    }

    /// Step 50: the owner settled the judge's consultation this step was set aside on (since it last started, before
    /// `mark`): the session that waited and the owner's final word for it. None when there is none, or no session.
    pub(super) fn settled_start(
        &mut self,
        step: &Step,
        mark: i64,
    ) -> Res<Option<(String, String)>> {
        let events: Vec<db::Event> = db::timeline(&self.db, self.plan_id, 0)?
            .into_iter()
            .filter(|e| e.step_id == Some(step.id) && e.id <= mark)
            .collect();
        let started = events
            .iter()
            .filter(|e| e.event == "step_started")
            .map(|e| e.id)
            .max()
            .unwrap_or(0);
        let Some(settled) = events
            .iter()
            .rev()
            .find(|e| e.event == blockers::JUDGE_SETTLED_EVENT && e.id > started)
        else {
            return Ok(None);
        };
        let Some(sid) = db::own_attempts(&self.db, step.id)?
            .into_iter()
            .rev()
            .find(|a| a.outcome == "blocked")
            .map(|a| a.session_id)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        let instruction = text(&settled.data, "instruction");
        self.line(
            Some(step.id),
            JUDGE_ANSWERED_EVENT,
            &format!("step {}: its session goes on with the owner's final word", step.number),
            json!({"given": true, "kind": "settled", "blocker_id": settled.data["blocker_id"], "session_id": sid}),
        )?;
        Ok(Some((sid, instruction)))
    }

    /// Raises a question to the owner as a blocker (one Inbox item); the step waits for the answer.
    fn raise_to_owner(
        &mut self,
        step: &Step,
        r: &blockers::Raise,
        cost: f64,
    ) -> Res<(Answered, f64)> {
        let open = blockers::open_copy(&self.db, step, r)?;
        let b = match open {
            Some(old) => blockers::renew(&self.db, old.id, Some(&self.cfg.run_id), r)?,
            None => blockers::raise(&self.db, step, Some(&self.cfg.run_id), r)?,
        };
        self.line(
            Some(step.id),
            "step_blocked",
            &format!(
                "{}: {} (brought to the owner by the {})",
                r.kind, r.need, r.by
            ),
            json!({"blocker_id": b.id, "tried": r.tried, "by": r.by}),
        )?;
        self.merge_blockers()?;
        self.sync_blockers()?;
        Ok((
            Answered::Owner(format!("blocked ({}): {}", r.kind, r.need)),
            cost,
        ))
    }
}
