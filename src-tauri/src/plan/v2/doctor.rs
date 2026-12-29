//! The doctor (docs/RUNNER-V2.md section 6 and 10b; PLAN-RUNNER-V2 step 16). When fresh eyes also stop moving, the
//! strongest model reads the step's timeline, every attempt, the failures and the diff, and finds the root cause with a
//! fixed method: reproduce the failure, narrow it down, state a hypothesis, test it with added logging or a probe, then
//! fix the root cause and add a regression test.
//!
//! A model suggests, only proof decides. The doctor writes its diagnosis with `diagnosis_write`, and the runner checks
//! the evidence itself before it takes it: it runs the reproduce command (under the step's gate) and the failure must
//! show; it runs the hypothesis's test and its output must show what the doctor said it would. A diagnosis without that
//! evidence is rejected, and until one is taken the runner checks nothing (`step_ready` waits). A new approach is
//! compared by code with the tried list and with every earlier diagnosis, so the same idea is never handed out twice.
//!
//! The doctor decides one of: (a) a specific new approach, which it then works itself; (b) split the step into
//! sub-steps, (c) the check itself is wrong, both as a plan change that waits for the owner's confirm (`change.rs`);
//! (d) truly needs the owner: a `stuck` blocker with the doctor's reasons; (e) cannot be done in this plan: set aside
//! with the diagnosis. The doctor is called again whenever its last approach also stops moving, and sees every earlier
//! diagnosis. The loop ends when the step is done, when only the owner can unblock it, or when it can't be done as
//! written; it never ends because a counter ran out.

use super::change::{self, Change, NewCheck, PlanChange, SubStep};
use super::checks::{self, Env};
use super::db::{self, Blocker, Event, Res, Step};
use super::grants::{Decision, Gate};
use super::{blockers, loopguard};
use crate::store::Db;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// The runner called the doctor for a step.
pub const CALLED_EVENT: &str = "doctor_called";
/// A diagnosis the runner took (its evidence held).
pub const DIAGNOSIS_EVENT: &str = "diagnosis";
/// A diagnosis the runner rejected, with what was missing.
pub const REJECTED_EVENT: &str = "diagnosis_rejected";
/// The doctor's decisions (section 6, a-e).
pub const DECISIONS: &[&str] = &["approach", "split", "check_wrong", "owner", "cannot"];
/// The answers a `stuck` blocker offers (section 8).
pub const STUCK_ANSWERS: &[&str] = &["retry with my note", "change the step", "skip"];
/// The words that open the doctor's first message.
pub const PROMPT_MARK: &str = "You are the doctor for step";

const OUTPUT_KEPT: usize = 1500;

/// A diagnosis with its evidence, as the runner checked it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Diagnosis {
    /// The command that shows the failure, and what it printed when the runner ran it.
    pub reproduce: String,
    #[serde(default)]
    pub shows: String,
    #[serde(default)]
    pub reproduce_output: String,
    /// Where the cause is (file, function, line, the smallest case).
    pub narrowed: String,
    pub hypothesis: String,
    /// The probe that tests the hypothesis, what it should print when the hypothesis holds, what it printed.
    pub test: String,
    pub expect: String,
    #[serde(default)]
    pub test_output: String,
    #[serde(default)]
    pub confirmed: bool,
    pub decision: String,
    #[serde(default)]
    pub approach: String,
    #[serde(default)]
    pub sub_steps: Vec<SubStep>,
    #[serde(default)]
    pub check_id: Option<i64>,
    #[serde(default)]
    pub check_why: String,
    /// check_wrong: the fault in short, general enough to name the same fault on another check.
    #[serde(default)]
    pub check_fault: String,
    #[serde(default)]
    pub replace: Option<NewCheck>,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub answers: Vec<String>,
    #[serde(default)]
    pub reasons: String,
    #[serde(default)]
    pub session_id: String,
}

impl Diagnosis {
    /// One line: the hypothesis and its evidence.
    pub fn summary(&self) -> String {
        let tested = if self.confirmed {
            "confirmed"
        } else {
            "not confirmed"
        };
        format!(
            "{} (reproduced with `{}`; narrowed to {}; tested with `{}`: {tested})",
            self.hypothesis, self.reproduce, self.narrowed, self.test
        )
    }

    /// The decision in words.
    pub fn decided(&self) -> String {
        match self.decision.as_str() {
            "approach" => format!("a new approach: {}", self.approach),
            "split" => {
                let titles: Vec<&str> = self.sub_steps.iter().map(|s| s.title.as_str()).collect();
                format!("split into sub-steps: {}", titles.join("; "))
            }
            "check_wrong" => format!("the check itself is wrong: {}", self.check_why),
            "owner" => format!("needs the owner: {}", self.question),
            _ => format!("cannot be done in this plan: {}", self.reasons),
        }
    }
}

fn text(args: &Value, k: &str) -> String {
    match &args[k] {
        Value::String(t) => t.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

fn list(args: &Value, k: &str) -> Vec<String> {
    match &args[k] {
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Value::String(s) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => Vec::new(),
    }
}

fn new_check(v: &Value) -> NewCheck {
    NewCheck {
        kind: text(v, "kind"),
        spec: if v["spec"].is_object() {
            v["spec"].clone()
        } else {
            json!({})
        },
    }
}

/// Reads a diagnosis from the tool's arguments, with what is missing from it (nothing is run yet).
pub fn parse(args: &Value) -> (Diagnosis, Vec<String>) {
    let mut d = Diagnosis {
        reproduce: text(args, "reproduce"),
        shows: text(args, "shows"),
        narrowed: text(args, "narrowed"),
        hypothesis: text(args, "hypothesis"),
        test: text(args, "test"),
        expect: text(args, "expect"),
        decision: text(args, "decision"),
        approach: text(args, "approach"),
        check_id: args["check_id"].as_i64(),
        check_why: text(args, "check_why"),
        check_fault: text(args, "check_fault"),
        replace: args["replace"]
            .is_object()
            .then(|| new_check(&args["replace"])),
        question: text(args, "question"),
        answers: list(args, "answers"),
        reasons: text(args, "reasons"),
        ..Default::default()
    };
    d.sub_steps = args["sub_steps"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| SubStep {
                    number: String::new(),
                    title: text(s, "title"),
                    goal: text(s, "goal"),
                    requirements: list(s, "requirements"),
                    needs: list(s, "needs"),
                    checks: s["checks"]
                        .as_array()
                        .map(|c| c.iter().map(new_check).collect())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();

    let mut missing = Vec::new();
    if d.reproduce.is_empty() {
        missing.push(
            "reproduce: the command that shows the failure (the runner runs it; it must fail)"
                .to_string(),
        );
    }
    if d.narrowed.is_empty() {
        missing.push(
            "narrowed: where the cause is (file, function, the smallest failing case)".into(),
        );
    }
    if d.hypothesis.is_empty() {
        missing.push("hypothesis: the root cause you believe, in a line".into());
    }
    if d.test.is_empty() || d.expect.is_empty() {
        missing.push(
            "test and expect: the probe that tests the hypothesis (added logging, a small script) and the text its output \
             shows when the hypothesis holds (the runner runs it)"
                .into(),
        );
    }
    match d.decision.as_str() {
        "approach" if d.approach.is_empty() => missing.push("approach: the specific new approach, in a line".into()),
        "split" => {
            if d.sub_steps.len() < 2 {
                missing.push("sub_steps: a split names two or more sub-steps, each with its title, goal and checks".into());
            }
            for (i, s) in d.sub_steps.iter().enumerate() {
                if s.title.is_empty() {
                    missing.push(format!("sub_steps[{i}]: a title"));
                }
                if s.checks.is_empty() {
                    missing.push(format!("sub_steps[{i}]: its own checks (each sub-step has its own)"));
                }
                missing.extend(s.checks.iter().filter_map(NewCheck::problem).map(|p| format!("sub_steps[{i}]: {p}")));
            }
        }
        "check_wrong" => {
            if d.check_id.is_none() {
                missing.push("check_id: the check that is wrong".into());
            }
            if d.check_why.is_empty() {
                missing.push("check_why: why the check itself is wrong".into());
            }
            if let Some(p) = d.replace.as_ref().and_then(NewCheck::problem) {
                missing.push(format!("replace: {p}"));
            }
        }
        "owner" if d.question.is_empty() || d.reasons.is_empty() => {
            missing.push("question and reasons: the typed question for the owner and why only the owner can unblock it".into())
        }
        "cannot" if d.reasons.is_empty() => missing.push("reasons: why the step cannot be done in this plan".into()),
        "approach" | "owner" | "cannot" => {}
        _ => missing.push(format!("decision: one of {}", DECISIONS.join(", "))),
    }
    (d, missing)
}

/// Every diagnosis the runner took for a step (every run), oldest first, with its timeline id.
pub fn diagnoses(db: &Db, step: &Step) -> Res<Vec<(i64, Diagnosis)>> {
    Ok(db::timeline(db, step.plan_id, 0)?
        .into_iter()
        .filter(|e| e.step_id == Some(step.id) && e.event == DIAGNOSIS_EVENT)
        .filter_map(|e| serde_json::from_value(e.data).ok().map(|d| (e.id, d)))
        .collect())
}

/// Checks a diagnosis: what it must say, an approach that is new (compared by code with the tried list and every
/// earlier diagnosis), and the evidence the runner sees itself: the reproduce command fails, the test's output shows
/// what was expected. The diagnosis with its outputs, or every problem found.
pub fn examine(
    db: &Db,
    root: &Path,
    vars: &[(String, String)],
    step: &Step,
    args: &Value,
) -> Res<Result<Diagnosis, Vec<String>>> {
    let (mut d, mut problems) = parse(args);
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    if d.decision == "approach" {
        if let Some((tried, why)) = loopguard::refusal(db, step, &d.approach)? {
            let failed = if why.is_empty() {
                String::new()
            } else {
                format!(" (it failed: {why})")
            };
            problems.push(format!("approach: \"{}\" is already in the tried list as \"{tried}\"{failed}; name one not tried", d.approach));
        }
        for (_, earlier) in diagnoses(db, step)? {
            if !earlier.approach.is_empty()
                && loopguard::same_approach(&d.approach, &earlier.approach)
            {
                problems.push(format!(
                    "approach: an earlier diagnosis already gave \"{}\" (hypothesis: {}); the same idea is not handed out twice",
                    earlier.approach, earlier.hypothesis
                ));
            }
        }
    }
    if d.decision == "check_wrong"
        && let Some(id) = d.check_id
        && !db::checks(db, step.plan_id, Some(step.id))?
            .iter()
            .any(|c| c.id == id)
    {
        problems.push(format!("check_id: {id} is not one of this step's checks"));
    }
    if !problems.is_empty() {
        return Ok(Err(problems));
    }

    // The evidence: both commands under the step's gate, run by the runner itself.
    let plan = db::plan_get(db, step.plan_id)?;
    let mut gate = Gate::for_step(
        db,
        step.plan_id,
        Some(step.id),
        root,
        &root.join(&plan.file),
    )?;
    for (what, cmd) in [("reproduce", d.reproduce.clone()), ("test", d.test.clone())] {
        let said = gate.command(&cmd, None);
        if !matches!(said, Decision::Allow(_)) {
            problems.push(format!(
                "{what}: the runner cannot run `{cmd}` ({}); use a command inside the grants",
                said.message()
            ));
        }
    }
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    let mut env = Env::new(root);
    env.vars = vars.to_vec();
    let run = |env: &mut Env, cmd: &str| checks::run_spec("command", &json!({"command": cmd}), env);
    let r = run(&mut env, &d.reproduce);
    d.reproduce_output = checks::hide(&checks::tail(&r.output, OUTPUT_KEPT), vars);
    if r.ok != Some(false) {
        problems.push(format!(
            "reproduce: `{}` passed when the runner ran it, so it does not show the failure; reproduce it first",
            d.reproduce
        ));
    } else if !d.shows.is_empty() && !r.output.contains(&d.shows) {
        problems.push(format!(
            "reproduce: `{}` failed but its output does not show \"{}\"",
            d.reproduce, d.shows
        ));
    }
    let t = run(&mut env, &d.test);
    d.test_output = checks::hide(&checks::tail(&t.output, OUTPUT_KEPT), vars);
    d.confirmed = t.output.contains(&d.expect);
    // Only "cannot be done" may stand on a hypothesis its test did not confirm: with no untried approach backed by a
    // confirmed hypothesis, the step stops there.
    if !d.confirmed && d.decision != "cannot" {
        problems.push(format!(
            "test: the hypothesis is not confirmed: the output of `{}` does not show \"{}\"; test it before deciding (or \
             decide cannot, with your reasons)",
            d.test, d.expect
        ));
    }
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    Ok(Ok(d))
}

fn of_run(db: &Db, run_id: &str, step_id: i64) -> Res<Vec<Event>> {
    Ok(db::timeline_of_run(db, run_id)?
        .into_iter()
        .filter(|e| e.step_id == Some(step_id))
        .collect())
}

/// The doctor works the step in this run.
pub fn in_stage(db: &Db, run_id: &str, step_id: i64) -> Res<bool> {
    Ok(of_run(db, run_id, step_id)?
        .iter()
        .any(|e| e.event == CALLED_EVENT))
}

/// The doctor was called in this run and has no diagnosis taken since: the runner checks nothing yet.
pub fn diagnosis_due(db: &Db, run_id: &str, step_id: i64) -> Res<bool> {
    let events = of_run(db, run_id, step_id)?;
    let Some(at) = events.iter().rposition(|e| e.event == CALLED_EVENT) else {
        return Ok(false);
    };
    Ok(!events[at..].iter().any(|e| e.event == DIAGNOSIS_EVENT))
}

/// The newest diagnosis taken in this run for the step, with its timeline id.
pub fn newest(db: &Db, run_id: &str, step_id: i64) -> Res<Option<(i64, Diagnosis)>> {
    Ok(of_run(db, run_id, step_id)?
        .into_iter()
        .rev()
        .find(|e| e.event == DIAGNOSIS_EVENT)
        .and_then(|e| serde_json::from_value(e.data).ok().map(|d| (e.id, d))))
}

/// The rejections in a turn's events (the problems, joined).
pub fn rejections(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter(|e| e.event == REJECTED_EVENT)
        .map(|e| e.reason.clone())
        .collect()
}

/// The diff since the step started, as the doctor reads it.
pub struct Diff {
    pub lines: Vec<String>,
    pub text: String,
}

fn attempt_line(a: &db::Attempt) -> String {
    let approach = if a.approach.is_empty() {
        String::new()
    } else {
        format!(", approach \"{}\"", a.approach)
    };
    let after = a.checks_after.map_or("?".to_string(), |n| n.to_string());
    let fp = if a.fingerprint.is_empty() {
        String::new()
    } else {
        format!(
            ", fingerprint {}",
            &a.fingerprint[..a.fingerprint.len().min(16)]
        )
    };
    format!(
        "- try {} (run {}, {}, session {}){approach}: {}; checks passing {} → {after}{fp}",
        a.try_no,
        a.run_id,
        a.model,
        if a.session_id.is_empty() {
            "-"
        } else {
            &a.session_id
        },
        if a.outcome.is_empty() {
            "unfinished"
        } else {
            &a.outcome
        },
        a.checks_before
    )
}

/// An earlier diagnosis as the doctor reads it.
pub fn diagnosis_lines(d: &Diagnosis) -> Vec<String> {
    let mut l = vec![
        format!("- Hypothesis: {}", d.hypothesis),
        format!("  Narrowed to: {}", d.narrowed),
        format!(
            "  Reproduced with `{}`: {}",
            d.reproduce,
            checks::tail(&d.reproduce_output, 300).replace('\n', " ")
        ),
        format!(
            "  Tested with `{}` (expected \"{}\"): {}",
            d.test,
            d.expect,
            if d.confirmed {
                "confirmed"
            } else {
                "not confirmed"
            }
        ),
        format!("  Decided: {}", d.decided()),
    ];
    l.retain(|x| !x.trim().is_empty());
    l
}

/// The doctor's first message: why it was called, the packet, the step's timeline, every attempt, the last failures,
/// the diff, every earlier diagnosis, the tried list, the method and the decisions.
pub fn prompt(
    db: &Db,
    step: &Step,
    why: &str,
    packet: &str,
    diff: &Diff,
    plan_file: &str,
) -> Res<String> {
    let events: Vec<Event> = db::timeline(db, step.plan_id, 0)?
        .into_iter()
        .filter(|e| e.step_id == Some(step.id))
        .collect();
    let timeline: Vec<String> = events
        .iter()
        .map(|e| {
            format!(
                "- [{}] {} {}: {}",
                e.run_id.as_deref().unwrap_or("-"),
                e.actor,
                e.event,
                e.reason
            )
        })
        .collect();
    let attempts: Vec<String> = db::attempts(db, step.id)?
        .iter()
        .map(attempt_line)
        .collect();
    let failures: Vec<String> = events
        .iter()
        .rev()
        .find(|e| e.event == "not_yet")
        .and_then(|e| e.data["failures"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| f.as_str().map(|s| format!("- {s}")))
        .collect();
    let earlier: Vec<String> = diagnoses(db, step)?
        .iter()
        .flat_map(|(_, d)| diagnosis_lines(d))
        .collect();
    let mut tried: Vec<String> = loopguard::approaches(db, step)?
        .into_iter()
        .map(|(a, w)| {
            if w.is_empty() {
                format!("- {a}")
            } else {
                format!("- {a}: {w}")
            }
        })
        .collect();
    tried.extend(
        loopguard::tried(db, step)?
            .iter()
            .map(|t| format!("- (failed try) {}", t.line())),
    );
    let none = |v: &[String], empty: &str| {
        if v.is_empty() {
            empty.to_string()
        } else {
            v.join("\n")
        }
    };
    let file = if plan_file.is_empty() {
        String::new()
    } else {
        format!(" Do not edit {plan_file}: it is the plan's view and only the runner writes it.")
    };
    Ok(format!(
        "({PROMPT_MARK} {} (\"{}\"). It stopped moving after fresh eyes too: {why}. You find the root cause and decide \
         what happens next. You are the strongest model the run has; you work in a new session with the runner's \
         tools.)\n\n{packet}\n\n## The step's timeline (every run)\n{}\n\n## Every attempt\n{}\n\n## The last failures\n{}\
         \n\n## The diff since the step started\n{}\n{}\n## Earlier diagnoses (do not give the same idea again)\n{}\n\n\
         ## Approaches already tried, and why each failed\n{}\n\n\
         ## The method (fixed)\n\
         1. Reproduce: find a command that shows the failure. The runner runs it itself and it must fail.\n\
         2. Narrow it down: the file, the function, the smallest failing case.\n\
         3. Hypothesis: the root cause, in a line.\n\
         4. Test it: added logging or a probe (a small script, a print), and the text its output shows when the \
         hypothesis holds. The runner runs it itself and the output must show that text.\n\
         5. Decide one of, and write it with diagnosis_write together with the evidence above:\n\
         - approach: a specific new approach grounded in the confirmed hypothesis (compared by code with the tried \
         list and the earlier diagnoses; a repeat is rejected). Then you fix the root cause yourself, add a regression \
         test, and call step_ready.\n\
         - split: the step is bigger than one line of work; name the sub-steps, each with its goal and its own checks. \
         It becomes a plan change that waits for the owner's confirm.\n\
         - check_wrong: the check itself is wrong (check_id, check_why, check_fault: the fault in a few words that \
         would name the same fault on another check, and replace with the right check, or none to remove it). It becomes a plan change that waits for the owner's confirm.\n\
         - owner: only the owner can unblock it (a secret, money, an action outside the plan's world that can't be \
         undone, or breaking the agreed design): the question and your reasons.\n\
         - cannot: it cannot be done in this plan, with your reasons.\n\n\
         A diagnosis without evidence is rejected, and the runner checks nothing (step_ready waits) until one is \
         taken: test the hypothesis before you try a fix.{file}",
        step.number,
        step.title,
        checks::tail(&none(&timeline, "(nothing yet)"), 12_000),
        none(&attempts, "(none)"),
        checks::tail(&none(&failures, "(none recorded)"), 6_000),
        none(
            &diff
                .lines
                .iter()
                .map(|l| format!("- {l}"))
                .collect::<Vec<_>>(),
            "(no files changed)"
        ),
        if diff.text.trim().is_empty() {
            String::new()
        } else {
            format!("\n{}\n", checks::tail(&diff.text, 8_000))
        },
        none(&earlier, "(none: this is the first diagnosis)"),
        none(&tried, "(none named)"),
    ))
}

/// The doctor ended a turn with no diagnosis taken: what was rejected (if anything), and the rule.
pub fn send_back(rejected: &[String]) -> String {
    if rejected.is_empty() {
        return "(Jagnar: write your diagnosis with diagnosis_write before anything else: the reproduce command, where \
                you narrowed it to, the hypothesis, its test and what the test shows, and your decision. The runner \
                checks the evidence itself and checks nothing else until a diagnosis is taken.)"
            .into();
    }
    format!(
        "(Jagnar: the runner rejected your diagnosis: {}. A diagnosis needs evidence the runner sees itself. Put that \
         right and write it again with diagnosis_write; if you find no approach backed by a confirmed hypothesis, \
         decide cannot (or owner) with your reasons.)",
        rejected.last().map(String::as_str).unwrap_or("")
    )
}

/// After a diagnosis with a new approach: the doctor works it through.
pub fn go_on(d: &Diagnosis) -> String {
    format!(
        "(Jagnar: your diagnosis is taken: {}. Now fix the root cause with your approach ({}), add a regression test \
         that fails without the fix, and call step_ready with each claim and its proof.)",
        d.hypothesis, d.approach
    )
}

/// Decision (d): a typed `stuck` question for the owner with what was tried and the doctor's diagnosis. The step is
/// set aside; the run goes on.
pub fn ask_owner(db: &Db, run_id: Option<&str>, step: &Step, d: &Diagnosis) -> Res<Blocker> {
    let tried: Vec<String> = loopguard::approaches(db, step)?
        .into_iter()
        .map(|(a, _)| a)
        .collect();
    let said = format!(
        "Tried: {}. The doctor's diagnosis: {}. Why only you: {}",
        if tried.is_empty() {
            "(no approach named)".to_string()
        } else {
            tried.join("; ")
        },
        d.summary(),
        d.reasons
    );
    // A stuck blocker offers its typed answers (`blockers::answers`); the doctor's own are kept as suggestions.
    let detail = if d.answers.is_empty() {
        json!({})
    } else {
        json!({"suggested": d.answers})
    };
    let raise = blockers::Raise {
        kind: "stuck".into(),
        need: d.question.clone(),
        tried: said,
        detail,
        by: "doctor".into(),
    };
    blockers::raise(db, step, run_id, &raise)
}

/// Decisions (b) and (c): the plan change, proposed for the owner's confirm.
pub fn propose(db: &Db, run_id: &str, step: &Step, d: &Diagnosis) -> Res<PlanChange> {
    let c = match d.decision.as_str() {
        "split" => Change::Split {
            sub_steps: d.sub_steps.clone(),
        },
        _ => Change::Check {
            check_id: d.check_id.unwrap_or(0),
            why: d.check_why.clone(),
            replace: d.replace.clone(),
            // No fault given: its why stands for it.
            fault: if d.check_fault.is_empty() {
                d.check_why.clone()
            } else {
                d.check_fault.clone()
            },
        },
    };
    change::propose(db, step, Some(run_id), "doctor", &d.summary(), c)
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
