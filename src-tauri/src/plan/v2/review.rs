//! The spec and quality reviews (docs/RUNNER-V2.md sections 5f, 5g and 10b; PLAN-RUNNER-V2 step 18). Stages f and g of
//! the runner's check, after the claims audit. A model suggests, only proof decides.
//!
//! **f. Spec review.** A reviewer model reads the step's numbered requirements (its goal when it has none), the brief
//! (goal, design with the reasons, not doing, constraints), the step's design, the agent's summary, what the runner has
//! checked so far and the diff, and answers item by item: is each requirement met, and if not, what is missing. It
//! also names every clash with the brief (the drift check), work outside the step's goal and remarks. The verdict is
//! mechanical:
//!
//! - a requirement answered "not met" holds the step only when the reviewer gives a read-only command that shows the
//!   gap and the runner, running it itself under the step's gate, sees it fail (step 45: only hard evidence holds);
//! - a requirement not met without such a command, drift (whether the diff shows it or not), coverage gaps in the
//!   claims' proofs, a requirement the reviewer did not answer, work outside the goal and remarks only go to the
//!   report. They never hold the step.
//!
//! **g. Quality review.** A second reviewer reads the diff for bugs, unsafe code, smells and the project's own rules
//! (its instruction files, the brief's constraints, the step's design). Each finding has a severity. A critical finding
//! must name the file and line and a concrete way it fails; a **separate** question is then asked for one command that
//! reproduces it, and the runner runs that command itself under the step's gate. The finding is confirmed only when the
//! command really fails and its output shows the text the pass named: then it holds the step. A critical finding that
//! cannot be confirmed, and every other finding, goes to the end report.
//!
//! PLAN-SLIM step 6: the claims audit, both reviews and the reproducing passes are questions in one checker session per
//! step verification (`handover::Checker`), which starts from a short case (`case::short`) and reads the rest itself.
//!
//! When no model answers (or its answer cannot be read), nothing is found: the review never holds a step on a model's
//! silence, and the report says the review was not done. No count limits anywhere: every requirement, every drift and
//! every critical finding is looked at.

use super::checks::{self, Env};
use super::db::{self, Brief, Res, Step};
use super::grants::Gate;
use super::handover;
use super::redproof::Changed;
use crate::plan::env::RunEnv;
use crate::plan::turn::TurnSetup;
use crate::store::Db;
use serde_json::{Value, json};
use std::path::Path;

/// The spec review's verdict, item by item (who reviewed, whether a model's answer was read).
pub const SPEC_EVENT: &str = "spec_reviewed";
/// A requirement the review found not met, shown by a command the runner ran and saw fail: the step is not done.
pub const MISSING_EVENT: &str = "requirement_missing";
/// A clash with the brief the diff shows (report only).
pub const DRIFT_EVENT: &str = "drift_found";
/// The quality review's findings with their severity.
pub const QUALITY_EVENT: &str = "quality_reviewed";
/// A critical finding the runner reproduced itself: the step is not done.
pub const CONFIRMED_EVENT: &str = "finding_confirmed";
/// A critical finding the reproducing pass could not confirm: report only.
pub const NOT_CONFIRMED_EVENT: &str = "finding_not_confirmed";

/// The system line for the spec reviewer.
pub const SPEC_SYSTEM: &str = "You review a coding agent's step against its numbered requirements and the plan's brief. Answer with JSON only.";
/// A show command failing like this is the command's own fault, not the gap it was meant to show.
const NOT_THE_GAP: &[&str] = &["command not found", "syntax error", "Permission denied"];
/// The system line for the quality reviewer.
pub const QUALITY_SYSTEM: &str = "You review a coding agent's diff for bugs, unsafe code, smells and the project's own rules. Answer with JSON only.";
/// The system line for the pass that reproduces a critical finding.
pub const CONFIRM_SYSTEM: &str = "You reproduce one reported bug with a single command a runner will run itself. Answer with JSON only.";

/// The severities a quality finding may have. Only `critical` can hold a step, and only once reproduced.
pub const SEVERITIES: &[&str] = &["critical", "major", "minor"];

const OUTPUT_IN_FAILURE: usize = 1200;
const OUTPUT_KEPT: usize = 600;
pub(super) const DIFF_IN_PROMPT: usize = 8000;
const RULES_IN_PROMPT: usize = 4000;

fn first_line(t: &str) -> &str {
    t.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_string()
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.trim().to_string()),
                    Value::Object(_) => Some(first_nonempty(&[
                        text(x, "text"),
                        text(x, "what"),
                        text(x, "remark"),
                    ])),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn first_nonempty(options: &[String]) -> String {
    options
        .iter()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_default()
}

/// What a review was given to read: the diff (a line per file and the text) and the agent's summary.
#[derive(Clone, Debug, Default)]
pub struct Work {
    pub summary: String,
    /// One line per changed file ("added start-server.bat (+3 -0)").
    pub diff_lines: Vec<String>,
    /// The changed files' paths.
    pub paths: Vec<String>,
    pub diff_text: String,
    /// What the runner has checked so far (stages a-e), one line each.
    pub checked: Vec<String>,
    /// The owner's own words for the step, given in the Inbox (`handover::owner_words`).
    pub owner: Vec<String>,
    /// The step's checker session was already shown this diff (PLAN-SLIM step 6): the question leaves its text out.
    pub diff_seen: bool,
    /// The claims the runner proved, each with what its proof showed (the spec review names coverage gaps in them).
    pub claims: Vec<String>,
    /// A re-review after a fix (step 11c): what the last review of the step read and found. The diff text then holds
    /// only the files that changed since.
    pub since: Option<Since>,
}

/// What a step's last review read and found: each changed file's diff and the review's lines (the step's earlier
/// findings).
#[derive(Clone, Debug, Default)]
pub struct Memo {
    pub diffs: Vec<(String, String)>,
    pub earlier: Vec<String>,
}

/// How a re-review differs from a first one.
#[derive(Clone, Debug, Default)]
pub struct Since {
    /// Files whose diff is the same as the last review read.
    pub unchanged: Vec<String>,
    /// Files the last review read that the step no longer changes.
    pub gone: Vec<String>,
    pub earlier: Vec<String>,
}

impl Work {
    /// Narrows the diff to the files that changed since the last review of the step. Answers false (the work stays
    /// whole, a full review) when there is nothing to compare, nothing changed or every file changed.
    pub fn narrow(
        &mut self,
        changes: &[Changed],
        memo: &Memo,
        hide: &dyn Fn(&str) -> String,
    ) -> bool {
        if memo.diffs.is_empty() {
            return false;
        }
        let same = |c: &Changed| memo.diffs.iter().any(|(p, d)| *p == c.path && *d == c.diff);
        let unchanged: Vec<String> = changes
            .iter()
            .filter(|c| same(c))
            .map(|c| c.path.clone())
            .collect();
        let changed: Vec<&Changed> = changes.iter().filter(|c| !same(c)).collect();
        if unchanged.is_empty() || changed.is_empty() {
            return false;
        }
        let gone = memo
            .diffs
            .iter()
            .filter(|(p, _)| !changes.iter().any(|c| c.path == *p))
            .map(|(p, _)| p.clone())
            .collect();
        self.diff_text = hide(
            &changed
                .iter()
                .map(|c| c.diff.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
        self.since = Some(Since {
            unchanged,
            gone,
            earlier: memo.earlier.clone(),
        });
        true
    }

    /// This work for a question in the checker session, told whether the session was already shown its diff.
    pub fn seen(&self, seen: bool) -> Work {
        Work {
            diff_seen: seen,
            ..self.clone()
        }
    }

    pub fn of(summary: &str, changes: &[Changed], diff_text: &str, checked: &[String]) -> Work {
        Work {
            summary: summary.to_string(),
            diff_lines: changes.iter().map(handover::diff_line).collect(),
            paths: changes.iter().map(|c| c.path.clone()).collect(),
            diff_text: diff_text.to_string(),
            checked: checked.to_vec(),
            owner: Vec::new(),
            diff_seen: false,
            claims: Vec::new(),
            since: None,
        }
    }
}

// -------------------------------------------------------------------------------------------------------------------
// f. The spec review.
// -------------------------------------------------------------------------------------------------------------------

/// The items the spec review checks one by one: the step's numbered requirements, or its goal when it has none, else
/// its own detail lines (a plain Jagnar-format step: what to do, one point per line), else its title.
pub fn items(step: &Step) -> Vec<String> {
    let reqs: Vec<String> = step
        .requirements
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    if !reqs.is_empty() {
        return reqs;
    }
    if !step.goal.trim().is_empty() {
        return vec![step.goal.trim().to_string()];
    }
    let lines: Vec<String> = step
        .details
        .iter()
        .map(|d| d.trim().trim_start_matches(['-', '*']).trim().to_string())
        .filter(|d| !d.is_empty() && !d.to_ascii_lowercase().starts_with("skipped:"))
        .collect();
    if !lines.is_empty() {
        return lines;
    }
    let title = step.title.trim();
    if title.is_empty() {
        Vec::new()
    } else {
        vec![title.to_string()]
    }
}

fn brief_has_direction(b: &Brief) -> bool {
    !b.design.is_empty() || !b.not_doing.is_empty() || !b.constraints.is_empty()
}

/// One requirement as the reviewer answered it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// 1-based.
    pub n: usize,
    pub text: String,
    /// None: the reviewer did not answer this item.
    pub met: Option<bool>,
    /// What is missing (not met), or why it is met.
    pub why: String,
    /// The read-only command the reviewer gave that fails because of the gap (not met only).
    pub show: String,
    /// What the command printed when the runner ran it.
    pub output: String,
    /// True when the runner ran `show` and it failed: only then does the item hold the step.
    pub shown: bool,
    /// Why a not-met item is not shown (empty when shown or met).
    pub why_not: String,
}

/// A clash with the brief the reviewer named.
#[derive(Clone, Debug, PartialEq)]
pub struct Drift {
    pub clash: String,
    /// The brief's line it clashes with.
    pub brief: String,
    pub file: String,
    /// The diff's text that shows it, as the reviewer quoted it.
    pub evidence: String,
    /// The diff shows it (the file was changed by the step, or the quoted text is in the diff).
    pub shown: bool,
}

impl Drift {
    pub fn line(&self) -> String {
        let brief = if self.brief.is_empty() {
            String::new()
        } else {
            format!("; the brief: {}", self.brief)
        };
        let file = if self.file.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.file)
        };
        format!("drift: {}{file}{brief}", self.clash)
    }
}

/// The spec review's verdict.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec {
    pub items: Vec<Item>,
    pub drift: Vec<Drift>,
    /// Work outside the step's goal (report only).
    pub outside: Vec<String>,
    /// Remarks (report only).
    pub remarks: Vec<String>,
    /// Claims whose proof shows less than the claim: (claim, what the proof does not show). Report only.
    pub gaps: Vec<(String, String)>,
    /// Who reviewed: the model, or why none did.
    pub by: String,
    /// True when a model's answer was read.
    pub compared: bool,
    pub cost: f64,
    /// True when there was nothing to review against (no requirement, no goal, no brief direction).
    pub skipped: bool,
}

impl Spec {
    /// What holds the step, one line each (sent back to the session): only requirements not met whose gap a command
    /// the runner ran showed by failing.
    pub fn holds(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|i| i.met == Some(false) && i.shown)
            .map(|i| {
                format!(
                    "requirement {} (\"{}\") is not done: {}; shown by `{}` failing:\n{}",
                    i.n,
                    i.text,
                    if i.why.is_empty() {
                        "(not named)"
                    } else {
                        &i.why
                    },
                    i.show,
                    checks::tail(&i.output, OUTPUT_IN_FAILURE)
                )
            })
            .collect()
    }

    /// What goes to the end report only.
    pub fn report(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.compared && !self.skipped {
            out.push(format!("spec review not done: {}", self.by));
        }
        for i in &self.items {
            match i.met {
                None if self.compared => out.push(format!("spec review: requirement {} (\"{}\") was not reviewed", i.n, i.text)),
                Some(false) if i.why.is_empty() && !i.shown => out.push(format!(
                    "spec review: requirement {} (\"{}\") was judged not met with nothing named as missing",
                    i.n, i.text
                )),
                Some(false) if !i.shown => out.push(format!(
                    "spec review: requirement {} (\"{}\") may not be done: {} (not shown: {})",
                    i.n, i.text, i.why, i.why_not
                )),
                _ => {}
            }
        }
        out.extend(self.drift.iter().map(|d| {
            if d.shown {
                format!("{} (the diff shows it)", d.line())
            } else {
                format!("{} (not confirmed: the diff does not show it)", d.line())
            }
        }));
        out.extend(
            self.gaps
                .iter()
                .map(|(claim, missing)| gap_line(claim, missing)),
        );
        out.extend(
            self.outside
                .iter()
                .map(|o| format!("spec review: outside the step's goal: {o}")),
        );
        out.extend(
            self.remarks
                .iter()
                .map(|r| format!("spec review remark: {r}")),
        );
        out
    }

    /// The review's verdict in a line for the step's done note, which goes into the owner's plan: no reviewer named.
    pub fn evidence(&self) -> String {
        without_reviewer(self.summary(), &self.by)
    }

    /// The review's verdict in a line (the timeline).
    pub fn summary(&self) -> String {
        if self.skipped {
            return "spec review: nothing to review against (no requirements, goal or brief direction)".into();
        }
        if !self.compared {
            return format!("spec review: not done ({})", self.by);
        }
        let met = self.items.iter().filter(|i| i.met == Some(true)).count();
        let drift = if self.drift.is_empty() {
            "no drift".to_string()
        } else {
            format!("{} drift for the report", self.drift.len())
        };
        format!(
            "spec review: {met} of {} requirements met, {drift} (by {})",
            self.items.len(),
            self.by
        )
    }
}

/// A claim whose proof shows less than the claim, in a line (the report, and the runner's one request for proofs).
pub fn gap_line(claim: &str, missing: &str) -> String {
    format!("spec review: the proof shows less than the claim \"{claim}\": {missing}")
}

/// A review line without its " (by <model>)" or " (<model>)" ending.
fn without_reviewer(line: String, by: &str) -> String {
    for end in [format!(" (by {by})"), format!(" ({by})")] {
        if let Some(cut) = line.strip_suffix(&end) {
            return cut.to_string();
        }
    }
    line
}

/// The question to the spec reviewer.
pub fn spec_prompt(brief: &Brief, step: &Step, its: &[String], work: &Work) -> String {
    let mut p = format!(
        "A coding agent says step {} (\"{}\") is done. Review it against its numbered requirements and the plan's \
         brief, item by item, reading the diff:\n\
         1. For each requirement: is it met by the work? When not, name exactly what is missing, and give \"show\": one \
         read-only shell command, run from the project folder, that fails now because of the gap and would pass once \
         it is fixed (a grep, a test, a file check). Only a gap such a command shows sends the step back; without one \
         it goes to the report.\n\
         2. Drift: does the work clash with the brief (its design, what is not being done, its constraints)? For each \
         clash name the brief's line, the file, and quote the diff's text that shows it.\n\
         3. Gaps: for each claim the runner proved (below), does what its proof showed cover the whole claim? Name \
         each claim whose proof shows only part of it, and what it does not show.\n\
         4. Work outside the step's goal, and remarks (style, naming).\n\
         Drift, gaps, work outside the goal and remarks go to the owner's report; they never hold the step.\n\
         Answer with JSON only: {{\"requirements\": [{{\"n\": 1, \"met\": true, \"why\": \"...\"}}, {{\"n\": 2, \"met\": \
         false, \"missing\": \"exactly what is missing\", \"show\": \"test -f region.txt\"}}], \"drift\": [{{\"clash\": \
         \"...\", \"brief\": \"...\", \"file\": \"...\", \"evidence\": \"text from the diff\"}}], \"gaps\": [{{\"claim\": \
         \"...\", \"missing\": \"what the proof does not show\"}}], \"outside\": [\"...\"], \"remarks\": [\"...\"]}}.\n\n",
        step.number, step.title
    );
    if !brief.goal.is_empty() {
        p.push_str(&format!("Brief: goal: {}\n", brief.goal));
    }
    for d in &brief.design {
        p.push_str(&format!("Brief: design: {} (why: {})\n", d.text, d.why));
    }
    for d in &brief.not_doing {
        p.push_str(&format!("Brief: not doing: {d}\n"));
    }
    for d in &brief.constraints {
        p.push_str(&format!("Brief: constraint: {d}\n"));
    }
    p.push_str(&format!("\nThe step: {} {}\n", step.number, step.title));
    if !step.goal.is_empty() {
        p.push_str(&format!("Goal: {}\n", step.goal));
    }
    if !step.design.is_empty() {
        p.push_str(&format!("Design: {}\n", step.design));
    }
    for (i, r) in its.iter().enumerate() {
        p.push_str(&format!("Requirement {}: {r}\n", i + 1));
    }
    push_work(&mut p, work);
    p
}

fn push_work(p: &mut String, work: &Work) {
    p.push_str(&format!(
        "\nThe agent's summary: {}\n",
        if work.summary.trim().is_empty() {
            "(none)"
        } else {
            work.summary.trim()
        }
    ));
    if !work.owner.is_empty() {
        p.push_str(
            "\nWhat the owner said for this step through the Inbox (the owner's own answers: settled, not the \
             agent's guess; work that uses them as given is right, and asking the owner again is wrong):\n",
        );
        for o in &work.owner {
            p.push_str(&format!("- {}\n", first_line(o)));
        }
    }
    if !work.checked.is_empty() {
        p.push_str("\nWhat the runner has checked itself:\n");
        for c in &work.checked {
            p.push_str(&format!("- {}\n", first_line(c)));
        }
    }
    if !work.claims.is_empty() {
        p.push_str("\nThe claims the runner proved, with what each proof showed:\n");
        for c in &work.claims {
            p.push_str(&format!("- {}\n", c.trim().replace('\n', "\n    ")));
        }
    }
    if let Some(s) = &work.since {
        p.push_str(
            "\nThis is a re-review after a fix. Only the diff of the files changed since the last review is shown \
             below; these files are as the last review read them (its findings stand for them unless the new diff \
             touches what they rely on):\n",
        );
        for u in &s.unchanged {
            p.push_str(&format!("- unchanged: {u}\n"));
        }
        for g in &s.gone {
            p.push_str(&format!("- no longer changed by the step: {g}\n"));
        }
        p.push_str("What the last review found (check each is now fixed, and look for anything the new diff breaks):\n");
        for e in &s.earlier {
            p.push_str(&format!("- {}\n", first_line(e)));
        }
    }
    p.push_str("\nFiles changed in the step:\n");
    if work.diff_lines.is_empty() {
        p.push_str("(none)\n");
    }
    for d in &work.diff_lines {
        p.push_str(&format!("- {d}\n"));
    }
    if work.diff_seen && work.since.is_none() && !work.diff_text.trim().is_empty() {
        p.push_str(
            "\nThe diff: as shown earlier in this session (read the changed files for more).\n",
        );
    } else if !work.diff_text.trim().is_empty() {
        p.push_str(&format!(
            "\n{}:\n{}\n",
            if work.since.is_some() {
                "The diff of the files changed since the last review"
            } else {
                "The diff"
            },
            checks::tail(&work.diff_text, DIFF_IN_PROMPT)
        ));
    }
}

/// One requirement as the spec reviewer answered it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answered {
    pub n: usize,
    pub met: bool,
    /// Why it is met, or what is missing.
    pub why: String,
    /// The command that shows the gap (not met only).
    pub show: String,
}

/// The spec reviewer's answer, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpecAnswer {
    pub reqs: Vec<Answered>,
    /// (clash, brief, file, evidence).
    pub drift: Vec<(String, String, String, String)>,
    pub outside: Vec<String>,
    pub remarks: Vec<String>,
    /// (claim, what its proof does not show).
    pub gaps: Vec<(String, String)>,
}

/// The spec reviewer's answer: per requirement, the drift, coverage gaps, work outside the goal, remarks. None when it
/// cannot be read as a spec review.
pub fn parse_spec(answer: &str) -> Option<SpecAnswer> {
    let v = crate::plan::js::json_in(answer)?;
    if !v.is_object() || (v.get("requirements").is_none() && v.get("drift").is_none()) {
        return None;
    }
    let reqs = v["requirements"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    let n = r["n"].as_u64().or_else(|| r["requirement"].as_u64())? as usize;
                    let met = r["met"].as_bool()?;
                    let why = if met {
                        text(r, "why")
                    } else {
                        first_nonempty(&[text(r, "missing"), text(r, "why")])
                    };
                    let show = if met {
                        String::new()
                    } else {
                        first_nonempty(&[text(r, "show"), text(r, "command")])
                    };
                    Some(Answered { n, met, why, show })
                })
                .collect()
        })
        .unwrap_or_default();
    let drift = v["drift"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|d| match d {
                    Value::String(s) if !s.trim().is_empty() => Some((
                        s.trim().to_string(),
                        String::new(),
                        String::new(),
                        String::new(),
                    )),
                    Value::Object(_) => {
                        let clash = first_nonempty(&[text(d, "clash"), text(d, "what")]);
                        (!clash.is_empty()).then(|| {
                            (
                                clash,
                                text(d, "brief"),
                                text(d, "file"),
                                text(d, "evidence"),
                            )
                        })
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let gaps = v["gaps"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| {
                    let claim = text(g, "claim");
                    let missing = first_nonempty(&[text(g, "missing"), text(g, "why")]);
                    (!claim.is_empty() && !missing.is_empty()).then_some((claim, missing))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(SpecAnswer {
        reqs,
        drift,
        outside: texts(&v["outside"]),
        remarks: texts(&v["remarks"]),
        gaps,
    })
}

fn norm_path(p: &str) -> String {
    p.trim().trim_start_matches("./").replace('\\', "/")
}

/// Whether the diff shows a drift: the file it names is one the step changed, or the text it quotes is in the diff
/// (as written, or without the diff's leading +/-).
pub fn diff_shows(work: &Work, file: &str, evidence: &str) -> bool {
    let file = norm_path(file);
    if !file.is_empty()
        && work.paths.iter().any(|p| {
            let p = norm_path(p);
            p == file || p.ends_with(&format!("/{file}")) || file.ends_with(&format!("/{p}"))
        })
    {
        return true;
    }
    let ev = evidence.trim();
    if ev.is_empty() {
        return false;
    }
    if work.diff_text.contains(ev) {
        return true;
    }
    // A quote over several lines: each of its lines is in the diff, with or without the diff's mark.
    let body: Vec<&str> = work
        .diff_text
        .lines()
        .map(|l| l.strip_prefix(['+', '-']).unwrap_or(l).trim())
        .collect();
    ev.lines()
        .map(|l| l.trim().strip_prefix(['+', '-']).unwrap_or(l.trim()).trim())
        .filter(|l| !l.is_empty())
        .all(|l| body.iter().any(|b| b.contains(l)))
}

/// The reviewer's answer judged mechanically against the items and the diff (the show commands are run later, by
/// `show_gaps`).
pub fn judge_spec(its: &[String], work: &Work, parsed: &SpecAnswer) -> (Vec<Item>, Vec<Drift>) {
    let items = its
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let n = i + 1;
            // The same item answered twice: "not met" stands (a missing part named is not undone by a second "met").
            let answers: Vec<&Answered> = parsed.reqs.iter().filter(|r| r.n == n).collect();
            let not_met = answers
                .iter()
                .find(|r| !r.met && !r.show.is_empty())
                .or_else(|| answers.iter().find(|r| !r.met && !r.why.is_empty()))
                .or_else(|| answers.iter().find(|r| !r.met));
            let mut item = Item {
                n,
                text: t.clone(),
                met: None,
                why: String::new(),
                show: String::new(),
                output: String::new(),
                shown: false,
                why_not: String::new(),
            };
            if let Some(a) = not_met.or_else(|| answers.first()) {
                item.met = Some(a.met);
                item.why = a.why.clone();
                item.show = a.show.clone();
            }
            item
        })
        .collect();
    let drift = parsed
        .drift
        .iter()
        .map(|(clash, brief, file, evidence)| Drift {
            clash: clash.clone(),
            brief: brief.clone(),
            file: file.clone(),
            evidence: evidence.clone(),
            shown: diff_shows(work, file, evidence),
        })
        .collect();
    (items, drift)
}

/// Runs each not-met item's show command itself, under the step's gate: the item is shown (and holds the step) only
/// when the command runs and fails, and not by its own fault (an unknown program, a syntax error). Answers the cost of
/// reading unknown programs.
#[allow(clippy::too_many_arguments)]
pub fn show_gaps(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    db: &Db,
    root: &Path,
    step: &Step,
    check_env: &mut Env,
    items: &mut [Item],
) -> Res<f64> {
    let mut cost = 0.0;
    let unmet = |i: &Item| i.met == Some(false);
    if !items.iter().any(|i| unmet(i) && !i.show.is_empty()) {
        for i in items.iter_mut().filter(|i| unmet(i)) {
            i.why_not = "the reviewer gave no command that shows it".into();
        }
        return Ok(cost);
    }
    let plan = db::plan_get(db, step.plan_id)?;
    let mut gate = Gate::for_step(
        db,
        step.plan_id,
        Some(step.id),
        root,
        &root.join(&plan.file),
    )?;
    let reader = super::judge::Direct::new(env, setup, model, root);
    for i in items.iter_mut().filter(|i| unmet(i)) {
        if i.show.is_empty() {
            i.why_not = "the reviewer gave no command that shows it".into();
            continue;
        }
        let said = gate.command(&i.show, Some(&reader));
        if !said.allowed() {
            i.why_not = format!("the runner cannot run `{}`: {}", i.show, said.message());
            continue;
        }
        let o = checks::run_spec("command", &json!({"command": i.show}), check_env);
        i.output = checks::hide(&o.output, &check_env.vars);
        i.why_not = match o.ok {
            Some(false) if NOT_THE_GAP.iter().any(|t| o.output.contains(t)) => format!(
                "`{}` failed by its own fault: {}",
                i.show,
                first_line(&i.output)
            ),
            Some(false) => String::new(),
            _ => format!("`{}` did not fail when the runner ran it", i.show),
        };
        i.shown = i.why_not.is_empty();
    }
    cost += reader.take().iter().map(|r| r.cost).sum::<f64>();
    Ok(cost)
}

/// The spec review: a question in the step's checker session (`handover::Checker`; Jagnar core's free models when it
/// cannot answer), judged mechanically, each gap it names checked by its own command. With nothing to review against,
/// no model is asked.
#[allow(clippy::too_many_arguments)]
pub fn spec_review(
    chk: &handover::Checker,
    db: &Db,
    root: &Path,
    brief: &Brief,
    step: &Step,
    check_env: &mut Env,
    work: &Work,
) -> Res<Spec> {
    let its = items(step);
    let unanswered = |by: String, cost: f64| Spec {
        items: its
            .iter()
            .enumerate()
            .map(|(i, t)| Item {
                n: i + 1,
                text: t.clone(),
                met: None,
                why: String::new(),
                show: String::new(),
                output: String::new(),
                shown: false,
                why_not: String::new(),
            })
            .collect(),
        by,
        cost,
        ..Default::default()
    };
    if its.is_empty() && !brief_has_direction(brief) {
        return Ok(Spec {
            by: "runner".into(),
            skipped: true,
            ..Default::default()
        });
    }
    let title = format!("Runner: spec review, step {}", step.number);
    let q = |seen: bool| spec_prompt(brief, step, &its, &work.seen(seen));
    Ok(match chk.ask(SPEC_SYSTEM, &title, true, &q) {
        Ok((by, answer, cost)) => match parse_spec(&answer) {
            Some(parsed) => {
                let (mut items, drift) = judge_spec(&its, work, &parsed);
                let shown = show_gaps(
                    chk.env, chk.setup, &chk.model, db, root, step, check_env, &mut items,
                )?;
                Spec {
                    items,
                    drift,
                    outside: parsed.outside,
                    remarks: parsed.remarks,
                    gaps: parsed.gaps,
                    by,
                    compared: true,
                    cost: cost + shown,
                    skipped: false,
                }
            }
            None => unanswered(format!("{by} (its answer could not be read)"), cost),
        },
        Err(e) => unanswered(e, 0.0),
    })
}

// -------------------------------------------------------------------------------------------------------------------
// g. The quality review.
// -------------------------------------------------------------------------------------------------------------------

/// One quality finding as the reviewer gave it, and what the runner found for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    /// `critical`, `major` or `minor` (anything else is read as minor).
    pub severity: String,
    pub file: String,
    pub line: Option<u64>,
    pub finding: String,
    /// The concrete way it fails, as the reviewer named it.
    pub fails: String,
    /// For a critical finding: the reproducing command, what its output must show, and the runner's result.
    pub reproduce: String,
    pub shows: String,
    pub output: String,
    pub confirmed: bool,
    /// Why a critical finding is not confirmed (empty when confirmed or not critical).
    pub why_not: String,
}

impl Finding {
    pub fn critical(&self) -> bool {
        self.severity == "critical"
    }

    /// "src/a.rs:12" (or the file alone, or nothing).
    pub fn place(&self) -> String {
        match (self.file.is_empty(), self.line) {
            (true, _) => String::new(),
            (false, Some(l)) => format!("{}:{l}", self.file),
            (false, None) => self.file.clone(),
        }
    }

    fn named(&self) -> String {
        let at = self.place();
        if at.is_empty() {
            self.finding.clone()
        } else {
            format!("{at}: {}", self.finding)
        }
    }

    /// The line sent back to the session for a confirmed critical finding: what the reproducing command showed opens
    /// it, so a failure that changes reads as changed (the loop guard fingerprints a stage's first line).
    pub fn hold_line(&self) -> String {
        format!(
            "critical finding {}; reproduced by `{}`: {}\n{}",
            self.named(),
            self.reproduce,
            first_line(&self.output),
            checks::tail(&self.output, OUTPUT_IN_FAILURE)
        )
    }

    /// The line for the end report.
    pub fn report_line(&self) -> String {
        if self.critical() {
            format!(
                "critical, not confirmed ({}): {}",
                self.why_not,
                self.named()
            )
        } else {
            format!("{}: {}", self.severity, self.named())
        }
    }
}

/// The quality review's verdict.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quality {
    pub findings: Vec<Finding>,
    pub by: String,
    pub compared: bool,
    /// The review and every reproducing pass.
    pub cost: f64,
    /// True when the step changed nothing to review.
    pub skipped: bool,
}

impl Quality {
    pub fn holds(&self) -> Vec<String> {
        self.findings
            .iter()
            .filter(|f| f.critical() && f.confirmed)
            .map(Finding::hold_line)
            .collect()
    }

    pub fn report(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.compared && !self.skipped {
            out.push(format!("quality review not done: {}", self.by));
        }
        out.extend(
            self.findings
                .iter()
                .filter(|f| !(f.critical() && f.confirmed))
                .map(|f| format!("quality review: {}", f.report_line())),
        );
        out
    }

    /// The review's verdict in a line for the step's done note, which goes into the owner's plan: no reviewer named.
    pub fn evidence(&self) -> String {
        without_reviewer(self.summary(), &self.by)
    }

    pub fn summary(&self) -> String {
        if self.skipped {
            return "quality review: no change to review".into();
        }
        if !self.compared {
            return format!("quality review: not done ({})", self.by);
        }
        let held = self
            .findings
            .iter()
            .filter(|f| f.critical() && f.confirmed)
            .count();
        let reported = self.findings.len() - held;
        format!(
            "quality review: {held} confirmed critical, {reported} for the report (by {})",
            self.by
        )
    }
}

/// The project's own rules: its instruction files for Jagnar's agent and for the run's agent, as they read them.
pub fn project_rules(root: &Path, setup: &TurnSetup) -> String {
    let agent = setup
        .agent_override
        .clone()
        .unwrap_or_else(|| setup.provider.clone());
    let mut seen: Vec<String> = Vec::new();
    let mut out = String::new();
    for provider in ["jagnar", agent.as_str()] {
        let Ok(f) = crate::agent_config::read(provider, "project-instructions", root, Some(root))
        else {
            continue;
        };
        let t = f.text.trim();
        if t.is_empty() || seen.iter().any(|s| s == t) {
            continue;
        }
        seen.push(t.to_string());
        out.push_str(&format!("From {}:\n{t}\n\n", f.path));
    }
    out.trim_end().to_string()
}

/// The question to the quality reviewer.
pub fn quality_prompt(brief: &Brief, step: &Step, rules: &str, work: &Work) -> String {
    let mut p = format!(
        "A coding agent changed the project in step {} (\"{}\"). Review its diff for bugs, unsafe code, smells and \
         the project's own rules. Give each finding a severity:\n\
         - critical: the change is wrong or unsafe now (it crashes, loses or leaks data, opens a security hole, or does \
         not work). A critical finding must name the file and line and a concrete way it fails; it will be reproduced.\n\
         - major: it should be fixed, but nothing fails now.\n\
         - minor: style, naming, a smell.\n\
         Answer with JSON only: {{\"findings\": [{{\"severity\": \"critical\", \"file\": \"src/a.rs\", \"line\": 12, \
         \"finding\": \"...\", \"fails\": \"a concrete way it fails\"}}]}} ({{\"findings\": []}} when there are none).\n\n",
        step.number, step.title
    );
    for d in &brief.constraints {
        p.push_str(&format!("Brief: constraint: {d}\n"));
    }
    if !step.design.is_empty() {
        p.push_str(&format!("The step's design: {}\n", step.design));
    }
    if !rules.is_empty() {
        p.push_str(&format!(
            "\nThe project's own rules:\n{}\n",
            checks::tail(rules, RULES_IN_PROMPT)
        ));
    }
    push_work(&mut p, work);
    p
}

/// The quality reviewer's findings. None when the answer cannot be read as a quality review.
pub fn parse_quality(answer: &str) -> Option<Vec<Finding>> {
    let v = crate::plan::js::json_in(answer)?;
    let a = v.get("findings")?.as_array()?;
    Some(
        a.iter()
            .filter_map(|f| {
                let finding =
                    first_nonempty(&[text(f, "finding"), text(f, "what"), text(f, "issue")]);
                if finding.is_empty() {
                    return None;
                }
                let severity = text(f, "severity").to_lowercase();
                let severity = if SEVERITIES.contains(&severity.as_str()) {
                    severity
                } else {
                    "minor".into()
                };
                let line = f["line"]
                    .as_u64()
                    .or_else(|| f["line"].as_str().and_then(|s| s.trim().parse().ok()));
                Some(Finding {
                    severity,
                    file: norm_path(&text(f, "file")),
                    line,
                    finding,
                    fails: first_nonempty(&[text(f, "fails"), text(f, "how")]),
                    ..Default::default()
                })
            })
            .collect(),
    )
}

/// The question to the reproducing pass: one finding, the step and the diff.
pub fn confirm_prompt(step: &Step, f: &Finding, work: &Work) -> String {
    let mut p = format!(
        "A reviewer reported a critical bug in step {} (\"{}\"):\n{}\nHow it fails: {}\n\n\
         Give one shell command, run from the project folder, that reproduces it: it must exit with an error \
         because of this bug (a test, a probe), and print text that shows the failure. It must not change the \
         project's files. Name that text under shows. When you cannot reproduce it with a command, say so.\n\
         Answer with JSON only: {{\"reproduce\": \"command\", \"shows\": \"text in its output\"}} or {{\"cannot\": \"why\"}}.\n",
        step.number,
        step.title,
        f.named(),
        if f.fails.is_empty() {
            "(not named)"
        } else {
            &f.fails
        }
    );
    push_work(&mut p, work);
    p
}

/// The reproducing pass's answer: Ok((command, shows)) or Err(why it cannot). None when it cannot be read.
pub fn parse_confirm(answer: &str) -> Option<Result<(String, String), String>> {
    let v = crate::plan::js::json_in(answer)?;
    let cmd = first_nonempty(&[text(&v, "reproduce"), text(&v, "command")]);
    if !cmd.is_empty() {
        return Some(Ok((cmd, text(&v, "shows"))));
    }
    let cannot = text(&v, "cannot");
    (!cannot.is_empty() || v.get("cannot").is_some()).then(|| {
        Err(if cannot.is_empty() {
            "the pass could not reproduce it".into()
        } else {
            cannot
        })
    })
}

/// Confirms one critical finding: a separate pass gives the reproducing command, the runner runs it itself under the
/// step's gate. Confirmed only when the command fails and its output shows the named text. Answers the pass's cost.
#[allow(clippy::too_many_arguments)]
pub fn confirm(
    chk: &handover::Checker,
    step: &Step,
    gate: &mut Gate,
    check_env: &mut Env,
    work: &Work,
    f: &mut Finding,
) -> f64 {
    if f.file.is_empty() || f.fails.is_empty() {
        f.why_not = "it names no file or no concrete way it fails".into();
        return 0.0;
    }
    let title = format!("Runner: reproduce a finding, step {}", step.number);
    let (by, answer, cost) = match chk.ask(CONFIRM_SYSTEM, &title, true, &|seen| {
        confirm_prompt(step, f, &work.seen(seen))
    }) {
        Ok(a) => a,
        Err(e) => {
            f.why_not = format!("no reproducing pass answered: {e}");
            return 0.0;
        }
    };
    let (cmd, shows) = match parse_confirm(&answer) {
        Some(Ok(c)) => c,
        Some(Err(why)) => {
            f.why_not = format!("the reproducing pass could not reproduce it: {why}");
            return cost;
        }
        None => {
            f.why_not = format!("the reproducing pass's answer could not be read ({by})");
            return cost;
        }
    };
    f.reproduce = cmd.clone();
    f.shows = shows.clone();
    // A program the parser does not know is read by the same model (the verdict stays the gate's).
    let root = gate.root.clone();
    let reader = super::judge::Direct::new(chk.env, chk.setup, &chk.model, &root);
    let said = gate.command(&cmd, Some(&reader));
    let cost = cost + reader.take().iter().map(|r| r.cost).sum::<f64>();
    if !said.allowed() {
        f.why_not = format!("the runner cannot run `{cmd}`: {}", said.message());
        return cost;
    }
    let o = checks::run_spec("command", &json!({"command": cmd}), check_env);
    f.output = checks::hide(&o.output, &check_env.vars);
    f.why_not = if o.ok != Some(false) {
        format!("`{cmd}` did not fail when the runner ran it")
    } else if shows.is_empty() {
        format!("`{cmd}` failed, but the pass named no text that shows this bug")
    } else if !o.output.contains(&shows) {
        format!("`{cmd}` failed, but its output does not show \"{shows}\"")
    } else {
        String::new()
    };
    f.confirmed = f.why_not.is_empty();
    cost
}

/// The quality review: the reviewer reads the diff and the rules, then every critical finding goes to its own
/// reproducing pass, run by the runner. With no change, no model is asked.
#[allow(clippy::too_many_arguments)]
pub fn quality_review(
    chk: &handover::Checker,
    db: &Db,
    root: &Path,
    brief: &Brief,
    step: &Step,
    check_env: &mut Env,
    work: &Work,
) -> Res<Quality> {
    if work.paths.is_empty() {
        return Ok(Quality {
            by: "runner".into(),
            skipped: true,
            ..Default::default()
        });
    }
    let rules = project_rules(root, chk.setup);
    let title = format!("Runner: quality review, step {}", step.number);
    let q = |seen: bool| quality_prompt(brief, step, &rules, &work.seen(seen));
    let (by, answer, cost) = match chk.ask(QUALITY_SYSTEM, &title, true, &q) {
        Ok(a) => a,
        Err(e) => {
            return Ok(Quality {
                by: e,
                ..Default::default()
            });
        }
    };
    let Some(mut findings) = parse_quality(&answer) else {
        return Ok(Quality {
            by: format!("{by} (its answer could not be read)"),
            cost,
            ..Default::default()
        });
    };
    let mut total = cost;
    if findings.iter().any(Finding::critical) {
        let plan = db::plan_get(db, step.plan_id)?;
        let mut gate = Gate::for_step(
            db,
            step.plan_id,
            Some(step.id),
            root,
            &root.join(&plan.file),
        )?;
        for f in findings.iter_mut().filter(|f| f.critical()) {
            total += confirm(chk, step, &mut gate, check_env, work, f);
        }
    }
    Ok(Quality {
        findings,
        by,
        compared: true,
        cost: total,
        skipped: false,
    })
}

// -------------------------------------------------------------------------------------------------------------------
// The timeline.
// -------------------------------------------------------------------------------------------------------------------

/// Writes the spec review into the run's timeline: the verdict item by item, then a line per missing requirement a
/// command showed and per drift the diff shows (report only).
pub fn record_spec(db: &Db, plan_id: i64, run_id: &str, step: &Step, s: &Spec) -> Res<()> {
    let add = |event: &str, reason: &str, data: Value| {
        db::timeline_add(
            db,
            plan_id,
            Some(run_id),
            Some(step.id),
            "runner",
            event,
            reason,
            &data,
        )
        .map(|_| ())
    };
    let items: Vec<Value> = s
        .items
        .iter()
        .map(|i| json!({"n": i.n, "requirement": i.text, "met": i.met, "why": i.why, "show": i.show, "shown": i.shown, "why_not": i.why_not}))
        .collect();
    let drift: Vec<Value> = s
        .drift
        .iter()
        .map(|d| json!({"clash": d.clash, "brief": d.brief, "file": d.file, "evidence": d.evidence, "shown": d.shown}))
        .collect();
    add(
        SPEC_EVENT,
        &format!("step {}: {}", step.number, s.summary()),
        json!({"by": s.by, "compared": s.compared, "cost_usd": s.cost, "requirements": items, "drift": drift, "gaps": s.gaps, "outside": s.outside, "remarks": s.remarks}),
    )?;
    for i in s.items.iter().filter(|i| i.met == Some(false) && i.shown) {
        add(
            MISSING_EVENT,
            &format!("requirement {} is not done: {}", i.n, i.why),
            json!({"n": i.n, "requirement": i.text, "missing": i.why, "show": i.show, "output": checks::tail(&i.output, OUTPUT_KEPT)}),
        )?;
    }
    for d in s.drift.iter().filter(|d| d.shown) {
        add(
            DRIFT_EVENT,
            &d.line(),
            json!({"clash": d.clash, "brief": d.brief, "file": d.file, "evidence": d.evidence}),
        )?;
    }
    Ok(())
}

/// Writes the quality review into the run's timeline: the findings with their severity, then a line per critical
/// finding, confirmed or not, with its reproducing command and output.
pub fn record_quality(db: &Db, plan_id: i64, run_id: &str, step: &Step, q: &Quality) -> Res<()> {
    let add = |event: &str, reason: &str, data: Value| {
        db::timeline_add(
            db,
            plan_id,
            Some(run_id),
            Some(step.id),
            "runner",
            event,
            reason,
            &data,
        )
        .map(|_| ())
    };
    let findings: Vec<Value> = q
        .findings
        .iter()
        .map(|f| json!({"severity": f.severity, "file": f.file, "line": f.line, "finding": f.finding, "fails": f.fails}))
        .collect();
    add(
        QUALITY_EVENT,
        &format!("step {}: {}", step.number, q.summary()),
        json!({"by": q.by, "compared": q.compared, "cost_usd": q.cost, "findings": findings}),
    )?;
    for f in q.findings.iter().filter(|f| f.critical()) {
        let data = json!({
            "finding": f.finding, "file": f.file, "line": f.line, "fails": f.fails, "reproduce": f.reproduce,
            "shows": f.shows, "output": checks::tail(&f.output, OUTPUT_KEPT), "why_not": f.why_not,
        });
        if f.confirmed {
            add(CONFIRMED_EVENT, first_line(&f.hold_line()), data)?;
        } else {
            add(NOT_CONFIRMED_EVENT, &f.report_line(), data)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
