//! The structured handover (docs/RUNNER-V2.md section 7; PLAN-RUNNER-V2 step 14). A step may use any number of
//! sessions; each new one must pick up exactly where the last one stopped.
//!
//! It builds on the chat's existing handover (24s/24p): the same trigger (the context of the session's last model
//! call passes the run's handover limit, `turn.rs`), the same "finish the edit in hand, start nothing new" request and
//! the same "check what it calls done" resume. What it adds:
//!
//! - the agent writes the eight parts with `handover_write` instead of a free-text note;
//! - the runner adds what it knows for certain: the check results now, the diff so far, the grants, the facts, and
//!   the attempts' failure fingerprints under "Tried and failed";
//! - a small model compares the handover with the diff and the checks; one that claims work the diff doesn't show,
//!   contradicts the brief or has no "Next action" goes back to the session that wrote it, with the gap named;
//! - the new session starts with, in order: brief → step contract → handover → facts → check results → grants.
//!
//! No count limits: a step hands over as often as its context fills up.

use super::checks::{self, Outcome};
use super::db::{self, Check, Res, Step};
use super::redproof::Changed;
use super::tools::HANDOVER_PARTS;
use super::view::check_words;
use crate::plan::env::{MemoryUse, PlannerAsk, RunEnv, ask_planner_in};
use crate::plan::turn::TurnSetup;
use crate::store::Db;
use serde_json::{Value, json};

/// The context size (tokens) at which a step's session hands over, unless the run sets another.
pub const LIMIT_DEFAULT: u64 = crate::plan::guidance::HANDOVER_DEFAULT;

/// What each of the eight parts holds (the request to the agent and the tool's descriptions).
pub const PART_HINTS: &[(&str, &str)] = &[
    (
        "goal_check",
        "the step's goal in your own words, and how the work so far serves it",
    ),
    (
        "done_so_far",
        "what is finished, with the files and the checks that prove it",
    ),
    (
        "in_progress",
        "the exact thing being done when you stopped (file, function, command)",
    ),
    (
        "decisions",
        "choices made and why, so the next session doesn't undo them",
    ),
    ("tried_and_failed", "each approach that failed and why"),
    ("traps", "things that look right but are wrong here"),
    ("next_action", "the very next thing to do"),
    ("open_questions", "anything not yet clear"),
];

/// The runner's own line in the step's chat that says a handover is due (sent into the running turn).
pub const REQUEST_MARK: &str = "(Jagnar: this session's context is now about";

/// The system line for the small model that checks a handover.
pub const CHECK_SYSTEM: &str = "You check a coding agent's handover against what the runner knows for certain. Answer with JSON only.";

pub fn hint(key: &str) -> &'static str {
    PART_HINTS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("", |(_, h)| h)
}

fn label(key: &str) -> &'static str {
    HANDOVER_PARTS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("", |(_, l)| l)
}

/// A part of a handover's body as text (a list is joined line by line).
pub fn part(body: &Value, key: &str) -> String {
    match &body[key] {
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

/// What the step's agent is told when the owner pauses the run in its turn (runner v2 has no step log: the session
/// writes its handover, and Resume goes on from it in a new session). STABLE-FLOWS 0.1.86, Mac: with no request at
/// all, a paused step went on to its end, through its checks and another fix round.
pub fn pause_request() -> String {
    let parts: Vec<String> = HANDOVER_PARTS
        .iter()
        .map(|(k, l)| format!("{l}: {}", hint(k)))
        .collect();
    format!(
        "(Jagnar: the owner pauses the run now. Finish only the edit you are making so no file is left half-written; \
         do not start anything new. Then write the handover with handover_write, so Resume can go on without \
         guessing: {}. Do not call step_ready unless the step is done. Then stop and answer \"Paused\".)",
        parts.join("; ")
    )
}

/// What the step's agent is told at the owner's first Stop (mid-turn, or after its turn ended): as a pause, the edit in
/// hand ends and the handover is written, so the next run can go on without guessing.
pub fn stop_request() -> String {
    let parts: Vec<String> = HANDOVER_PARTS
        .iter()
        .map(|(k, l)| format!("{l}: {}", hint(k)))
        .collect();
    format!(
        "(Jagnar: the owner stops the run now. Finish only the edit you are making so no file is left half-written; \
         do not start anything new. Then write the handover with handover_write, so the next run can go on without \
         guessing: {}. Do not call step_ready unless the step is done. Then stop and answer \"Stopped\".)",
        parts.join("; ")
    )
}

/// The first message when the step's own session goes on after its try was cut (`why`: "was paused", "was stopped",
/// ...): the session still has its whole conversation, so it is told only that the run goes on.
pub fn own_session_prompt(step: &Step, why: &str, failed: &[String]) -> String {
    let failed = if failed.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nWhat the runner found after your last step_ready (not done yet):\n{}",
            failed
                .iter()
                .map(|f| format!("- {f}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    format!(
        "(Jagnar: the run {why} while you worked on step {}, and it now goes on in this same session. Go on from \
         where you stopped; the handover you wrote, if any, is in step_get. Files may have changed meanwhile, so \
         check the file you were editing before you edit it again. When you think the step is done, finish with \
         step_ready, giving each claim and its proof.){failed}",
        step.number
    )
}

/// The first message of a new session for a step whose earlier session cannot go on (its conversation is gone) and
/// left no handover: the packet, the runner's record (the diff since the step started, the failed tries, the checks)
/// and the end of the earlier session's own words, so it goes on from all that is known instead of starting over.
pub fn lost_session_prompt(
    step: &Step,
    packet: &str,
    record: &Record,
    history: &[String],
    plan_file: &str,
) -> String {
    let mut known = String::new();
    let mut section = |title: &str, lines: &[String]| {
        if !lines.is_empty() {
            known.push_str(&format!("\n\n## {title}\n"));
            for l in lines {
                known.push_str(&format!("- {l}\n"));
            }
        }
    };
    section(
        "Changed so far (the runner's diff since the step started)",
        &record.diff,
    );
    section("Tried and failed (the runner's record)", &record.tried);
    section("Checks now", &record.checks);
    section("The earlier session's last words (oldest first)", history);
    let file = if plan_file.is_empty() {
        String::new()
    } else {
        format!(" Do not edit {plan_file}: it is the plan's view and only the runner writes it.")
    };
    format!(
        "(Jagnar: an earlier session worked on step {} and the run stopped before it wrote a handover; that session \
         cannot go on, so you take over from what the runner knows.)\n\n{packet}{known}\n\nRead the changed files \
         first and find where the work stands: keep what is done and correct, fix what is half-way, do not try again \
         what failed. You have the runner's tools ({}); step_get gives the packet again. When you think the step is \
         done, finish with step_ready, giving each claim and its proof; if your context grows too big, you hand over \
         with handover_write.{file}",
        step.number,
        super::tools::SERVER_NAME
    )
}

/// What the step's agent is told when its context passes the limit (`turn.rs` replaces `{context}` with the size in
/// thousands of tokens). As the chat's handover: finish the edit in hand, start nothing new; then the eight parts.
pub fn request() -> String {
    let parts: Vec<String> = HANDOVER_PARTS
        .iter()
        .map(|(k, l)| format!("{l}: {}", hint(k)))
        .collect();
    format!(
        "{REQUEST_MARK} {{context}}k tokens. A new session takes over this step, so the work stays focused and the \
         cost stays down. Finish the edit you are making so no file is left half-written or broken; do not start \
         anything new. Then write the handover with handover_write, so the new session can go on without guessing: \
         {}. The runner adds the check results, the diff, the grants and the facts, and compares your handover with \
         them. Do not call step_ready unless the step is done. Then stop and answer \"Handed over\".)",
        parts.join("; ")
    )
}

/// A handover that is not right yet goes back to the session that wrote it, with the gap named.
pub fn send_back(gap: &str) -> String {
    format!(
        "(Jagnar: the runner compared your handover with the diff and the check results, and it is not right yet: \
         {gap}. Write it again with handover_write (all eight parts; Next action is the very next thing to do), then \
         stop and answer \"Handed over\".)"
    )
}

/// The new session's first message: the packet (brief → contract → handover → facts → checks → grants) and how to go
/// on, as the chat's resume says it: check what the note calls done, then go on from where it stopped.
pub fn resume_prompt(
    step: &Step,
    why: &str,
    packet: &str,
    plan_file: &str,
    gap: Option<&str>,
) -> String {
    let warn = gap.map_or(String::new(), |g| {
        format!(" The runner found a gap in this handover that its session did not put right: {g}. Check that part yourself before relying on it.")
    });
    let file = if plan_file.is_empty() {
        String::new()
    } else {
        format!(" Do not edit {plan_file}: it is the plan's view and only the runner writes it.")
    };
    format!(
        "(Jagnar: an earlier session worked on step {} and handed it over to you ({why}). The runner checked \
         its handover against the diff and the check results.{warn})\n\n{packet}\n\nGo on from \
         the handover's Next action: it is your first move. Where it depends on what Done so far calls done, check \
         that it really is (fix it if not); do not redo what is done and correct. Keep its Decisions, do not try again \
         what Tried and failed lists, mind its Traps. You have the runner's tools ({}); step_get gives this again. \
         When you think the step is done, finish with step_ready, giving each claim and its proof; if your context \
         grows too big, you hand over the same way.{file}",
        step.number,
        super::tools::SERVER_NAME
    )
}

/// What the runner knows for certain at a handover (kept with it as `runner`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// The step's check results now.
    pub checks: Vec<String>,
    /// The diff since the step started: one line per file.
    pub diff: Vec<String>,
    pub grants: Vec<String>,
    pub facts: Vec<String>,
    /// The step's failed tries as the runner saw them (`loopguard::tried`: approach, stage, first error, fingerprint).
    pub tried: Vec<String>,
}

impl Record {
    pub fn to_json(&self) -> Value {
        json!({"checks": self.checks, "diff": self.diff, "grants": self.grants, "facts": self.facts, "tried": self.tried})
    }

    pub fn from_json(v: &Value) -> Record {
        let list = |k: &str| -> Vec<String> {
            v[k].as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        Record {
            checks: list("checks"),
            diff: list("diff"),
            grants: list("grants"),
            facts: list("facts"),
            tried: list("tried"),
        }
    }
}

/// A check's result in words ("check 3 (1.txt contains done) passed, 12 tests ran, 0 failed").
pub fn outcome_words(c: &Check, o: &Outcome) -> String {
    let count = o
        .count
        .map(|(ran, failed)| format!(", {ran} tests ran, {failed} failed"))
        .unwrap_or_default();
    let verdict = match o.ok {
        Some(true) => "passed",
        Some(false) => "failed",
        None => "not a pass or fail",
    };
    format!("check {} ({}) {verdict}{count}", c.id, check_words(c))
}

/// One changed file in a line: "changed src/a.rs (+12 -3)".
pub fn diff_line(c: &Changed) -> String {
    let (mut add, mut del) = (0, 0);
    for l in c.diff.lines() {
        if l.starts_with('+') && !l.starts_with("+++") {
            add += 1;
        } else if l.starts_with('-') && !l.starts_with("---") {
            del += 1;
        }
    }
    format!("{} {} (+{add} -{del})", c.kind, c.path)
}

/// The facts a step's sessions are given: every finding, the promises for this step, the owner's words for it and
/// for the whole plan, the choices recorded in this step and the steps it needs (the others are in the plan's index,
/// `index_get decisions`), and the judge's decisions for this step.
fn facts_for(db: &Db, plan_id: i64, step: &Step) -> Res<Vec<String>> {
    let near = super::index::near_steps(db, step)?;
    let mut lines: Vec<String> = db::facts(db, plan_id)?
        .iter()
        .filter(|f| f.kind != "promise" || f.for_step == step.number || f.step_id == Some(step.id))
        .filter(|f| {
            f.kind != super::tools::DECISION_KIND || f.step_id.is_none_or(|id| near.contains(&id))
        })
        .map(|f| match f.kind.as_str() {
            // The live proof of step 42 (Zorin): shown as a plain promise, the owner's fruit answer was doubted by
            // the agent ("it came from a promise fact") and asked for again, four times.
            _ if super::blockers::owner_said(f) => format!(
                "- the owner's own words for step {}, given in the Inbox (settled: use them as they are; never ask \
                 the owner for this again): {}",
                f.for_step, f.text
            ),
            "promise" => format!("- promise for step {}: {}", f.for_step, f.text),
            super::runjudge::OWNER_FACT => format!(
                "- the owner's own words for the whole plan, given in the run chat or the start form's chat (settled: follow them; never ask \
                 the owner for this again): {}",
                f.text
            ),
            k => format!("- {k}: {}", f.text),
        })
        .collect();
    lines.extend(super::index::judge_lines(db, step)?);
    Ok(lines)
}

/// The owner's own words for the step (answers and notes given in the Inbox), for its reviews: a reviewer that does
/// not see them takes an answer only the owner could give for the agent's guess.
pub fn owner_words(db: &Db, step: &Step) -> Res<Vec<String>> {
    Ok(db::facts(db, step.plan_id)?
        .into_iter()
        .filter(super::blockers::owner_said)
        .filter(|f| f.for_step == step.number || f.step_id == Some(step.id))
        .map(|f| f.text)
        .collect())
}

fn grants_for(db: &Db, plan_id: i64, step_id: i64) -> Res<Vec<String>> {
    Ok(db::grants_for(db, plan_id, Some(step_id))?
        .iter()
        .map(|g| format!("- {} {} {}", g.action, g.target_kind, g.target))
        .collect())
}

/// The runner's record at a handover.
pub fn record(
    db: &Db,
    step: &Step,
    results: &[(Check, Outcome)],
    changes: &[Changed],
) -> Res<Record> {
    Ok(Record {
        checks: results.iter().map(|(c, o)| outcome_words(c, o)).collect(),
        diff: changes.iter().map(diff_line).collect(),
        grants: grants_for(db, step.plan_id, step.id)?,
        facts: facts_for(db, step.plan_id, step)?,
        tried: super::loopguard::tried(db, step)?
            .iter()
            .map(super::loopguard::Tried::line)
            .collect(),
    })
}

/// One part of what a session reads first: a key `step_get(section=...)` names it by, its title and its lines.
pub struct Part {
    pub key: &'static str,
    pub title: String,
    pub lines: Vec<String>,
}

/// What a session reads first, always in this order: the brief, the step contract, its slice of the plan's index, the
/// handover so far (the agent's eight parts and the runner's record), the facts, the check results, the grants. A new
/// session after a handover starts with `start` (the core with the handover whole); `step_get` answers `core`.
pub fn packet(db: &Db, step_id: i64) -> Res<String> {
    Ok(join(&parts(db, step_id)?))
}

fn join(parts: &[Part]) -> String {
    let mut out = String::new();
    for p in parts {
        let lines: Vec<&String> = p.lines.iter().filter(|l| !l.trim().is_empty()).collect();
        if !lines.is_empty() {
            out.push_str(&format!("## {}\n", p.title));
            for l in lines {
                out.push_str(&format!("{l}\n"));
            }
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

/// The parts of the packet, in its order.
pub fn parts(db: &Db, step_id: i64) -> Res<Vec<Part>> {
    let step = db::step_get(db, step_id)?;
    let plan = db::plan_get(db, step.plan_id)?;
    let b = &plan.brief;
    let mut out: Vec<Part> = Vec::new();
    let mut section = |key: &'static str, title: &str, lines: Vec<String>| {
        out.push(Part {
            key,
            title: title.to_string(),
            lines: lines.into_iter().filter(|l| !l.trim().is_empty()).collect(),
        });
    };
    section("brief_goal", "Brief: goal", vec![b.goal.clone()]);
    section(
        "brief_done_when",
        "Brief: done when",
        b.done_when.iter().map(|d| format!("- {d}")).collect(),
    );
    section(
        "brief_design",
        "Brief: design (do not route around it)",
        b.design
            .iter()
            .map(|d| format!("- {} (why: {})", d.text, d.why))
            .collect(),
    );
    section(
        "brief_not_doing",
        "Brief: not doing",
        b.not_doing.iter().map(|d| format!("- {d}")).collect(),
    );
    section(
        "brief_constraints",
        "Brief: constraints",
        b.constraints.iter().map(|d| format!("- {d}")).collect(),
    );
    section("step", "This step", contract(&step));
    section(
        "index",
        "Plan index: your files, and what the steps you need added (index_get(section, filter) gives the rest)",
        super::index::slice(db, &step)?,
    );
    if let Some((_, h)) = db::handover_latest(db, step_id)? {
        let rec = Record::from_json(&h["runner"]);
        let mut lines = Vec::new();
        for (k, l) in HANDOVER_PARTS {
            let v = part(&h, k);
            if !v.is_empty() {
                lines.push(format!("{l}: {v}"));
            }
            if *k == "tried_and_failed" && !rec.tried.is_empty() {
                lines.push("Tried and failed (the runner's record):".into());
                lines.extend(rec.tried.iter().map(|t| format!("- {t}")));
            }
        }
        if !rec.diff.is_empty() {
            lines.push("Changed so far (the runner's diff since the step started):".into());
            lines.extend(rec.diff.iter().map(|d| format!("- {d}")));
        }
        section("handover", "Handover from the last session", lines);
    }
    section("facts", "Facts", facts_for(db, step.plan_id, &step)?);
    // A copy-first run's site addresses moved to the copy (`copysite.rs`), from the newest run only: an older run's
    // server and port are gone.
    section(
        "copy",
        "This run's copy is served here",
        db::newest_run_events(db, step.plan_id, super::copysite::EVENT)?
            .iter()
            .filter_map(|e| e.data["note"].as_str().map(|n| format!("- {n}")))
            .collect(),
    );
    let checks = db::checks(db, step.plan_id, Some(step_id))?;
    section(
        "checks",
        "Done when (the runner checks these itself; check_run runs one now)",
        checks
            .iter()
            .map(|c| {
                let last = match c.last_ok {
                    Some(true) => "passed last time",
                    Some(false) => "failed last time",
                    None => "not run yet",
                };
                format!("- check {}: {} [{}; {last}]", c.id, check_words(c), c.kind)
            })
            .collect(),
    );
    section(
        "grants",
        "Grants (beyond the project folder, which is always yours)",
        grants_for(db, step.plan_id, step_id)?,
    );
    Ok(out)
}

/// Slim runner step 5: the short core `step_get` answers. The brief, the step, its checks, grants and copy address
/// stay whole, and its index slice while small; of the facts the settled ones (the owner's own words, promises for this
/// step, the decisions that touch it); of the handover its
/// Next action, Traps and Open questions. Then the list of what else there is, each part one `step_get(section=...)`
/// away, with its size, and the plan's notes (`notes_get`). Nothing is cut: a part is either whole or named.
pub fn core(db: &Db, step_id: i64) -> Res<String> {
    core_with(db, step_id, false)
}

/// The first message of a new session that goes on from a handover (or takes over a lost one): the short core with the
/// handover whole, as it is that session's brief. Not the whole packet: on dirova every new session started at ~43k
/// tokens, 34k characters of it every fact of the plan, so with a 80k hand-over limit each session did ~1.3 minutes of
/// work before it handed over again.
pub fn start(db: &Db, step_id: i64) -> Res<String> {
    core_with(db, step_id, true)
}

/// The longest a fact's line runs in the facts index of the core (characters).
pub const FACT_INDEX_CHARS: usize = 110;
/// How many of the newest facts the core lists as index lines.
pub const FACT_INDEX_LINES: usize = 25;

/// One fact as one index line: its start, cut at a word, with "…" when cut.
fn fact_index_line(line: &str) -> String {
    let t = line.trim_start_matches("- ").replace('\n', " ");
    if t.chars().count() <= FACT_INDEX_CHARS {
        return format!("- {t}");
    }
    let cut: String = t.chars().take(FACT_INDEX_CHARS).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a);
    format!("- {cut}…")
}

fn core_with(db: &Db, step_id: i64, whole_handover: bool) -> Res<String> {
    let step = db::step_get(db, step_id)?;
    let all = parts(db, step_id)?;
    // `facts_for` shows promises for this step only; the owner's words (step or plan) read "the owner's own words".
    let settled: Vec<String> = facts_for(db, step.plan_id, &step)?
        .into_iter()
        .filter(|l| {
            [
                "- the owner's own words",
                "- promise for step",
                "- decision:",
                "- the judge decided:",
            ]
            .iter()
            .any(|p| l.starts_with(p))
        })
        .collect();
    let mut shown: Vec<Part> = Vec::new();
    let mut more: Vec<String> = Vec::new();
    for p in all {
        let size: usize = p.lines.iter().map(|l| l.len() + 1).sum();
        if p.lines.is_empty() {
            continue;
        }
        let entry = |p: &Part, size: usize| {
            format!(
                "- step_get(section=\"{}\"): {} ({} lines, about {} tokens)",
                p.key,
                p.title,
                p.lines.len(),
                size.div_ceil(4)
            )
        };
        match p.key {
            // The step's own index slice is what lets it read by line range instead of whole files: kept while small.
            "index" if size > CORE_INDEX_CHARS => more.push(entry(&p, size)),
            "handover" if whole_handover => shown.push(p),
            "handover" => {
                let keep: Vec<String> = p
                    .lines
                    .iter()
                    .filter(|l| {
                        l.starts_with("Next action:")
                            || l.starts_with("Traps:")
                            || l.starts_with("Open questions:")
                    })
                    .cloned()
                    .collect();
                more.push(entry(&p, size));
                if !keep.is_empty() {
                    shown.push(Part {
                        key: "handover",
                        title:
                            "Handover from the last session (its next action; the rest by section)"
                                .into(),
                        lines: keep,
                    });
                }
            }
            "facts" => {
                more.push(entry(&p, size));
                if !settled.is_empty() {
                    shown.push(Part {
                        key: "facts",
                        title: "Settled facts (the owner's own words, promises for this step, decisions that touch it; \
                                all facts by section)"
                            .into(),
                        lines: settled.clone(),
                    });
                }
                // The newest facts, as one line each; the older ones are counted and one facts_search away.
                let all_rest: Vec<&String> =
                    p.lines.iter().filter(|l| !settled.contains(l)).collect();
                let older = all_rest.len().saturating_sub(FACT_INDEX_LINES);
                let mut rest: Vec<String> = all_rest[older..]
                    .iter()
                    .map(|l| fact_index_line(l))
                    .collect();
                if older > 0 {
                    rest.push(format!(
                        "- and {older} older facts: facts_search(query) finds them by words"
                    ));
                }
                if !rest.is_empty() {
                    shown.push(Part {
                        key: "facts",
                        title: "Facts index (the newest, one line each; facts_search(query) or step_get(section=\"facts\") \
                                gives them whole)"
                            .into(),
                        lines: rest,
                    });
                }
            }
            _ => shown.push(p),
        }
    }
    more.push(
        "- notes_get(): the plan's notes, INDEX.md with one line per section, then a part, an earlier step's index \
         or one section of its details (what it changed, checks, decisions, owner answers, its handover)"
            .into(),
    );
    more.push("- step_get(section=\"all\"): everything above and below in one answer".into());
    shown.push(Part {
        key: "more",
        title: "More, each one call away (read what your work needs)".into(),
        lines: more,
    });
    Ok(join(&shown))
}

/// The largest index slice the short core keeps whole (about 2k tokens); a larger one is listed.
pub const CORE_INDEX_CHARS: usize = 8_000;

/// One part of the packet whole, or all of it (`section = "all"`).
pub fn section_text(db: &Db, step_id: i64, key: &str) -> Res<Option<String>> {
    if key == "all" {
        return packet(db, step_id).map(Some);
    }
    Ok(parts(db, step_id)?
        .into_iter()
        .find(|p| p.key == key)
        .map(|p| join(std::slice::from_ref(&p))))
}

fn contract(step: &Step) -> Vec<String> {
    let mut contract = vec![format!("Step {}: {}", step.number, step.title)];
    if !step.goal.is_empty() {
        contract.push(format!("Goal: {}", step.goal));
    }
    for (i, r) in step.requirements.iter().enumerate() {
        contract.push(format!("Requirement {}: {r}", i + 1));
    }
    if !step.design.is_empty() {
        contract.push(format!("Design: {}", step.design));
    }
    contract.extend(step.details.iter().map(|d| format!("- {d}")));
    contract
}

/// What the runner's check of a handover found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Review {
    pub ok: bool,
    /// What is wrong, named so the agent can put it right (empty when ok).
    pub gap: String,
    /// Who judged: the model, or "runner" for what the code sees itself.
    pub by: String,
    /// False when no model could answer; the handover is then taken with the code's checks only.
    pub compared: bool,
    pub cost: f64,
}

/// What the code sees without a model: a handover with no Goal check or no Next action.
pub fn missing_parts(body: &Value) -> Option<String> {
    let missing: Vec<&str> = ["goal_check", "next_action"]
        .into_iter()
        .filter(|k| part(body, k).is_empty())
        .map(label)
        .collect();
    (!missing.is_empty()).then(|| format!("it has no {}", missing.join(" and no ")))
}

/// The question to the small model: the brief, the step, the handover, the check results and the diff.
pub fn check_prompt(
    brief: &db::Brief,
    step: &Step,
    body: &Value,
    rec: &Record,
    diff_text: &str,
) -> String {
    let mut p = format!(
        "A coding agent's session is handing step {} (\"{}\") over to a new session. Compare its handover with what \
         the runner knows for certain (the diff since the step started and the check results now) and with the \
         plan's brief. The handover is not right when:\n\
         1. it claims work the diff doesn't show (a file, a function or a change named as done that is not in the diff);\n\
         2. it contradicts the brief (its design, what is not being done, its constraints);\n\
         3. it has no usable Next action (the very next thing to do).\n\
         Anything else (style, length, wording) is fine. Answer with JSON only: {{\"ok\": true}} or \
         {{\"ok\": false, \"gap\": \"exactly what is wrong, so the agent can put it right\"}}.\n\n",
        step.number, step.title
    );
    p.push_str(&format!("Brief: goal: {}\n", brief.goal));
    for d in &brief.design {
        p.push_str(&format!("Brief: design: {} (why: {})\n", d.text, d.why));
    }
    for d in &brief.not_doing {
        p.push_str(&format!("Brief: not doing: {d}\n"));
    }
    for d in &brief.constraints {
        p.push_str(&format!("Brief: constraint: {d}\n"));
    }
    p.push_str(&format!(
        "\nThe step:\n{}\n\nThe handover:\n",
        contract(step).join("\n")
    ));
    for (k, l) in HANDOVER_PARTS {
        p.push_str(&format!("{l}: {}\n", part(body, k)));
    }
    p.push_str("\nCheck results now:\n");
    if rec.checks.is_empty() {
        p.push_str("(the step has no checks)\n");
    }
    for c in &rec.checks {
        p.push_str(&format!("- {c}\n"));
    }
    p.push_str("\nFiles changed since the step started:\n");
    if rec.diff.is_empty() {
        p.push_str("(none: the diff is empty)\n");
    }
    for d in &rec.diff {
        p.push_str(&format!("- {d}\n"));
    }
    if !diff_text.trim().is_empty() {
        p.push_str(&format!("\nThe diff:\n{}\n", checks::tail(diff_text, 8000)));
    }
    p
}

/// The model's answer: ok, and the gap when not. None when it cannot be read.
pub fn parse_check(answer: &str) -> Option<(bool, String)> {
    let v = crate::plan::js::json_in(answer)?;
    let ok = v.get("ok")?.as_bool()?;
    let gap = v
        .get("gap")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if ok {
        return Some((true, String::new()));
    }
    Some((
        false,
        if gap.is_empty() {
            "the check named no gap; read it again against the diff and the brief".into()
        } else {
            gap
        },
    ))
}

/// The small model for the check: the run's agent's smallest model (the claude-code agent's last in its list), else the run's
/// own model for agents whose models Jagnar does not list.
pub fn small_model(setup: &TurnSetup, run_model: &str) -> String {
    let agent = setup.agent_override.as_deref().unwrap_or(&setup.provider);
    if agent == "claude-code" {
        return crate::plan::prompts::CLAUDE_CODE_MODELS
            .last()
            .copied()
            .unwrap_or(run_model)
            .to_string();
    }
    run_model.to_string()
}

/// Asks the small model on the run's agent (a read-only session that is closed afterwards); when it cannot answer,
/// Jagnar core's free models. Answers who answered, the text and its cost. `system` is the model's role line.
pub(super) fn ask_small(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    system: &str,
    title: &str,
    prompt: &str,
) -> Result<(String, String, f64), String> {
    ask(env, setup, model, system, title, prompt, "")
}

/// A judge's question (step 44): the case packet first (`case`), the rule to look things up before judging, then the
/// question; its read-only session also gets the index tools to find code cheaply.
pub(super) fn ask_judge(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    system: &str,
    title: &str,
    case: &str,
    prompt: &str,
) -> Result<(String, String, f64), String> {
    ask(env, setup, model, system, title, prompt, case)
}

fn ask(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    system: &str,
    title: &str,
    prompt: &str,
    case: &str,
) -> Result<(String, String, f64), String> {
    // The case first, the same text for every judge of one verification, so the prompt cache serves it after the
    // first; then the judge's role line and its question.
    let asked = super::case::with_case(case, &format!("{system}\n\n{prompt}"));
    match read_turn(env, setup, model, title, &asked, !case.is_empty(), None) {
        Ok((by, ans, _)) => Ok((by, ans.text, ans.cost_usd)),
        Err(paid) => free_answer(
            env,
            setup,
            model,
            system,
            &super::case::with_case(case, prompt),
            &paid,
        ),
    }
}

/// A session's totals as the agent reports them after a turn (they add up over the session's turns).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spent {
    pub cost_usd: f64,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub ms: i64,
}

/// One read-only turn on the run's agent (a new session, or `session` going on from its totals `before`), metered as
/// a review with the turn's own share. Answers who answered, the answer with the turn's own share, and the session's
/// totals now.
fn read_turn(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    title: &str,
    prompt: &str,
    index_tools: bool,
    session: Option<(&str, &Spent)>,
) -> Result<(String, crate::plan::env::PlannerAnswer, Spent), String> {
    let (agent, agent_model) = setup.route(model);
    let a = PlannerAsk {
        prompt: prompt.to_string(),
        model: agent_model.clone(),
        title: title.to_string(),
        agent: agent.clone(),
        base_url: setup.base_url.clone(),
        effort: None,
        lean: true,
        index_tools,
        setup: setup.setups.get(&agent).cloned(),
    };
    let mut ans = ask_planner_in(
        env,
        MemoryUse::default(),
        &a,
        session.map(|s| s.0),
        &mut |_| {},
    )?;
    let now = Spent {
        cost_usd: ans.cost_usd,
        input: ans.input_tokens,
        output: ans.output_tokens,
        cache_read: ans.cache_read_tokens,
        ms: ans.duration_ms,
    };
    // A session going on reports its totals: the turn's own share is what they grew by (an agent that reports the
    // turn alone reports less than before, and that is the share).
    if let Some((_, b)) = session {
        let own = |now: i64, before: i64| if now >= before { now - before } else { now };
        if ans.cost_usd >= b.cost_usd {
            ans.cost_usd -= b.cost_usd;
        }
        ans.input_tokens = own(now.input, b.input);
        ans.output_tokens = own(now.output, b.output);
        ans.cache_read_tokens = own(now.cache_read, b.cache_read);
        ans.duration_ms = own(now.ms, b.ms);
    }
    super::audit::meter(
        super::audit::REVIEW,
        db::TurnUse {
            input_tokens: ans.input_tokens,
            output_tokens: ans.output_tokens,
            cache_read_tokens: ans.cache_read_tokens,
            seconds: ans.duration_ms as f64 / 1000.0,
            start_tokens: 0,
        },
        ans.cost_usd,
        &ans.session_id,
    );
    Ok((agent_model, ans, now))
}

/// Jagnar core's free models, when the run's agent could not answer (`paid` says why).
fn free_answer(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    system: &str,
    prompt: &str,
    paid: &str,
) -> Result<(String, String, f64), String> {
    let free = setup.setups.get("jagnar").ok_or(format!(
        "{model} could not answer ({paid}) and no free models are set up"
    ))?;
    env.free_decide(free, system, prompt)
        .map(|(who, text)| (format!("{who} (free, {model} could not answer)"), text, 0.0))
        .map_err(|e| format!("{model} could not answer ({paid}); free models: {e}"))
}

/// PLAN-SLIM step 6: one checker session per step verification. The claims audit, the spec review, the quality review
/// and the reproducing passes are questions in one read-only session on one model, instead of a new session each
/// (every new session pays its whole start again). Its first question carries a short case (`case::short`) and the
/// rule to look things up; later questions go on in the same session and lean on what it was already shown (the
/// diff). The session has the index tools and reads the plan's notes folder itself for anything more.
///
/// When the session cannot go on, the question starts a new one (with the short case again); when the run's agent
/// cannot answer at all, Jagnar core's free models answer that question alone.
pub struct Checker<'a> {
    pub env: &'a dyn RunEnv,
    pub setup: &'a TurnSetup,
    pub model: String,
    case: String,
    state: std::cell::RefCell<CheckerState>,
}

/// Where a checker session stands between the stages of one verification: its id, whether it was shown the diff,
/// and its totals so far (each turn is counted with its own share).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CheckerState {
    pub session: Option<String>,
    pub diff_shown: bool,
    pub spent: Spent,
}

impl<'a> Checker<'a> {
    pub fn new(env: &'a dyn RunEnv, setup: &'a TurnSetup, model: &str, case: &str) -> Self {
        Checker {
            env,
            setup,
            model: model.to_string(),
            case: case.to_string(),
            state: Default::default(),
        }
    }

    /// Goes on from where an earlier stage left the session.
    pub fn with_state(self, s: CheckerState) -> Self {
        *self.state.borrow_mut() = s;
        self
    }

    /// Where the session stands now.
    pub fn state(&self) -> CheckerState {
        self.state.borrow().clone()
    }

    /// Asks one question. `prompt` builds it, told whether the session was already shown the step's diff (then the
    /// question may leave it out); a question that `shows_diff` (it carries the diff when not yet shown) marks it shown.
    pub fn ask(
        &self,
        system: &str,
        title: &str,
        shows_diff: bool,
        prompt: &dyn Fn(bool) -> String,
    ) -> Result<(String, String, f64), String> {
        let was = self.state();
        if let Some(id) = was.session.as_deref() {
            let q = format!("{system}\n\n{}", prompt(was.diff_shown));
            let turn = read_turn(
                self.env,
                self.setup,
                &self.model,
                title,
                &q,
                true,
                Some((id, &was.spent)),
            );
            if let Ok((by, ans, now)) = turn {
                self.keep(&ans.session_id, id, was.diff_shown || shows_diff, now);
                return Ok((by, ans.text, ans.cost_usd));
            }
        }
        // A new session: the short case first, nothing shown yet.
        *self.state.borrow_mut() = CheckerState::default();
        let q = super::case::with_case(&self.case, &format!("{system}\n\n{}", prompt(false)));
        match read_turn(self.env, self.setup, &self.model, title, &q, true, None) {
            Ok((by, ans, now)) => {
                self.keep(&ans.session_id, "", shows_diff, now);
                Ok((by, ans.text, ans.cost_usd))
            }
            Err(paid) => free_answer(
                self.env,
                self.setup,
                &self.model,
                system,
                &super::case::with_case(&self.case, &prompt(false)),
                &paid,
            ),
        }
    }

    fn keep(&self, id: &str, was: &str, shown: bool, spent: Spent) {
        let id = if id.is_empty() { was } else { id };
        *self.state.borrow_mut() = if id.is_empty() {
            CheckerState::default()
        } else {
            CheckerState {
                session: Some(id.to_string()),
                diff_shown: shown,
                spent,
            }
        };
    }
}

/// Checks a handover: the code's own look first, then the small model. A model that cannot answer (or whose answer
/// cannot be read) does not hold the step: the handover is taken and the timeline says it was not compared.
#[allow(clippy::too_many_arguments)]
pub fn review(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    brief: &db::Brief,
    step: &Step,
    body: &Value,
    rec: &Record,
    diff_text: &str,
    case: &str,
) -> Review {
    if let Some(gap) = missing_parts(body) {
        return Review {
            ok: false,
            gap,
            by: "runner".into(),
            compared: true,
            cost: 0.0,
        };
    }
    let prompt = check_prompt(brief, step, body, rec, diff_text);
    let title = format!("Runner: handover check, step {}", step.number);
    match ask_judge(env, setup, model, CHECK_SYSTEM, &title, case, &prompt) {
        Ok((by, text, cost)) => match parse_check(&text) {
            Some((ok, gap)) => Review {
                ok,
                gap,
                by,
                compared: true,
                cost,
            },
            None => Review {
                ok: true,
                gap: String::new(),
                by: format!("{by} (its answer could not be read)"),
                compared: false,
                cost,
            },
        },
        Err(e) => Review {
            ok: true,
            gap: String::new(),
            by: e,
            compared: false,
            cost: 0.0,
        },
    }
}

#[cfg(test)]
#[path = "handover_tests.rs"]
mod tests;
