//! PLAN-RUNNER-V2 step 43: the case packet. Every model that judges a step (the reviews, the reproducing pass, the
//! claim lister, the handover check, the reader of the owner's replies) gets the whole case first, as a doctor asked
//! for a verdict first reads what happened to the patient: the brief, the plan around the step, the step in full,
//! the facts with the owner's own answers marked final, what happened in the step so far (every run), the project's
//! rules and its files. One text per verification, put first in every question, so the agent's prompt cache serves it
//! after the first judge.

use super::db::{self, Res, Step};
use crate::plan::turn::TurnSetup;
use crate::store::Db;
use std::path::Path;

/// The most history lines kept (the newest).
pub const HISTORY_LINES: usize = 60;
/// The most characters of one history line.
const HISTORY_LINE_CHARS: usize = 400;
/// The most files named in the file map.
pub const MAP_FILES: usize = 300;
/// The most characters of the project's rules.
const RULES_CHARS: usize = 6000;

/// What every judge is told after the case: look things up before judging.
pub const LOOK_FIRST: &str = "You run in the project's folder, read-only. Before you call anything missing, wrong, \
unsafe or a guess, look: read the files, search the code, and read the case above and the files it names (the plan, \
what happened in the step, the owner's answers). The owner's own answers and notes are final: work that uses them as given is right, and \
nothing they settled is asked again. Judge from what you found, not from what you assume.";

/// The timeline events that tell what happened in a step (the rest is the runner's own bookkeeping).
const HISTORY_EVENTS: [&str; 26] = [
    "step_started",
    "step_ready",
    "ready_asked",
    "not_yet",
    "sent_back",
    "step_blocked",
    "blocker_asked",
    "blocker_sent_back",
    "owner_reply_read",
    "blocker_resolved",
    "handover_taken",
    "handed_over",
    "step_set_aside",
    "step_paused",
    "step_stopped",
    "step_done",
    "finding_confirmed",
    "claim_failed",
    "claims_without_proof",
    "decision_followed",
    "doctor_decided",
    "fact_added",
    "plan_change_applied",
    "judge_asked",
    "judge_answered",
    "judge_verdict",
];

/// The case of `step`, for its judges. `root` is the project's folder.
///
/// With no `root` (a reader that only has the run's world), the rules and the file map are left out: the judge's
/// session runs in the project's folder and can look there itself.
pub fn packet(db: &Db, step: &Step, root: Option<&Path>, setup: &TurnSetup) -> Res<String> {
    let plan = db::plan_get(db, step.plan_id)?;
    let mut p = String::from(
        "THE CASE (what the runner knows about this step; read it before you judge)\n",
    );

    let b = &plan.brief;
    let mut brief = Vec::new();
    if !b.goal.is_empty() {
        brief.push(format!("Goal: {}", b.goal));
    }
    for d in &b.done_when {
        brief.push(format!("Done when: {d}"));
    }
    for d in &b.design {
        brief.push(if d.why.is_empty() {
            format!("Design: {}", d.text)
        } else {
            format!("Design: {} (why: {})", d.text, d.why)
        });
    }
    for d in &b.not_doing {
        brief.push(format!("Not doing: {d}"));
    }
    for d in &b.constraints {
        brief.push(format!("Constraint: {d}"));
    }
    section(&mut p, &format!("The plan's brief ({})", plan.file), &brief);

    let outline: Vec<String> = db::steps(db, step.plan_id)?
        .iter()
        .map(|s| {
            let here = if s.id == step.id {
                "  <- this step"
            } else {
                ""
            };
            format!("{} {} [{}]{here}", s.number, s.title, s.status.as_str())
        })
        .collect();
    section(&mut p, "The plan's steps", &outline);

    let mut this = vec![format!("{} {}", step.number, step.title)];
    if !step.note.is_empty() {
        this.push(format!("Note: {}", step.note));
    }
    if !step.goal.is_empty() {
        this.push(format!("Goal: {}", step.goal));
    }
    for (i, r) in step.requirements.iter().enumerate() {
        this.push(format!("Requirement {}: {r}", i + 1));
    }
    if !step.design.is_empty() {
        this.push(format!("Design: {}", step.design));
    }
    this.extend(step.details.iter().map(|d| format!("- {d}")));
    for c in db::checks(db, step.plan_id, Some(step.id))? {
        this.push(format!("Check {}: {}", c.id, super::view::check_words(&c)));
    }
    section(&mut p, "This step", &this);

    let facts: Vec<String> = db::facts(db, step.plan_id)?
        .iter()
        .filter(|f| f.kind != "secret-ref")
        .filter(|f| f.kind != "promise" || f.for_step == step.number || f.step_id == Some(step.id))
        .map(|f| {
            if super::blockers::owner_said(f) {
                format!(
                    "FINAL, the owner's own words for this step (never ask again): {}",
                    f.text
                )
            } else if f.kind == super::runjudge::OWNER_FACT {
                format!(
                    "FINAL, the owner's own words for the whole plan (never ask again): {}",
                    f.text
                )
            } else if f.kind == "promise" {
                format!("promise for this step: {}", f.text)
            } else {
                format!("{}: {}", f.kind, f.text)
            }
        })
        .collect();
    section(&mut p, "Facts", &facts);

    section(
        &mut p,
        "What happened in this step so far (oldest first)",
        &history(db, step)?,
    );

    let Some(root) = root else {
        p.push_str("END OF THE CASE\n");
        return Ok(p);
    };
    let rules = super::review::project_rules(root, setup);
    if !rules.is_empty() {
        p.push_str(&format!(
            "\nThe project's own rules:\n{}\n",
            super::checks::tail(&rules, RULES_CHARS)
        ));
    }
    section(&mut p, "The project's files", &file_map(root));
    p.push_str("END OF THE CASE\n");
    Ok(p)
}

/// The most characters of the short case (`short`).
pub const SHORT_CHARS: usize = 6000;
/// The most characters of one line of the short case.
const SHORT_LINE_CHARS: usize = 300;

/// PLAN-SLIM step 6: the short case for a step's checker session. Only what every question needs (the brief's goal,
/// done-when lines and constraints, the step in full, the owner's final words), each line cut short and the whole at
/// most `SHORT_CHARS`; then where the rest is: the plan file, the plan's notes folder (its index, the step's index and
/// details: history, decisions, handovers) and the project's code through the index tools. The checker reads those
/// itself when a question needs them.
pub fn short(db: &Db, step: &Step) -> Res<String> {
    short_with(db, step, 0)
}

/// The newest history lines the judge's short case keeps (all of it is in the step's notes).
pub const JUDGE_RECENT: usize = 12;
/// The most characters of one of those lines.
const RECENT_LINE_CHARS: usize = 200;

/// PLAN-SLIM step 7: the short case for the plan's judge: the checker's short case with the newest `JUDGE_RECENT`
/// lines of what happened in the step (cut short), since a verdict often turns on the last send-back or reply. The
/// rest (the whole history, facts, handovers, the plan around the step, the project) the judge reads itself.
pub fn for_judge(db: &Db, step: &Step) -> Res<String> {
    short_with(db, step, JUDGE_RECENT)
}

fn short_with(db: &Db, step: &Step, recent: usize) -> Res<String> {
    let plan = db::plan_get(db, step.plan_id)?;
    let cut = |s: &str| {
        let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if flat.chars().count() <= SHORT_LINE_CHARS {
            flat
        } else {
            format!(
                "{}...",
                flat.chars().take(SHORT_LINE_CHARS).collect::<String>()
            )
        }
    };
    let b = &plan.brief;
    let mut brief = Vec::new();
    if !b.goal.is_empty() {
        brief.push(format!("Goal: {}", b.goal));
    }
    brief.extend(b.done_when.iter().map(|d| format!("Done when: {d}")));
    brief.extend(b.constraints.iter().map(|d| format!("Constraint: {d}")));

    let mut this = vec![format!("{} {}", step.number, step.title)];
    if !step.goal.is_empty() {
        this.push(format!("Goal: {}", step.goal));
    }
    for (i, r) in step.requirements.iter().enumerate() {
        this.push(format!("Requirement {}: {r}", i + 1));
    }
    if !step.design.is_empty() {
        this.push(format!("Design: {}", step.design));
    }
    this.extend(step.details.iter().map(|d| format!("- {d}")));
    for c in db::checks(db, step.plan_id, Some(step.id))? {
        this.push(format!("Check {}: {}", c.id, super::view::check_words(&c)));
    }

    let owner: Vec<String> = db::facts(db, step.plan_id)?
        .iter()
        .filter_map(|f| {
            let mine = f.for_step == step.number || f.step_id == Some(step.id);
            if super::blockers::owner_said(f) && mine {
                Some(format!(
                    "FINAL, the owner's own words for this step (never ask again): {}",
                    f.text
                ))
            } else if f.kind == super::runjudge::OWNER_FACT {
                Some(format!(
                    "FINAL, the owner's own words for the whole plan (never ask again): {}",
                    f.text
                ))
            } else {
                None
            }
        })
        .collect();

    let notes = super::notes::dir(&plan.file);
    let n = super::notes::file_no(&step.number);
    let more = vec![
        format!("The plan file: {}", plan.file),
        format!("The plan's notes folder: {notes}/ (INDEX.md: every step in one line)"),
        format!(
            "This step's notes: {notes}/steps/{n}.index.md and {notes}/steps/{n}.details.md (what happened, decisions, \
             owner answers, handovers)"
        ),
        "The project's code: find it with the index tools (find_symbol, outline, search) and read only the lines you \
         need (read_lines); its own rule files are in the project's folder"
            .to_string(),
    ];

    let mut p = String::from(
        "THE CASE (short: what every question needs; the rest is in the files named at its end, read them when a \
         question needs them)\n",
    );
    let lately: Vec<String> = if recent == 0 {
        Vec::new()
    } else {
        let h = history(db, step)?;
        let skip = h.len().saturating_sub(recent);
        h.into_iter()
            .skip(skip)
            .filter(|l| !l.ends_with("earlier lines left out)"))
            .map(|l| l.chars().take(RECENT_LINE_CHARS).collect())
            .collect()
    };
    let budget = (SHORT_CHARS + lately.len() * (RECENT_LINE_CHARS + 1)).saturating_sub(1200);
    let mut left_out = 0;
    // The owner's words are never cut short (only left out past the budget, the notes keep them whole).
    for (title, lines, short) in [
        ("The owner's own words".to_string(), owner, false),
        ("This step".to_string(), this, true),
        (
            format!(
                "What happened lately in this step (the newest {recent}; all of it is in the step's notes)"
            ),
            lately,
            false,
        ),
        (format!("The plan's brief ({})", plan.file), brief, true),
    ] {
        if lines.is_empty() {
            continue;
        }
        p.push_str(&format!("\n{title}:\n"));
        for l in lines {
            let l = if short { cut(&l) } else { l };
            if p.len() + l.len() + 1 > budget {
                left_out += 1;
                continue;
            }
            p.push_str(&l);
            p.push('\n');
        }
    }
    if left_out > 0 {
        p.push_str(&format!(
            "({left_out} more lines left out: read them in the plan file and the step's notes)\n"
        ));
    }
    section(&mut p, "Where the rest is", &more);
    p.push_str("END OF THE CASE\n");
    Ok(p)
}

/// The packet followed by `LOOK_FIRST`, then the judge's own question.
pub fn with_case(case: &str, question: &str) -> String {
    if case.is_empty() {
        return question.to_string();
    }
    format!("{case}\n{LOOK_FIRST}\n\n{question}")
}

/// What happened in the step, every run: its events in order, the newest `HISTORY_LINES`.
fn history(db: &Db, step: &Step) -> Res<Vec<String>> {
    let lines: Vec<String> = db::timeline(db, step.plan_id, 0)?
        .into_iter()
        .filter(|e| e.step_id == Some(step.id))
        .filter(|e| e.actor == "owner" || HISTORY_EVENTS.contains(&e.event.as_str()))
        .map(|e| {
            let r: String = e.reason.chars().take(HISTORY_LINE_CHARS).collect();
            format!("{} ({}): {}", e.event, e.actor, r.replace('\n', " "))
        })
        .collect();
    let skip = lines.len().saturating_sub(HISTORY_LINES);
    let mut out = Vec::new();
    if skip > 0 {
        out.push(format!("({skip} earlier lines left out)"));
    }
    out.extend(lines.into_iter().skip(skip));
    Ok(out)
}

/// The project's files (as git and its ignore files see them), at most `MAP_FILES`.
pub fn file_map(root: &Path) -> Vec<String> {
    let mut files: Vec<String> = ignore::WalkBuilder::new(root)
        .hidden(true)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| {
            e.path()
                .strip_prefix(root)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    files.sort();
    let more = files.len().saturating_sub(MAP_FILES);
    files.truncate(MAP_FILES);
    if more > 0 {
        files.push(format!("({more} more files)"));
    }
    files
}

fn section(p: &mut String, title: &str, lines: &[String]) {
    p.push_str(&format!("\n{title}:\n"));
    if lines.is_empty() {
        p.push_str("(none)\n");
    }
    for l in lines {
        p.push_str(&format!("{l}\n"));
    }
}

#[cfg(test)]
#[path = "case_tests.rs"]
mod tests;
