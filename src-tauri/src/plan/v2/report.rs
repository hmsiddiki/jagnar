//! The end report of a run and the owner's end choice (docs/RUNNER-V2.md section 10, "The end report"; section 13,
//! "Finish with evidence"; PLAN-RUNNER-V2 step 27). Everything is read from the v2 rows and the run's timeline, never
//! from a second record:
//!
//! - each step with its **evidence** (what the runner checked when it marked the step done) and its checks with their
//!   last results and test counts;
//! - each step set aside, with why (its question, or the doctor's diagnosis), and the steps still left;
//! - each claim no proof could check, the quality review's non-critical findings, the decisions the steps made for
//!   the owner (with why), and the **eyes list**: what only a person can check;
//! - the tests that already failed at the clean start (known, not caused by the run);
//! - cost and time per step and for the run (information only, never a limit);
//! - the **merge risk**: low, medium or high, judged by code from what the run changed and what the runner proved, with
//!   every reason and how it is judged (`judge`).
//!
//! Then the end choice, which is the owner's and is written into the timeline (`choose`): **apply the copy** (a
//! copy-first run), **open a PR** (offered only when the project has a GitHub remote and gh works on this computer;
//! never assumed, `Forge`), or **keep** the work for later. Git stays optional: a project without git gets the report
//! and the other choices, and the report says why no PR is offered.

use super::db::{self, Check, Event, Res, Status, Step};
use super::screen::{self, RunLine, Spend};
use super::{audit, baseline, blockers, claims, retro, review, run as v2run, runjudge, view};
use crate::store::Db;
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The owner's end choice in the timeline.
pub const CHOICE_EVENT: &str = "end_choice";
/// An end choice that could not be carried out (said, nothing recorded as chosen).
pub const CHOICE_FAILED_EVENT: &str = "end_choice_failed";

/// How much of a check's output the report shows.
const OUTPUT_SHOWN: usize = 400;

/// One check and its last result.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckLine {
    pub kind: String,
    /// The check in plain words.
    pub what: String,
    /// passed / failed / eyes / not_run / not_runnable
    pub result: String,
    /// For a tests check: how many ran and failed, when the runner read the count.
    pub ran: Option<u64>,
    pub failed: Option<u64>,
    /// The end of its last output.
    pub output: String,
    pub at: Option<i64>,
}

/// One step in the report.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepReport {
    pub step: String,
    pub title: String,
    /// open / working / done / set_aside / waiting / skipped
    pub status: String,
    /// Done in the run the report is about (false: done in an earlier run, or not done).
    pub done_here: bool,
    /// What the runner checked when it marked the step done.
    pub evidence: Vec<String>,
    pub checks: Vec<CheckLine>,
    /// What its attempts in this run cost and how long they worked (seconds).
    pub usd: f64,
    pub secs: i64,
    /// The tokens its turns used in this run.
    pub tokens: i64,
    /// What the plan's judge used on this step in this run (lanes plan step 11b); the cost is part of the step's
    /// own when the judge was asked while the step was verified, else it shows in the run's total only.
    pub judge: AuditUse,
    /// What the reviewers used on this step in this run (the handover, spec and quality reviews, the readers).
    pub review: AuditUse,
}

/// What the judge's or the reviewers' turns used for one step or the whole plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditUse {
    pub usd: f64,
    pub tokens: i64,
    pub secs: f64,
    pub turns: i64,
}

impl AuditUse {
    fn add(&mut self, s: &audit::Sum) {
        self.usd += s.cost;
        self.tokens += s.tokens;
        self.secs += s.seconds;
        self.turns += s.turns;
    }
}

/// A line of the report that belongs to a step ("" for the whole plan).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub step: String,
    pub text: String,
}

/// A file the run changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changed {
    pub path: String,
    /// added / changed / deleted
    pub kind: String,
}

/// What the run changed, and where that was read from.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Touched {
    pub files: Vec<Changed>,
    /// False: what changed could not be read (said in `from`).
    pub read: bool,
    /// Where it was read from, or why it could not be, in plain words.
    pub from: String,
}

/// The merge risk.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Risk {
    /// low / medium / high
    pub level: String,
    /// Every reason, in plain words.
    pub reasons: Vec<String>,
    /// How it is judged, in plain words.
    pub how: String,
}

/// The run's copy (copy-first runs).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyLine {
    pub id: String,
    /// working / kept / applied / thrown
    pub status: String,
    pub path: String,
}

/// One end choice the owner can make now.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    /// apply / pr / keep
    pub id: String,
    pub label: String,
    pub text: String,
}

/// The end choice the owner made, as the timeline has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    pub choice: String,
    pub said: String,
    /// The PR's address for a PR.
    pub url: String,
    pub at: i64,
}

/// The end of the report: what the owner can choose now.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct End {
    pub choices: Vec<Choice>,
    /// The newest choice made for this run, if any.
    pub chosen: Option<Chosen>,
    pub copy: Option<CopyLine>,
    /// Whether a PR can be opened, and why (not), in plain words.
    pub git: String,
}

/// The end report of a run.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub plan_id: i64,
    pub title: String,
    pub run: RunLine,
    /// The run has ended (false: it is still at work and this is what is known so far).
    pub ended: bool,
    /// finished / waiting / stopped / paused / running
    pub status: String,
    /// The run's own sentence when it stopped or paused.
    pub message: String,
    pub steps: Vec<StepReport>,
    pub set_aside: Vec<Item>,
    /// Steps that wait for the owner: the owner chose to leave them open (what is ready), or to do them.
    #[serde(default)]
    pub for_owner: Vec<Item>,
    /// Steps not done and not set aside, with why.
    pub left: Vec<Item>,
    pub not_verified: Vec<Item>,
    /// Claims no proof backed on steps that are done with every check green: shown folded, they do not count as not
    /// proved and do not raise the merge risk.
    pub unchecked_extra: Vec<Item>,
    /// Tests or checks that already failed at the clean start (not caused by the run).
    pub known: Vec<String>,
    /// What the clean start said.
    pub clean_start: String,
    pub findings: Vec<Item>,
    pub decisions: Vec<Item>,
    /// What only a person can check.
    pub eyes: Vec<Item>,
    /// The plan's own Done-when checks and their last results.
    pub plan_checks: Vec<CheckLine>,
    pub spend: Vec<Spend>,
    /// The judge's and the reviewers' use in this run over all steps and the plan's own questions.
    pub judge_total: AuditUse,
    pub review_total: AuditUse,
    /// The slim meter of the run over all its steps and the plan's own questions (PLAN-SLIM step 9); each step's is
    /// on its spend line.
    pub meter: super::meter::Meter,
    pub run_usd: f64,
    pub usd: f64,
    /// How long the run took (seconds; so far, while it is at work).
    pub secs: i64,
    pub changed: Touched,
    pub risk: Risk,
    /// The run's retro (`retro.rs`): the project's findings and the runner's mistakes as baseline scenarios. None
    /// until the retro has run.
    pub retro: Option<retro::Retro>,
    pub end: End,
    /// The plan's judge at the run's end (step 47a): its model, and its last verdict with what is still open.
    pub judge: JudgeEnd,
    /// Every question the plan's judge settled alone in this run (step 52), with what it rested on; the owner may
    /// overturn each (`runjudge::overturn`).
    pub judged: Vec<runjudge::Judged>,
}

/// The plan's judge as the run's end left it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JudgeEnd {
    pub model: String,
    /// The judge ran on a free model (it brings more questions to the owner).
    pub free: bool,
    /// Its last verdict on the plan (empty: none was given, as the run did not finish every step or no judge
    /// answered).
    pub verdict: String,
    pub still_open: Vec<String>,
}

/// Opening a pull request: whether the project can have one, and making it. The real one is `GhForge` (git and the
/// GitHub command line); tests use a fake and never reach GitHub.
pub trait Forge {
    /// The GitHub remote's name when the project at `root` has one and gh works on this computer; else why not, in
    /// plain words.
    fn github(&self, root: &Path) -> Result<String, String>;
    /// Opens the pull request from `root`'s repository without touching its work tree; answers the PR's address.
    fn open_pr(&self, root: &Path, pr: &PullRequest) -> Result<String, String>;
}

/// One file of a pull request: its path in the project and its new content (None: deleted).
#[derive(Clone, Debug, PartialEq)]
pub struct PrFile {
    pub path: String,
    pub content: Option<Vec<u8>>,
}

/// What a pull request is made of, written from the run's report and timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct PullRequest {
    pub remote: String,
    pub branch: String,
    pub title: String,
    /// The commit message: the title and the changelog.
    pub message: String,
    pub body: String,
    pub files: Vec<PrFile>,
}

// --- reading the report ------------------------------------------------------------------------------------------

fn run_line(db: &Db, plan_id: i64, run_id: Option<&str>) -> Res<Option<RunLine>> {
    let Some(id) = run_id.filter(|r| !r.is_empty()) else {
        return screen::newest_run(db, plan_id);
    };
    db.conn()
        .query_row(
            "SELECT id, status, started_at, ended_at FROM v2_runs WHERE plan_id = ?1 AND id = ?2",
            rusqlite::params![plan_id, id],
            |r| {
                Ok(RunLine {
                    id: r.get(0)?,
                    status: r.get(1)?,
                    started_at: r.get(2)?,
                    ended_at: r.get(3)?,
                })
            },
        )
        .optional()
}

/// The copy a run worked in: the copy id its timeline names.
pub fn copy_id(db: &Db, run_id: &str) -> Res<Option<String>> {
    Ok(db::timeline_of_run(db, run_id)?
        .iter()
        .rev()
        .find(|e| e.event == "copy_first")
        .and_then(|e| e.data["copy"].as_str().map(str::to_string)))
}

fn copy_line(id: &str) -> Option<CopyLine> {
    let st = crate::copy_first::load(id)?;
    Some(CopyLine {
        id: id.to_string(),
        status: st.status,
        path: st.copy,
    })
}

fn copy_open(c: &Option<CopyLine>) -> bool {
    c.as_ref()
        .is_some_and(|c| matches!(c.status.as_str(), "working" | "kept"))
}

fn as_changed(c: &[crate::snapshots::Change]) -> Vec<Changed> {
    c.iter()
        .map(|c| Changed {
            path: c.path.clone(),
            kind: c.kind.to_string(),
        })
        .collect()
}

/// What the run changed: in a copy that is still open, the copy compared with the project as it was copied; else the
/// project compared with its return point from before the run. With neither, it is said that it could not be read.
pub fn touched(run_id: &str, copy: &Option<CopyLine>, plan_file: &str) -> Touched {
    let plan_file = plan_file.replace('\\', "/");
    let skip =
        |p: &str| p == crate::copy_first::MARKER || (!plan_file.is_empty() && p == plan_file);
    if copy_open(copy)
        && let Some(st) = copy.as_ref().and_then(|c| crate::copy_first::load(&c.id))
    {
        return match crate::snapshots::changes(
            Path::new(&st.copy),
            &st.snapshot,
            &st.also,
            false,
            &skip,
        ) {
            Ok(c) => Touched {
                files: as_changed(&c.changes),
                read: true,
                from: "the copy, compared with the project as it was when the copy was made".into(),
            },
            Err(e) => Touched {
                files: vec![],
                read: false,
                from: format!("what changed on the copy could not be read: {e}"),
            },
        };
    }
    if let Some(p) = crate::return_points::load(run_id) {
        return match crate::snapshots::changes(
            Path::new(&p.root),
            &p.snapshot,
            &p.also,
            false,
            &skip,
        ) {
            Ok(c) => Touched {
                files: as_changed(&c.changes),
                read: true,
                from: "the project, compared with its return point from before the run".into(),
            },
            Err(e) => Touched {
                files: vec![],
                read: false,
                from: format!("what changed could not be read: {e}"),
            },
        };
    }
    Touched {
        files: vec![],
        read: false,
        from: "no record of the files from before the run was found".into(),
    }
}

/// The end report of the run `run_id` (None: the plan's newest run), with what changed read from the copy or the
/// return point and whether a PR can be opened asked of `forge`. None when the plan has no run yet.
pub fn report(
    db: &Db,
    plan_id: i64,
    run_id: Option<&str>,
    root: &Path,
    forge: &dyn Forge,
) -> Res<Option<Report>> {
    let Some(run) = run_line(db, plan_id, run_id)? else {
        return Ok(None);
    };
    let plan = db::plan_get(db, plan_id)?;
    let copy = copy_id(db, &run.id)?.and_then(|id| copy_line(&id));
    let changed = touched(&run.id, &copy, &plan.file);
    let github = forge.github(root);
    assemble(db, plan_id, &run.id, changed, copy, github).map(Some)
}

fn check_line(c: &Check, counts: &HashMap<i64, (Option<u64>, Option<u64>)>) -> CheckLine {
    let result = match c.last_ok {
        Some(true) => "passed",
        Some(false) => "failed",
        None if c.kind == "eyes" => "eyes",
        None if c.last_run_at.is_none() && c.kind != "words" => "not_run",
        None => "not_runnable",
    };
    let (ran, failed) = counts.get(&c.id).copied().unwrap_or((None, None));
    CheckLine {
        kind: c.kind.clone(),
        what: view::check_words(c),
        result: result.into(),
        ran,
        failed,
        output: super::checks::tail(&c.last_output, OUTPUT_SHOWN),
        at: c.last_run_at,
    }
}

fn pairs(v: &Value) -> Vec<Item> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let step = p.get(0)?.as_str()?.to_string();
                    let text = p.get(1)?.as_str()?.to_string();
                    Some(Item { step, text })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn number_of(steps: &[Step], id: Option<i64>) -> String {
    id.and_then(|id| steps.iter().find(|s| s.id == id))
        .map(|s| s.number.clone())
        .unwrap_or_default()
}

/// What each ended run spent outside its steps: the cost its run_ended line gives less what the steps' tries of that
/// run spent (counted as `screen::spend` counts them), never below nothing.
fn outside_steps(db: &Db, steps: &[Step], events: &[Event]) -> Res<HashMap<String, f64>> {
    let mut in_steps: HashMap<String, f64> = HashMap::new();
    for s in steps.iter().filter(|s| !s.archived) {
        for a in db::attempts(db, s.id)? {
            *in_steps.entry(a.run_id).or_default() += a.cost;
        }
    }
    let mut out = HashMap::new();
    for e in events.iter().filter(|e| e.event == "run_ended") {
        let (Some(run), Some(total)) = (e.run_id.as_ref(), e.data["cost_usd"].as_f64()) else {
            continue;
        };
        let rest = (total - in_steps.get(run).copied().unwrap_or(0.0)).max(0.0);
        // A run that ended twice counts its newest line.
        out.insert(run.clone(), rest);
    }
    Ok(out)
}

/// Builds the report from the rows, with what changed (`changed`), the run's copy and whether a PR can be opened
/// (`github`: the remote, or why not). Read only: nothing here writes a row.
pub fn assemble(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    changed: Touched,
    copy: Option<CopyLine>,
    github: Result<String, String>,
) -> Res<Report> {
    let plan = db::plan_get(db, plan_id)?;
    let run = run_line(db, plan_id, Some(run_id))?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let ended = run.ended_at.is_some() && run.status != "running";
    let steps = db::steps(db, plan_id)?;
    let shown: Vec<&Step> = steps
        .iter()
        .filter(|s| !s.archived && s.status != Status::Dropped)
        .collect();
    let events = db::timeline(db, plan_id, 0)?;
    let in_run: Vec<&Event> = events
        .iter()
        .filter(|e| e.run_id.as_deref() == Some(run_id))
        .collect();
    let end_line = in_run
        .iter()
        .rev()
        .find(|e| e.event == "run_ended")
        .copied();
    let now = crate::store::now();

    // Test counts of each check, from its newest result line.
    let mut counts: HashMap<i64, (Option<u64>, Option<u64>)> = HashMap::new();
    for e in events
        .iter()
        .filter(|e| e.event == "check_passed" || e.event == "check_failed")
    {
        if let Some(id) = e.data["check_id"].as_i64() {
            counts.insert(id, (e.data["ran"].as_u64(), e.data["failed"].as_u64()));
        }
    }

    // What the judge and the reviewers used, per step (lanes plan step 11b).
    let audited = audit::sums(db, run_id)?;
    let (mut judge_total, mut review_total) = (AuditUse::default(), AuditUse::default());
    for (_, kind, sum) in &audited {
        match kind.as_str() {
            audit::JUDGE => judge_total.add(sum),
            _ => review_total.add(sum),
        }
    }

    // Each step: evidence, checks, cost and time in this run.
    let mut out_steps = Vec::new();
    let mut eyes = Vec::new();
    let mut failing = Vec::new();
    for s in &shown {
        let done_line = events
            .iter()
            .rev()
            .find(|e| e.step_id == Some(s.id) && e.event == "step_done");
        let done_here = s.status == Status::Done
            && done_line.is_some_and(|e| e.run_id.as_deref() == Some(run_id));
        let mut evidence: Vec<String> = done_line
            .and_then(|e| e.data["evidence"].as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if evidence.is_empty() && s.status == Status::Done && !s.done_note.trim().is_empty() {
            evidence.push(s.done_note.trim().to_string());
        }
        let checks: Vec<CheckLine> = db::checks(db, plan_id, Some(s.id))?
            .iter()
            .map(|c| check_line(c, &counts))
            .collect();
        for c in &checks {
            if c.result == "eyes" {
                eyes.push(Item {
                    step: s.number.clone(),
                    text: c.what.clone(),
                });
            }
            if c.result == "failed" && s.status == Status::Done {
                failing.push(format!("step {}: {}", s.number, c.what));
            }
        }
        let attempts: Vec<db::Attempt> = db::attempts(db, s.id)?
            .into_iter()
            .filter(|a| a.run_id == run_id)
            .collect();
        let (mut judge, mut review) = (AuditUse::default(), AuditUse::default());
        for (sid, kind, sum) in &audited {
            if *sid == Some(s.id) {
                match kind.as_str() {
                    audit::JUDGE => judge.add(sum),
                    _ => review.add(sum),
                }
            }
        }
        let usd = attempts.iter().map(|a| a.cost).sum();
        let tokens = attempts.iter().map(|a| a.usage.tokens()).sum();
        let secs = attempts
            .iter()
            .map(|a| (a.ended_at.or(run.ended_at).unwrap_or(now) - a.started_at).max(0))
            .sum();
        out_steps.push(StepReport {
            step: s.number.clone(),
            title: s.title.clone(),
            status: s.status.as_str().into(),
            done_here,
            evidence,
            checks,
            usd,
            secs,
            tokens,
            judge,
            review,
        });
    }
    let plan_checks: Vec<CheckLine> = db::checks(db, plan_id, None)?
        .iter()
        .map(|c| check_line(c, &counts))
        .collect();
    for c in &plan_checks {
        if c.result == "eyes" {
            eyes.push(Item {
                step: String::new(),
                text: c.what.clone(),
            });
        }
        if c.result == "failed" {
            failing.push(format!("the plan's check: {}", c.what));
        }
    }

    // Set aside: why, from the newest line that set it aside (it names the question or the doctor's diagnosis), with
    // the open question it waits for.
    let open = db::blockers_open(db, plan_id)?;
    let mut set_aside = Vec::new();
    let mut for_owner = Vec::new();
    let mut left = Vec::new();
    for s in &shown {
        match s.status {
            Status::SetAside => {
                let mut why = events
                    .iter()
                    .rev()
                    .find(|e| e.step_id == Some(s.id) && e.event == "step_set_aside")
                    .map(screen::words)
                    .unwrap_or_else(|| "set aside".into());
                for b in open.iter().filter(|b| b.step_id == Some(s.id)) {
                    why.push_str(&format!(
                        "; waits for {}: {}",
                        blockers::kind_words(&b.kind),
                        b.need.trim()
                    ));
                }
                set_aside.push(Item {
                    step: s.number.clone(),
                    text: why,
                });
            }
            Status::Waiting => {
                let ready = db::owner_step(db, s.id)?
                    .map(|o| o.ready)
                    .unwrap_or_default();
                for_owner.push(Item {
                    step: s.number.clone(),
                    text: if ready.trim().is_empty() {
                        "waits for you: the step is yours to do".into()
                    } else {
                        format!("waits for you: {}", ready.trim())
                    },
                });
            }
            Status::Skipped => for_owner.push(Item {
                step: s.number.clone(),
                text: "you chose to do this one yourself; the run did not touch it".into(),
            }),
            Status::Open | Status::Working => {
                let why = end_line
                    .and_then(|e| {
                        pairs(&e.data["waiting"])
                            .into_iter()
                            .find(|i| i.step == s.number)
                    })
                    .map(|i| i.text)
                    .unwrap_or_else(|| {
                        if s.status == Status::Working {
                            "at work".into()
                        } else {
                            "not started".into()
                        }
                    });
                left.push(Item {
                    step: s.number.clone(),
                    text: why,
                });
            }
            _ => {}
        }
    }

    // Claims no proof could check and the review findings that hold nothing: as the run's end line has them; while the
    // run is at work, from their own timeline lines.
    // A claim the runner itself said does not hold the step (about the diff the report shows, or a fact about the
    // setup) is not reported as not proved: it waits for nothing.
    let (mut not_verified, findings) = match end_line {
        Some(e) => (
            pairs(&e.data["not_verified"]),
            pairs(&e.data["review_findings"]),
        ),
        None => {
            let of = |event: &str| -> Vec<Item> {
                in_run
                    .iter()
                    .filter(|e| e.event == event)
                    .map(|e| Item {
                        step: number_of(&steps, e.step_id),
                        text: screen::words(e),
                    })
                    .collect()
            };
            let mut claims_open = of(claims::NOT_VERIFIED_EVENT);
            // The one line of a step's claims with no proof gives each claim.
            for e in in_run.iter().filter(|e| e.event == claims::NO_PROOF_EVENT) {
                for c in e.data["claims"].as_array().into_iter().flatten() {
                    claims_open.push(Item {
                        step: number_of(&steps, e.step_id),
                        text: format!("{} (no proof given)", c["claim"].as_str().unwrap_or("")),
                    });
                }
            }
            (claims_open, of(review::NOT_CONFIRMED_EVENT))
        }
    };
    not_verified.retain(|i| !i.text.contains(claims::HOLDS_NOTHING));
    let owner_facts: Vec<String> = db::facts(db, plan_id)?
        .into_iter()
        .filter(|f| f.kind == runjudge::OWNER_FACT)
        .map(|f| f.text)
        .collect();
    let (not_verified, unchecked_extra) = settle(not_verified, &out_steps, &owner_facts);
    let decisions = v2run::decisions(db, plan_id, run_id)?
        .into_iter()
        .map(|(step, text)| Item { step, text })
        .collect();

    // Known failures from the clean start.
    let start = baseline::load(db, run_id)?;
    let mut known = Vec::new();
    for s in &start {
        let failing_items: Vec<&String> = s
            .items
            .iter()
            .filter(|(_, ok)| !**ok)
            .map(|(k, _)| k)
            .collect();
        if failing_items.is_empty() && !s.exit_ok {
            known.push(format!("`{}` already failed at the start", s.command));
        }
        for t in failing_items {
            known.push(format!("{t} (`{}`)", s.command));
        }
    }
    let clean_start = in_run
        .iter()
        .find(|e| e.event == "clean_start")
        .map(|e| screen::words(e))
        .unwrap_or_else(|| "no clean start was taken in this run".into());

    let (mut spend, mut run_usd, mut usd) = screen::spend(db, &steps, Some(run_id), !ended)?;
    // What a run spent outside its steps (the plan's judge, its end fixes): its run_ended total less its steps' tries,
    // per run. Its own line, so the report's total is the run's own and the parts add up.
    let outside = outside_steps(db, &steps, &events)?;
    let metered = super::meter::of_run(db, run_id)?;
    let all_outside: f64 = outside.values().sum();
    if all_outside > 0.0 {
        let this = outside.get(run_id).copied().unwrap_or(0.0);
        spend.push(Spend {
            step: String::new(),
            title: "judge and reviews outside the steps".into(),
            status: String::new(),
            run_usd: this,
            usd: all_outside,
            at_work: false,
            run_tokens: 0,
            run_secs: 0.0,
            meter: metered.get(&None).copied().unwrap_or_default(),
        });
        run_usd += this;
        usd += all_outside;
    }
    let secs = (run.ended_at.unwrap_or(now) - run.started_at).max(0);

    let facts = Facts {
        failing: &failing,
        not_verified: &not_verified,
        eyes: &eyes,
        findings: &findings,
        left: set_aside.len() + for_owner.len() + left.len() > 0,
        whole_tests: start.iter().any(|s| s.kind == "tests"),
    };
    let risk = judge(&changed, &facts);
    let end = end_of(&in_run, ended, copy, github);
    let retro = retro::load(db, run_id)?;
    // What the judge settled alone in this stretch of the plan: a plan that waited for the owner went on in a new run,
    // and the decisions of the runs before it belong in this report too.
    let mut judged = Vec::new();
    for r in db::runs_since_finished(db, plan_id, run_id)? {
        judged.extend(runjudge::judged(db, plan_id, Some(&r))?);
    }

    Ok(Report {
        judged,
        plan_id,
        title: plan.title,
        status: if ended {
            end_line
                .and_then(|e| e.data["status"].as_str())
                .unwrap_or(&run.status)
                .to_string()
        } else {
            "running".into()
        },
        message: end_line
            .and_then(|e| e.data["message"].as_str())
            .unwrap_or("")
            .to_string(),
        run,
        ended,
        steps: out_steps,
        set_aside,
        for_owner,
        left,
        not_verified,
        unchecked_extra,
        known,
        clean_start,
        findings,
        decisions,
        eyes,
        plan_checks,
        spend,
        judge_total,
        review_total,
        meter: super::meter::total(&metered),
        run_usd,
        usd,
        secs,
        changed,
        risk,
        retro,
        end,
        judge: JudgeEnd {
            model: end_line
                .and_then(|e| e.data["judge_model"].as_str())
                .unwrap_or("")
                .to_string(),
            free: end_line
                .and_then(|e| e.data["judge_free"].as_bool())
                .unwrap_or(false),
            verdict: end_line
                .and_then(|e| e.data["last_verdict"].as_str())
                .unwrap_or("")
                .to_string(),
            still_open: end_line
                .and_then(|e| e.data["still_open"].as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        },
    })
}

// --- merge risk --------------------------------------------------------------------------------------------------

/// What the runner proved and did not, for the merge risk.
pub struct Facts<'a> {
    /// Checks of done steps (or the plan's own) that fail now.
    pub failing: &'a [String],
    pub not_verified: &'a [Item],
    pub eyes: &'a [Item],
    pub findings: &'a [Item],
    /// Steps are set aside or left: the work is not the whole plan.
    pub left: bool,
    /// The clean start ran the project's tests, so every step was checked against the whole project.
    pub whole_tests: bool,
}

/// The parts of a project where a wrong change costs most, by the file's path.
const AREAS: &[(&str, &[&str])] = &[
    (
        "the database",
        &[
            "migration",
            "migrations",
            "schema",
            "sql",
            "database",
            "db",
            "seed",
            "seeds",
        ],
    ),
    (
        "sign-in and security",
        &[
            "auth",
            "login",
            "logout",
            "password",
            "passwords",
            "session",
            "sessions",
            "token",
            "tokens",
            "permission",
            "permissions",
            "security",
            "secret",
            "secrets",
            "oauth",
            "credential",
            "credentials",
            "env",
            "keychain",
            "csrf",
        ],
    ),
    (
        "money",
        &[
            "payment", "payments", "billing", "checkout", "invoice", "invoices", "stripe",
            "paypal", "refund", "refunds",
        ],
    ),
    (
        "the build and release setup",
        &[
            "cargo",
            "package",
            "lock",
            "dockerfile",
            "makefile",
            "workflows",
            "deploy",
            "release",
            "build",
            "composer",
            "gradle",
            "podfile",
            "pubspec",
            "tauri",
        ],
    ),
];

/// The sensitive parts a path touches (`AREAS`), judged from the path's parts.
pub fn areas(path: &str) -> Vec<&'static str> {
    let lower = path.to_lowercase();
    let parts: Vec<&str> = lower
        .split(['/', '\\', '.', '_', '-', ' '])
        .filter(|p| !p.is_empty())
        .collect();
    AREAS
        .iter()
        .filter(|(_, marks)| parts.iter().any(|p| marks.contains(p)))
        .map(|(name, _)| *name)
        .collect()
}

/// How the merge risk is judged, said with every report.
pub const RISK_HOW: &str = "Judged by code, from what the run changed and what the runner proved. High: a check of a \
     done step (or the plan's own) fails now, or a sensitive part (the database, sign-in and security, money, the \
     build and release setup) changed while something is not proved (a claim no proof could check, or a check only a \
     person can do). Medium: a sensitive part changed, files were removed, something is not proved, the reviews left \
     findings, part of the plan is not done, the project has no tests the runner could run on the whole of it, or what \
     changed could not be read. Low: none of these.";

/// The merge risk from what changed and what was proved.
pub fn judge(t: &Touched, f: &Facts) -> Risk {
    let mut high = Vec::new();
    let mut medium = Vec::new();
    let mut by_area: Vec<(&str, Vec<&str>)> = Vec::new();
    for c in &t.files {
        for a in areas(&c.path) {
            match by_area.iter_mut().find(|(n, _)| *n == a) {
                Some((_, paths)) => paths.push(&c.path),
                None => by_area.push((a, vec![&c.path])),
            }
        }
    }
    let unproved = !f.not_verified.is_empty() || !f.eyes.is_empty();
    for fail in f.failing {
        high.push(format!("fails now: {fail}"));
    }
    for (area, paths) in &by_area {
        let line = format!("touches {area}: {}", paths.join(", "));
        if unproved {
            high.push(format!("{line}, and not everything is proved"));
        } else {
            medium.push(line);
        }
    }
    let removed: Vec<&str> = t
        .files
        .iter()
        .filter(|c| c.kind == "deleted")
        .map(|c| c.path.as_str())
        .collect();
    if !removed.is_empty() {
        medium.push(format!("removes files: {}", removed.join(", ")));
    }
    for i in f.not_verified {
        medium.push(format!("not proved (step {}): {}", i.step, i.text));
    }
    for i in f.eyes {
        let whose = if i.step.is_empty() {
            "the plan".to_string()
        } else {
            format!("step {}", i.step)
        };
        medium.push(format!("only a person can check ({whose}): {}", i.text));
    }
    if !f.findings.is_empty() {
        medium
            .push("the reviews left findings that hold nothing; read them before you merge".into());
    }
    if f.left {
        medium.push("part of the plan is not done (steps set aside or left)".into());
    }
    if !f.whole_tests {
        medium.push("the project has no tests the runner could run on the whole of it; each step was judged by its own checks".into());
    }
    if !t.read {
        medium.push(format!("what changed could not be read: {}", t.from));
    }
    let level = if !high.is_empty() {
        "high"
    } else if !medium.is_empty() {
        "medium"
    } else {
        "low"
    };
    let mut reasons = high;
    reasons.extend(medium);
    if reasons.is_empty() {
        reasons.push(if t.files.is_empty() {
            "nothing changed".to_string()
        } else {
            "every check passed, every claim was proved and no sensitive part was touched"
                .to_string()
        });
    }
    Risk {
        level: level.into(),
        reasons,
        how: RISK_HOW.into(),
    }
}

// --- the end choice ----------------------------------------------------------------------------------------------

fn chosen_of(in_run: &[&Event]) -> Option<Chosen> {
    in_run
        .iter()
        .rev()
        .find(|e| e.event == CHOICE_EVENT)
        .map(|e| Chosen {
            choice: e.data["choice"].as_str().unwrap_or("").to_string(),
            said: screen::words(e),
            url: e.data["url"].as_str().unwrap_or("").to_string(),
            at: e.at,
        })
}

fn end_of(
    in_run: &[&Event],
    ended: bool,
    copy: Option<CopyLine>,
    github: Result<String, String>,
) -> End {
    let chosen = chosen_of(in_run);
    let made = |c: &str| {
        in_run
            .iter()
            .any(|e| e.event == CHOICE_EVENT && e.data["choice"] == c)
    };
    let git = match &github {
        Ok(remote) => format!(
            "This project has a GitHub remote ({remote}) and gh works here, so a PR can be opened."
        ),
        Err(why) => format!("No PR is offered: {why}"),
    };
    let mut choices = Vec::new();
    if ended {
        let open = copy_open(&copy);
        if open {
            choices.push(Choice {
                id: "apply".into(),
                label: "Apply the copy".into(),
                text: "Put the copy's work into the project and remove the copy. The return point from before the run \
                       stays, so the run can still be undone."
                    .into(),
            });
        }
        if github.is_ok() && !made("pr") && (open || copy.is_none()) {
            choices.push(Choice {
                id: "pr".into(),
                label: "Open a PR".into(),
                text: "Open a pull request on GitHub with the run's changes, a changelog and a description written from \
                       this run. The project's files are not changed."
                    .into(),
            });
        }
        let final_made = made("apply") || made("pr") || made("keep");
        if !final_made && (open || copy.is_none()) {
            choices.push(Choice {
                id: "keep".into(),
                label: if open { "Keep the copy".into() } else { "Keep as it is".into() },
                text: if open {
                    "Keep the work on the copy for later; the project is not changed.".into()
                } else {
                    "The run worked in the project itself, so its work is already there. Leave it as it is.".into()
                },
            });
        }
    }
    End {
        choices,
        chosen,
        copy,
        git,
    }
}

/// The text of a PR from the report: a changelog, the evidence per step and what is not proved.
pub fn pr_text(r: &Report) -> (String, String, String) {
    let title = if r.title.trim().is_empty() {
        "Plan run".to_string()
    } else {
        r.title.trim().to_string()
    };
    let done: Vec<&StepReport> = r.steps.iter().filter(|s| s.done_here).collect();
    let mut changelog = String::from("Changelog:\n");
    for s in &done {
        changelog.push_str(&format!("- Step {}: {}\n", s.step, s.title));
    }
    if done.is_empty() {
        changelog.push_str("- No step was finished in this run.\n");
    }
    let message = format!("{title}\n\n{changelog}");
    let list = |head: &str, items: &[Item], body: &mut String| {
        if items.is_empty() {
            return;
        }
        body.push_str(&format!("\n## {head}\n\n"));
        for i in items {
            if i.step.is_empty() {
                body.push_str(&format!("- {}\n", i.text));
            } else {
                body.push_str(&format!("- Step {}: {}\n", i.step, i.text));
            }
        }
    };
    let mut body = format!(
        "## Changelog\n\n{}",
        changelog.trim_start_matches("Changelog:\n")
    );
    body.push_str("\n## Evidence\n\n");
    for s in &done {
        body.push_str(&format!(
            "- Step {}: {}\n",
            s.step,
            if s.evidence.is_empty() {
                "checked by the runner".into()
            } else {
                s.evidence.join("; ")
            }
        ));
    }
    list("Set aside", &r.set_aside, &mut body);
    list("Waiting for you", &r.for_owner, &mut body);
    list("Not proved", &r.not_verified, &mut body);
    list("Unchecked extra claims", &r.unchecked_extra, &mut body);
    list("For a person to check", &r.eyes, &mut body);
    list("Decisions made during the run", &r.decisions, &mut body);
    list("Review findings", &r.findings, &mut body);
    if let Some(retro) = r
        .retro
        .as_ref()
        .filter(|x| !x.project.is_empty() || !x.scenarios.is_empty())
    {
        body.push_str("\n## Retro\n\n");
        for p in &retro.project {
            let what = if p.kind == "fact" {
                "fact kept"
            } else {
                "brief line proposed"
            };
            body.push_str(&format!("- {what}: {}\n", p.text));
        }
        for s in &retro.scenarios {
            body.push_str(&format!(
                "- runner baseline scenario {}: {} Must hold: {}\n",
                s.id, s.happened, s.must_hold
            ));
        }
    }
    if !r.known.is_empty() {
        body.push_str("\n## Already failing before the run\n\n");
        for k in &r.known {
            body.push_str(&format!("- {k}\n"));
        }
    }
    body.push_str(&format!("\n## Merge risk: {}\n\n", r.risk.level));
    for reason in &r.risk.reasons {
        body.push_str(&format!("- {reason}\n"));
    }
    body.push_str(&format!("\n{}\n", r.risk.how));
    (title, message, body)
}

/// The PR's branch name: the plan's branch with the run's id.
pub fn pr_branch(plan_file: &str, run_id: &str) -> String {
    let short: String = run_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    format!(
        "{}-{}",
        crate::git::plan_branch_name(plan_file),
        if short.is_empty() {
            "run".into()
        } else {
            short
        }
    )
}

fn pr_files(report: &Report, root: &Path) -> Result<Vec<PrFile>, String> {
    let st = report
        .end
        .copy
        .as_ref()
        .filter(|_| copy_open(&report.end.copy))
        .and_then(|c| crate::copy_first::load(&c.id));
    let from: PathBuf = st
        .as_ref()
        .map_or_else(|| root.to_path_buf(), |s| PathBuf::from(&s.copy));
    let mut out = Vec::new();
    for c in &report.changed.files {
        let content = if c.kind == "deleted" {
            None
        } else {
            let bytes =
                std::fs::read(from.join(&c.path)).map_err(|e| format!("{}: {e}", c.path))?;
            Some(match &st {
                Some(s) => crate::copy_first::back_to_real(s, &c.path, bytes),
                None => bytes,
            })
        };
        out.push(PrFile {
            path: c.path.clone(),
            content,
        });
    }
    Ok(out)
}

/// Carries out the owner's end choice for the run `run_id` (apply / pr / keep), only when the report offers it now, and
/// writes it into the timeline. A choice that fails is said in the timeline too, and nothing is recorded as chosen.
pub fn choose(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    choice: &str,
    root: &Path,
    forge: &dyn Forge,
) -> Result<Chosen, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let report = report(db, plan_id, Some(run_id), root, forge)
        .map_err(e)?
        .ok_or("This plan has no such run.")?;
    if !report.end.choices.iter().any(|c| c.id == choice) {
        let open: Vec<&str> = report
            .end
            .choices
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        return Err(if !report.ended {
            "The run is still at work; the choice comes when it ends.".to_string()
        } else if open.is_empty() {
            "Nothing is left to choose for this run.".to_string()
        } else {
            format!(
                "That is not open for this run now. Open: {}.",
                open.join(", ")
            )
        });
    }
    let done = (|| -> Result<(String, String), String> {
        match choice {
            "apply" => {
                let copy = report
                    .end
                    .copy
                    .as_ref()
                    .ok_or("This run did not work on a copy.")?;
                let said = crate::copy_first::apply(&copy.id)?;
                // The return point learns the project as the apply left it.
                let _ = crate::return_points::close(root, run_id);
                Ok((said, String::new()))
            }
            "pr" => {
                if report.changed.files.is_empty() {
                    return Err(if report.changed.read {
                        "The run changed no files, so there is nothing to put in a PR.".to_string()
                    } else {
                        format!(
                            "No PR without knowing what changed: {}.",
                            report.changed.from
                        )
                    });
                }
                let remote = forge.github(root)?;
                let plan = db::plan_get(db, plan_id).map_err(e)?;
                let (title, message, body) = pr_text(&report);
                let pr = PullRequest {
                    remote,
                    branch: pr_branch(&plan.file, run_id),
                    title,
                    message,
                    body,
                    files: pr_files(&report, root)?,
                };
                let url = forge.open_pr(root, &pr)?;
                let where_ = if copy_open(&report.end.copy) {
                    " The copy is kept; apply it too if you want the work here."
                } else {
                    ""
                };
                Ok((
                    format!("Opened a PR on branch {}: {url}.{where_}", pr.branch),
                    url,
                ))
            }
            "keep" => Ok((
                if copy_open(&report.end.copy) {
                    "Kept the work on the copy for later; the project is not changed.".to_string()
                } else {
                    "Kept the work as it is in the project.".to_string()
                },
                String::new(),
            )),
            _ => Err("Unknown choice.".into()),
        }
    })();
    match done {
        Ok((said, url)) => {
            db::timeline_add(
                db,
                plan_id,
                Some(run_id),
                None,
                "owner",
                CHOICE_EVENT,
                &said,
                &json!({"choice": choice, "url": url}),
            )
            .map_err(e)?;
            Ok(Chosen {
                choice: choice.to_string(),
                said,
                url,
                at: crate::store::now(),
            })
        }
        Err(why) => {
            let _ = db::timeline_add(
                db,
                plan_id,
                Some(run_id),
                None,
                "runner",
                CHOICE_FAILED_EVENT,
                &format!("your choice ({choice}) could not be carried out: {why}"),
                &json!({"choice": choice}),
            );
            Err(why)
        }
    }
}

// --- the real forge: git and the GitHub command line ---------------------------------------------------------------

/// git and gh on this computer. Nothing is assumed: `github` looks every time.
pub struct GhForge;

fn tool(
    program: &Path,
    dir: &Path,
    args: &[&str],
    input: Option<&str>,
    keep_out: bool,
) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(program);
    cmd.current_dir(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if keep_out {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let name = program
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut child = cmd
        .spawn()
        .map_err(|_| format!("{name} is not on this computer"))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("{name} {} failed", args.first().unwrap_or(&""))
        } else {
            err
        });
    }
    Ok(stdout)
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    tool(Path::new("git"), dir, args, None, true)
}

/// gh: on PATH, else where it is usually installed (a window started from the Dock does not have the shell's PATH).
fn gh_program() -> PathBuf {
    let name = if cfg!(windows) { "gh.exe" } else { "gh" };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "C:/Program Files/GitHub CLI",
    ] {
        dirs.push(PathBuf::from(d));
    }
    dirs.into_iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// The GitHub remote in `git remote -v` output: the first remote whose address is on github.com.
pub fn github_remote(remotes: &str) -> Option<String> {
    remotes.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let name = parts.next()?;
        let url = parts.next()?.to_lowercase();
        let on_github = url.contains("github.com:") || url.contains("github.com/");
        on_github.then(|| name.to_string())
    })
}

impl Forge for GhForge {
    fn github(&self, root: &Path) -> Result<String, String> {
        if git(root, &["rev-parse", "--show-toplevel"]).is_err() {
            return Err(
                "this project does not use git. That is fine: apply the copy or keep the work."
                    .into(),
            );
        }
        let remotes = git(root, &["remote", "-v"]).unwrap_or_default();
        let Some(remote) = github_remote(&remotes) else {
            return Err("this project's git has no GitHub remote.".into());
        };
        let gh = gh_program();
        if tool(&gh, root, &["--version"], None, false).is_err() {
            return Err("the GitHub command line (gh) is not on this computer.".into());
        }
        // Signed in: gh has a token for github.com (read locally; the token itself is never kept).
        if tool(
            &gh,
            root,
            &["auth", "token", "--hostname", "github.com"],
            None,
            false,
        )
        .is_err()
        {
            return Err(
                "gh is not signed in to GitHub on this computer (run gh auth login once).".into(),
            );
        }
        Ok(remote)
    }

    fn open_pr(&self, root: &Path, pr: &PullRequest) -> Result<String, String> {
        let top = PathBuf::from(git(root, &["rev-parse", "--show-toplevel"])?);
        let prefix = git(root, &["rev-parse", "--show-prefix"]).unwrap_or_default();
        let safe: String = pr
            .branch
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let work = std::env::temp_dir().join(format!("jagnar-pr-{safe}"));
        if work.exists() {
            let _ = git(
                &top,
                &["worktree", "remove", "--force", &work.to_string_lossy()],
            );
            let _ = std::fs::remove_dir_all(&work);
        }
        // A worktree of its own: the owner's work tree and branch are never touched.
        git(
            &top,
            &[
                "worktree",
                "add",
                "-b",
                &pr.branch,
                &work.to_string_lossy(),
                "HEAD",
            ],
        )?;
        let made = (|| -> Result<String, String> {
            let base = work.join(prefix.trim());
            for f in &pr.files {
                let to = base.join(&f.path);
                match &f.content {
                    None => {
                        if to.is_file() {
                            std::fs::remove_file(&to).map_err(|e| format!("{}: {e}", f.path))?;
                        }
                    }
                    Some(bytes) => {
                        if let Some(d) = to.parent() {
                            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                        }
                        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", f.path))?;
                    }
                }
            }
            git(&work, &["add", "-A", "--", "."])?;
            if git(&work, &["diff", "--cached", "--quiet"]).is_ok() {
                return Err("the run's changes are already in the repository's last commit, so a PR would be empty.".into());
            }
            tool(
                Path::new("git"),
                &work,
                &["commit", "--cleanup=strip", "-F", "-"],
                Some(&pr.message),
                true,
            )?;
            git(&work, &["push", "-u", &pr.remote, &pr.branch])?;
            let out = tool(
                &gh_program(),
                &work,
                &[
                    "pr",
                    "create",
                    "--title",
                    &pr.title,
                    "--body-file",
                    "-",
                    "--head",
                    &pr.branch,
                ],
                Some(&pr.body),
                true,
            )?;
            Ok(out
                .lines()
                .rev()
                .find(|l| l.trim().starts_with("http"))
                .unwrap_or(out.trim())
                .trim()
                .to_string())
        })();
        let _ = git(
            &top,
            &["worktree", "remove", "--force", &work.to_string_lossy()],
        );
        made
    }
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;

/// Whether a claim no proof backed is covered by a check of its step that passed: the claim names that check's
/// command in backticks (with at most a few words around it, like "passes"), or says the check's own words.
fn covered_by(claim: &str, checks: &[CheckLine]) -> bool {
    let said = claim
        .split(" (no proof given")
        .next()
        .unwrap_or(claim)
        .trim();
    let plain = |s: &str| {
        s.to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let said_plain = plain(said);
    let mut spans = Vec::new();
    let mut rest = String::new();
    for (i, part) in said.split('`').enumerate() {
        if i % 2 == 1 {
            spans.push(part.trim().to_string());
        } else {
            rest.push_str(part);
            rest.push(' ');
        }
    }
    let by_command = !spans.is_empty() && rest.split_whitespace().count() <= 3;
    checks.iter().filter(|c| c.result == "passed").any(|c| {
        let what = plain(&c.what);
        (by_command && spans.iter().all(|s| c.what.contains(&format!("`{s}`"))))
            || (said_plain.len() >= 12
                && (what == said_plain || what.contains(&said_plain) || said_plain.contains(&what)))
    })
}

/// Splits the claims no proof could check: claims a passed check of their own step covers are dropped, and for a step
/// that is done (or waits for the owner) with no check failed the rest are only unchecked extra claims. Claims of any other step stay not
/// proved. Returns (not proved, unchecked extra claims).
fn settle(
    claims: Vec<Item>,
    steps: &[StepReport],
    owner_facts: &[String],
) -> (Vec<Item>, Vec<Item>) {
    let (mut open, mut extra) = (Vec::new(), Vec::new());
    for i in claims {
        let Some(s) = steps.iter().find(|s| s.step == i.step) else {
            open.push(i);
            continue;
        };
        let no_proof = i.text.contains("(no proof given");
        let person = i.text.contains("only a person can judge it");
        if !no_proof && !person {
            open.push(i);
            continue;
        }
        // Settled: done, or waiting for the owner, with no check failed. A check only a person can judge does not
        // keep its claims open (bank b10: "8 not proved" with every runnable check green).
        let green = matches!(s.status.as_str(), "done" | "waiting")
            && !s.checks.iter().any(|c| c.result == "failed");
        if !green {
            open.push(i);
        } else if person && restates_owner(&i.text, owner_facts) {
            // Settled by the owner's own word.
        } else if no_proof && covered_by(&i.text, &s.checks) {
            // A passed check of the step covers it.
        } else {
            extra.push(i);
        }
    }
    (open, extra)
}

/// Whether a claim only restates what the owner answered or said for the plan: it names the owner and a quoted value
/// of it is in an owner fact, or it shares several of its longer words with one.
fn restates_owner(claim: &str, owner_facts: &[String]) -> bool {
    let said = claim
        .split(" (only a person")
        .next()
        .unwrap_or(claim)
        .to_lowercase();
    if !said.contains("owner") {
        return false;
    }
    let quoted: Vec<&str> = said
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|q| !q.trim().is_empty())
        .collect();
    let words = |s: &str| -> std::collections::HashSet<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 4)
            .map(str::to_string)
            .collect()
    };
    let mine = words(&said);
    owner_facts.iter().any(|f| {
        let f = f.to_lowercase();
        (!quoted.is_empty() && quoted.iter().all(|q| f.contains(q.trim())))
            || words(&f).intersection(&mine).count() >= 3
    })
}
