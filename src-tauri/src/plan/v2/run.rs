//! The v2 run loop (docs/RUNNER-V2.md sections 5 and 10; PLAN-RUNNER-V2 step 13). Steps and sub-steps run in plan
//! order with their Needs; each attempt is one agent turn through `turn.rs` with the runner's tools attached
//! (`tools.rs`) and the session under the v2 gate (`grants.rs`). The agent cannot mark a step done: when its turn
//! ends the runner checks the step itself, stage by stage, and stops at the first that fails:
//!
//! a. the step's own checks, b. red proof, c. the secret scan and static checks, d. the whole project against the
//! clean start, e. the claims audit: every claim the agent makes is proved by a proof the runner runs itself
//! (`claims.rs`); one only a person can judge goes to the report as not verified, f. the spec review: each numbered
//! requirement met and no drift from the brief the diff shows, g. the quality review: a critical finding holds the
//! step only once the runner reproduced it; the rest goes to the report (`review.rs`).
//!
//! A failure goes back to the same session, naming exactly what failed, while the work moves; the loop guard
//! (`loopguard.rs`) brings fresh eyes when it stops, and the doctor (`doctor.rs`) when fresh eyes stop too. A blocked step is set aside and the run goes
//! on with everything else; the blocker's chat (`chat.rs`) can work it later as its next attempt, checked the same way. Every move is a line in the run's timeline. Runner v2 is behind the `runner_v2` setting
//! (off by default); v1 (`plan/run.rs`) stays the default path until the switch-over.

use super::checks::{self, Env, PageReader};
use super::copysite;
use super::db::{self, Res, Status, Step};
use super::handover::{self, outcome_words};
use super::interview::Interviewer;
use super::kept::{self, Wait, Waited};
use super::redproof::Changed;
use super::runjudge;
use super::{
    baseline, blockers, change, claims, doctor, earlier, gate, grants, judge, loopguard, redproof,
    retro, review, startform, static_scan, tools, view, ways,
};
use crate::agent::AgentEvent;
use crate::inbox::NewItem;
use crate::plan::env::RunEnv;
use crate::plan::runner::PauseMode;
use crate::plan::turn::{Controls, StepWatch, StopAsk, TurnOutcome, TurnSetup, turn};
use crate::store::Db;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The Inbox key of the alert that a run waits for its start form.
pub fn start_form_key(plan_id: i64) -> String {
    format!("start-form:{plan_id}")
}

/// The Inbox key of the alert that a run stopped at its budget.
pub fn budget_key(plan_id: i64) -> String {
    format!("budget:{plan_id}")
}

/// The setting that sends plan runs to runner v2 (on by default since PLAN-RUNNER-V2 step 33; false sends them to
/// the v1 runner, kept one release behind this setting).
/// The run waits for the plan's judge (step 52b).
/// The timeline line when an owner step finished its prep and waits for the owner.
pub const WAITING_EVENT: &str = "step_waits_for_owner";
pub const JUDGE_WAIT_EVENT: &str = "judge_wait";
/// The plan's judge answers again after a wait.
pub const JUDGE_BACK_EVENT: &str = "judge_back";
/// The step's session was asked for its handover note at a Pause or a Stop, after its turn had ended.
pub const NOTE_EVENT: &str = "handover_note_asked";
/// The step's own session goes on after a Pause or a Stop (its conversation is still there).
pub const OWN_SESSION_EVENT: &str = "own_session_resumed";
/// A cut session older than this (seconds) is not picked up again: its prompt cache has expired (one hour).
pub const COLD_SESSION_SECS: i64 = 3600;
/// A cut step's own session was already past the handover limit: a new session goes on instead of resuming it.
pub const FULL_SESSION_EVENT: &str = "own_session_too_big";
/// A new session takes a step over from the runner's record: its earlier session is gone and left no handover.
pub const LOST_SESSION_EVENT: &str = "lost_session_taken_over";
/// Step 64: a test server the step left running was stopped when it ended.
pub const SERVER_STOPPED_EVENT: &str = "server_stopped";
/// Step 67: the owner picked another model in the chat while a step ran.
pub const OWNER_MODEL_EVENT: &str = "owner_model";
/// The plan's judge kept failing: the run paused and the Inbox says why.
pub const JUDGE_GAVE_UP_EVENT: &str = "judge_gave_up";
pub const SETTING: &str = "runner_v2";

/// The timeline line with the results of the plan's own Done-when checks at the end of a run.
pub const PLAN_CHECKS_EVENT: &str = "plan_checks";
/// The judge's verdict on a step (step 48).
pub const JUDGE_VERDICT_EVENT: &str = "judge_verdict";
/// The judge's last verdict on the plan (step 47a), once every step is done.
pub const PLAN_VERDICT_EVENT: &str = "plan_verdict";
/// A keep question the plan's judge brought to the Inbox from the owner's answers, or a learning that failed (step 51).
pub const LEARNED_EVENT: &str = "judge_learned";
/// A worker session the judge sent fixes to at the plan's end.
pub const END_FIX_EVENT: &str = "plan_end_fix";
/// Rounds of fixes the judge may send at the plan's end before what is left goes on the still-open list.
const END_ROUNDS: usize = 3;
/// The model of the judge's last verdict when the owner set none and the judge runs on a stronger model.
const DEFAULT_FINAL_MODEL: &str = "claude-sonnet-5-5";

/// Whether the end evidence shows a check the runner saw fail.
pub(super) fn evidence_fails(evidence: &str) -> bool {
    evidence.contains("worse than at the clean start")
        || evidence.contains("Done-when checks fail")
        || evidence.contains(earlier::END_MARK)
}
/// The most characters of the run's diff handed to the judge (it reads the files for the rest).
const END_DIFF_CHARS: usize = 60_000;

/// Whether the machine's settings send plan runs to runner v2. On unless set to false.
pub fn on(settings: &Map<String, Value>) -> bool {
    settings
        .get(SETTING)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// How a v2 run works: where, with which agent setup, and the session's server.
#[derive(Clone)]
pub struct RunConfig {
    /// The project folder (or its copy in copy-first mode).
    pub root: PathBuf,
    /// The database file the runner tools open (the same database as `db`).
    pub db_file: PathBuf,
    /// Jagnar's own program, which serves the runner tools (`--mcp-run`).
    pub exe: PathBuf,
    pub run_id: String,
    /// The model for steps that name none.
    pub model: String,
    /// The permission mode of the step sessions ("auto").
    pub mode: String,
    /// The project's secrets: given to checks, never shown.
    pub vars: Vec<(String, String)>,
    /// How long one check or test command may run.
    pub timeout: Duration,
    /// The agent setup every turn is sent with (the runner tools are added to it).
    pub setup: TurnSetup,
    /// `Step`: the run stops after every whole step and the next run goes on from the next one.
    pub pause: Option<PauseMode>,
    /// The copy a copy-first run works in (`root` is the copy). The run tells every step about it; the copy is never
    /// applied by itself when the run ends: the owner picks in the end report (`report::choose`).
    pub copy_id: Option<String>,
    /// The real project folder of a copy-first run (None: `root` is the real project). The retro reads the run's gate
    /// from it and writes its baseline scenarios into its tasklist, as the report window's retro does.
    pub real_root: Option<PathBuf>,
    /// The context size (tokens) at which a step's session writes its handover and a new session goes on (0: never).
    pub handover_limit: u64,
    /// The small model that checks a handover (empty: the run's agent's smallest, `handover::small_model`).
    pub handover_model: String,
    /// The model that lists a step's claims (empty: the checker session's model, `review_model`; another model asks
    /// in a session of its own).
    pub claims_model: String,
    /// The model that reviews a step's spec and quality and reproduces critical findings (empty: the step's own
    /// model, else the run's).
    pub review_model: String,
    /// The plan's judge's model (`runjudge::pick_model`; empty: the run's model).
    pub judge_model: String,
    /// The model of the judge's last verdict on the whole plan (`Run::final_model`; empty: the default).
    pub final_model: String,
    /// The step ranges the owner limited this run to ("1-2" is `[(1, 2)]`; empty: every open step). A sub-step goes
    /// with its parent (F30, Windows b8 2026-12-10: a 1-2 run went on to steps 4 and 5).
    pub ranges: Vec<(u64, u64)>,
    /// "Only one step": the number of the one step this run works on (and its sub-steps).
    pub only_step: Option<String>,
    /// The run's own budget in dollars (0: none). Once this run's turns cost that much, the run stops before its
    /// next step and says so (F3, bank 2026-12-10: a $2 budget was never read by runner v2).
    pub budget_usd: f64,
    /// Agents at a time (the "Agents at a time" setting, at least 1): above 1 the run works that many steps side by
    /// side in lanes (`lanerun.rs`, lanes plan step 8).
    pub lanes: u32,
}

impl RunConfig {
    pub fn new(root: &Path, db_file: &Path, exe: &Path, run_id: &str, model: &str) -> RunConfig {
        RunConfig {
            root: root.to_path_buf(),
            db_file: db_file.to_path_buf(),
            exe: exe.to_path_buf(),
            run_id: run_id.to_string(),
            model: model.to_string(),
            mode: "auto".into(),
            vars: Vec::new(),
            timeout: Duration::from_secs(30 * 60),
            setup: TurnSetup {
                provider: "claude-code".into(),
                ruled: true,
                ..Default::default()
            },
            pause: None,
            copy_id: None,
            real_root: None,
            handover_limit: handover::LIMIT_DEFAULT,
            handover_model: String::new(),
            claims_model: String::new(),
            review_model: String::new(),
            judge_model: String::new(),
            final_model: String::new(),
            ranges: Vec::new(),
            only_step: None,
            budget_usd: 0.0,
            lanes: 1,
        }
    }

    /// Whether this run works on the step: every step, unless the owner limited the run to some steps or to one
    /// (a sub-step goes with its parent's number, "3a" with 3, or with its parent row).
    pub fn covers(&self, step: &Step, all: &[Step]) -> bool {
        let parent = step
            .parent_id
            .and_then(|p| all.iter().find(|s| s.id == p))
            .map(|p| p.number.as_str());
        let chosen = |n: &str| match &self.only_step {
            Some(one) => n == one,
            None => crate::plan::runner::in_ranges(Some(n), &self.ranges),
        };
        if self.only_step.is_none() && self.ranges.is_empty() {
            return true;
        }
        chosen(&step.number) || parent.is_some_and(chosen)
    }
}

/// How a run ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunReport {
    /// `finished` (every step done), `waiting` (steps set aside or waiting for their Needs), `stopped` (the owner
    /// stopped it, or the run was set to pause after every step) or `paused` (the owner pressed Pause).
    pub status: String,
    /// One plain sentence when the run stopped or paused (what the owner reads), else empty.
    pub message: String,
    /// What the run's agent turns cost, in dollars (every attempt of this run, waits included).
    pub cost_usd: f64,
    /// Step numbers in the order they were done.
    pub done: Vec<String>,
    /// Steps set aside in this run: number and why.
    pub set_aside: Vec<(String, String)>,
    /// Steps still waiting for a step they need at the end: number and why.
    pub waiting: Vec<(String, String)>,
    /// Claims of the steps done in this run that no proof could check (only a person can judge them): the step's
    /// number and the claim with why.
    pub not_verified: Vec<(String, String)>,
    /// What the spec and quality reviews of the steps done in this run found that does not hold a step (non-critical
    /// findings, critical ones the runner could not reproduce, drift the diff does not show, remarks, a review no
    /// model answered): the step's number and the finding.
    pub review_findings: Vec<(String, String)>,
    /// Choices the run's steps made for the owner, as the brief did not settle them and they can be undone (section
    /// 10b, "Decide, record, go on"): the step's number and the decision with its reason, in the order they were made.
    /// A word in the chat changes one (a plan change).
    pub decisions: Vec<(String, String)>,
    /// The plan's own Done-when checks, run again at the end of a run that went through its steps: whether every
    /// runnable one passed (None: the plan has none, or the run was stopped or paused).
    pub plan_checks: Option<bool>,
    /// The plan's judge (step 47a): its model, and whether it is a free one (it then asks the owner more often).
    pub judge_model: String,
    pub judge_free: bool,
    /// The judge's last verdict on the plan, once every step is done (empty: not given).
    pub last_verdict: String,
    /// What is still open after the plan, as the judge sees it at its end.
    pub still_open: Vec<String>,
    /// The run stopped at its own budget (this many dollars).
    pub budget_reached: Option<f64>,
}

/// What the runner's check of a step found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub ok: bool,
    /// The stage that failed: `checks`, `red_proof`, `secrets`, `static`, `whole_project`, `claims`, `spec` or
    /// `quality`.
    pub stage: Option<&'static str>,
    /// Exactly what failed, one line each (sent back to the session).
    pub failures: Vec<String>,
    /// What passed, one line each (the step's Done note).
    pub evidence: Vec<String>,
    /// The judge's line when the step's work is kept but the step stays open for the owner (he chose so in the start
    /// form): the step is not marked done.
    pub left_open: Option<String>,
    /// The failed gate's key (`gate::key`), so the next failure can tell it came back.
    pub gate_key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Worked {
    Done,
    SetAside,
    /// An owner step the owner chose to leave open finished its prep and waits for the owner.
    Waiting,
    Stopped,
    /// The owner paused the run in this step (mid-step or while it waited); its session is kept for Resume.
    Paused,
    /// A plan change touches the step: it stopped at a safe point with its handover and waits for the change to be
    /// decided; the run goes on with every other step (`change.rs`).
    Held,
}

/// The blocked step's chat works the step as its next attempt (`chat.rs`): in the chat's session, from the owner's
/// go-ahead.
pub(super) struct ChatStart {
    /// The chat's session (None: a new one).
    pub session: Option<String>,
    /// The first message: the go-ahead, the blocker and the step's packet.
    pub prompt: String,
    pub blocker_id: i64,
    /// What the chat's session cost before the attempt (its talk), so the attempt counts only its own turns.
    pub spent: f64,
}

/// Why a step's session is writing its handover.
#[derive(Clone)]
enum Handing {
    /// Its context passed the run's handover limit (the size, in tokens).
    Context(u64),
    /// The loop guard found the step not moving (why): fresh eyes take over from the handover.
    FreshEyes(String),
    /// A plan change touches the step (its id): the step stops here and waits for the change, its handover kept.
    Change(i64),
}

/// How far the loop guard has gone in a step (section 6).
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// The step's first line of work: failures go back to the same session while it moves.
    First,
    /// Fresh eyes work the step with an approach not tried before.
    FreshEyes,
    /// The doctor works the step: a diagnosis with evidence first, then its decision.
    Doctor,
}

const OUTPUT_IN_FAILURE: usize = 1500;
/// Errors in a row from the plan's judge that are no usage limit and no outage, after which the run pauses.
const JUDGE_ERRORS: u32 = 5;
/// The earlier session's last words a session that takes over a lost one reads (how many, and the most characters
/// of each).
const LOST_HISTORY: usize = 5;
const LOST_HISTORY_CHARS: usize = 1500;

fn first_prompt(step: &Step, plan_file: &str) -> String {
    let file = if plan_file.is_empty() {
        String::new()
    } else {
        format!(" Do not edit {plan_file}: it is the plan's view and only the runner writes it.")
    };
    format!(
        "Step {}: {}\n\nYou work on this one step of the plan, with the runner's tools ({}). Start with step_get: it \
         gives the brief, this step's contract, the handover so far, the facts, the checks and the grants. Work \
         towards the step's checks (check_run runs one now). When you think the step is done, finish with \
         step_ready, giving each claim and its proof; the runner then checks the step itself. {} If something only \
         the owner can give stops you, call step_blocked with what you tried. {}{file}\n\n{} {} {}",
        step.number,
        step.title,
        tools::SERVER_NAME,
        tools::DECIDE_RULE,
        tools::TEST_DATA_RULE,
        super::pieces::size_rule(),
        super::pieces::MODEL_RULE,
        super::pieces::TEXT_FIRST_RULE
    )
}

/// A step verdict's stage when the run was paused or stopped while it waited for the judge (no verdict came).
const VERDICT_CUT: &str = "cut";
/// Lanes plan step 5: the outcome of the step's turn after which its pieces ran in sessions of their own.
const PIECES_OUTCOME: &str = "pieces";

/// The stage of a step sent back once for runnable proofs of its unproved results (not a fix).
const PROOF_STAGE: &str = "proof";

fn fix_prompt(step: &Step, v: &Verdict) -> String {
    if v.stage == Some(PROOF_STAGE) {
        return format!(
            "The runner checked step {} and some of its results are unproved:\n{}",
            step.number,
            v.failures
                .iter()
                .map(|f| format!("- {f}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    let answer = if v.stage == Some("judge") {
        " If you are sure the work is right as it is, you may answer this once instead: call step_ready again \
         without changing anything, with your reasons in the summary; the judge reads them and keeps or withdraws \
         the send-back."
    } else {
        ""
    };
    format!(
        "The runner checked step {} and it is not done yet ({} failed). What failed:\n{}\n\nFix exactly this, then \
         call step_ready again.{answer}",
        step.number,
        v.stage.unwrap_or("a check"),
        v.failures
            .iter()
            .map(|f| format!("- {f}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

/// What an eyes check asks a person to look at, without its "eyes:" mark.
/// A turn ended without step_ready, a blocker or a handover: the runner checks nothing yet.
pub const READY_ASKED_EVENT: &str = "ready_asked";

/// What a session used so far (all its turns), as a turn's use.
fn session_use(e: &crate::plan::env::TurnEnd) -> db::TurnUse {
    db::TurnUse {
        input_tokens: e.input_tokens,
        output_tokens: e.output_tokens,
        cache_read_tokens: e.cache_read_tokens,
        seconds: e.duration_ms as f64 / 1000.0,
        start_tokens: 0,
    }
}

/// What a session used since `base` (its totals before the turn), never below nothing.
fn use_since(total: &db::TurnUse, base: &db::TurnUse) -> db::TurnUse {
    db::TurnUse {
        input_tokens: (total.input_tokens - base.input_tokens).max(0),
        output_tokens: (total.output_tokens - base.output_tokens).max(0),
        cache_read_tokens: (total.cache_read_tokens - base.cache_read_tokens).max(0),
        seconds: (total.seconds - base.seconds).max(0.0),
        start_tokens: 0,
    }
}

/// The session ended its turn without step_ready: go on, and say when the step is done.
fn ready_prompt(step: &Step) -> String {
    format!(
        "Your turn ended without step_ready, so the runner has checked nothing yet. If step {} is done, call step_ready \
         with each claim and its proof; if you cannot go on without the owner, call step_blocked; otherwise go on with \
         the step.",
        step.number
    )
}

fn eyes_words(words: &str) -> String {
    let t = words.trim();
    match t.get(..5) {
        Some(p) if p.eq_ignore_ascii_case("eyes:") => t[5..].trim().to_string(),
        _ => t.to_string(),
    }
}

fn finished(s: &Step) -> bool {
    s.archived || s.status == Status::Done
}

/// Whether a parent waits for its sub-steps: some are unfinished and none of those needs the parent (directly or
/// through other sub-steps' needs). A parent its sub-steps need is worked as a normal step first (else both wait).
pub(super) fn waits_for_subs(step: &Step, all: &[Step]) -> bool {
    let subs: Vec<&Step> = all
        .iter()
        .filter(|c| c.parent_id == Some(step.id))
        .collect();
    if !subs.iter().any(|c| !finished(c) && !c.status.gone()) {
        return false;
    }
    let mut reach: Vec<&str> = vec![step.number.as_str()];
    loop {
        let before = reach.len();
        for c in &subs {
            if !reach.contains(&c.number.as_str())
                && c.needs.iter().any(|n| reach.contains(&n.as_str()))
            {
                reach.push(c.number.as_str());
            }
        }
        if reach.len() == before {
            break;
        }
    }
    !subs
        .iter()
        .any(|c| !finished(c) && !c.status.gone() && reach.contains(&c.number.as_str()))
}

/// Why a step cannot run yet (a step it needs is not done), or None.
fn unmet(step: &Step, all: &[Step]) -> Option<String> {
    for n in &step.needs {
        match all.iter().find(|s| s.number == *n) {
            None => return Some(format!("needs step {n}, which is not in this plan")),
            Some(s) if s.status == Status::Waiting && !finished(s) => {
                return Some(format!("needs step {n}, which waits for the owner"));
            }
            Some(s) if s.status == Status::Skipped && !finished(s) => {
                return Some(format!("needs step {n}, which the owner does"));
            }
            Some(s) if !finished(s) => {
                return Some(format!("needs step {n}, which is not done yet"));
            }
            _ => {}
        }
    }
    None
}

/// The order steps are worked in: plan order, a parent right after its sub-steps (it is done when they are).
fn work_order(all: &[Step]) -> Vec<i64> {
    fn push(s: &Step, all: &[Step], out: &mut Vec<i64>) {
        for c in all.iter().filter(|c| c.parent_id == Some(s.id)) {
            push(c, all, out);
        }
        out.push(s.id);
    }
    let mut out = Vec::new();
    for s in all
        .iter()
        .filter(|s| s.parent_id.is_none_or(|p| !all.iter().any(|x| x.id == p)))
    {
        push(s, all, &mut out);
    }
    out
}

/// The decisions the run's steps made for the owner (section 10b): every decision fact added in the run's timeline,
/// with the step's number, in order.
pub fn decisions(db: &Db, plan_id: i64, run_id: &str) -> Res<Vec<(String, String)>> {
    let steps = db::steps(db, plan_id)?;
    let facts = db::facts(db, plan_id)?;
    Ok(db::timeline_of_run(db, run_id)?
        .iter()
        .filter(|e| e.event == "fact_added" && e.data["kind"] == tools::DECISION_KIND)
        .filter_map(|e| {
            let f = facts
                .iter()
                .find(|f| Some(f.id) == e.data["fact_id"].as_i64())?;
            let number = e
                .step_id
                .and_then(|id| steps.iter().find(|s| s.id == id))
                .map(|s| s.number.clone())
                .unwrap_or_default();
            Some((number, f.text.clone()))
        })
        .collect())
}

/// One v2 run of a plan.
pub struct Runner<'a> {
    pub db: Db,
    pub plan_id: i64,
    pub cfg: RunConfig,
    pub env: &'a dyn RunEnv,
    pub controls: &'a Controls,
    /// The headless test browser for `page` checks (None: page checks fail with "no test browser here").
    pub page: Option<Box<dyn PageReader + Send>>,
    /// A copy-first run's check addresses moved to the copy, and its servers for the copy (`copysite.rs`).
    copy_site: Option<copysite::CopySite>,
    /// The copy's own site addresses, shared with each step's gate so it sees an address moved mid-step.
    own_urls: grants::OwnUrls,
    plan_file: String,
    skipped: HashSet<i64>,
    /// Steps the run skipped for a waiting plan change (step and change), said once each.
    held: HashSet<(i64, i64)>,
    report: RunReport,
    outage: kept::Outage,
    /// The session of the step at work, closed when the step ends (a waiting run holds no agent).
    open_session: Option<String>,
    /// The last check's claims that are not verified (kept for the report when the step is done), and what listing
    /// them cost (added to the attempt).
    not_verified: Vec<String>,
    audit_cost: f64,
    /// What the plan judge's reads of done steps broken at the run's start cost (no attempt holds them).
    start_cost: f64,
    /// The last check's review findings that do not hold the step (kept for the report when the step is done).
    review_notes: Vec<String>,
    /// What each step's last review read and found, so a re-review after a fix reads only what changed (11c).
    last_review: std::collections::HashMap<i64, review::Memo>,
    /// The model the judge's next questions run on instead of its own (the last verdict, 11c).
    verdict_model: Option<String>,
    /// The short case of the step being verified (`case::short`), the first thing its checker session reads.
    case: String,
    /// PLAN-SLIM step 6: where the step's checker session stands between the claims audit and the reviews.
    checker: handover::CheckerState,
    /// The last check's proved claims, each with what its proof showed (the spec review names coverage gaps in them).
    proved: Vec<String>,
    /// The last check's unproved results: claims with no proof, proofs the spec review saw show less than their
    /// claim. The step is asked once for runnable proofs; after that the judge checks them in the code.
    unproved: Vec<String>,
    /// The files as the run found them, for the whole run's diff at the plan's end.
    start_snap: Option<String>,
    /// Where the step's latest turn stood, for the handover note a Pause or a Stop asks its session for.
    note: NoteState,
    /// The turn being run only asks an idle session for its note (`ask_note`).
    note_only: bool,
    /// Step 67: the model the owner picked in the chat while the step ran; the step's next turn takes it.
    owner_model: Option<String>,
    /// Lanes plan step 5: the piece whose fresh session the turn being run is, with the step's count of pieces.
    piece: Option<(super::pieces::Piece, usize)>,
    /// Lanes plan step 5: the run reached its budget between two pieces of a step (what the owner reads).
    budget_stop: Option<String>,
    /// Lanes plan step 8: the lane this runner works one step in (None: the run itself, or a one-lane run).
    lane: Option<lanerun::LaneCtx>,
    /// Lanes plan step 8: what the lanes of the run share (None: a one-lane run).
    shared: Option<std::sync::Arc<lanerun::LaneShared>>,
}

/// The step's latest turn, for the note a Pause or a Stop asks for (`ask_note`).
#[derive(Clone, Copy, Default)]
struct NoteState {
    /// The turn asked its agent for the note already (the owner paused or stopped while it ran).
    asked: bool,
    /// The newest handover of the step before the turn (a newer one by the same session is its note).
    mark: i64,
    /// What the session had cost after the turn (the note's own cost is counted from here).
    spent: f64,
    /// The turn's attempt, which the note's cost is added to.
    attempt: i64,
}

/// Runs a plan with runner v2 (called when the `runner_v2` setting is on): clean start, every step it can, the
/// report. `forward` hears every agent event of the step sessions.
pub fn run_plan(
    db: &Db,
    plan_id: i64,
    cfg: RunConfig,
    env: &dyn RunEnv,
    controls: &Controls,
    forward: &mut dyn FnMut(&AgentEvent),
) -> Res<RunReport> {
    Runner::new(db, plan_id, cfg, env, controls)?.run(forward)
}

impl<'a> Runner<'a> {
    pub fn new(
        db: &Db,
        plan_id: i64,
        cfg: RunConfig,
        env: &'a dyn RunEnv,
        controls: &'a Controls,
    ) -> Res<Runner<'a>> {
        let plan = db::plan_get(db, plan_id)?;
        Ok(Runner {
            db: db.clone(),
            plan_id,
            cfg,
            env,
            controls,
            page: env.test_browser(),
            copy_site: None,
            own_urls: grants::OwnUrls::default(),
            plan_file: plan.file,
            skipped: HashSet::new(),
            held: HashSet::new(),
            report: RunReport::default(),
            outage: kept::Outage::default(),
            open_session: None,
            not_verified: Vec::new(),
            audit_cost: 0.0,
            start_cost: 0.0,
            review_notes: Vec::new(),
            last_review: std::collections::HashMap::new(),
            verdict_model: None,
            case: String::new(),
            checker: handover::CheckerState::default(),
            proved: Vec::new(),
            unproved: Vec::new(),
            start_snap: None,
            note: NoteState::default(),
            note_only: false,
            owner_model: None,
            piece: None,
            budget_stop: None,
            lane: None,
            shared: None,
        })
    }

    pub(super) fn line(
        &self,
        step_id: Option<i64>,
        event: &str,
        reason: &str,
        data: Value,
    ) -> Res<()> {
        self.flush_audit(step_id)?;
        db::timeline_add(
            &self.db,
            self.plan_id,
            Some(&self.cfg.run_id),
            step_id,
            "runner",
            event,
            reason,
            &data,
        )?;
        Ok(())
    }

    /// Stores what the judge's and the reviewers' turns on this thread used since the last time, under the step
    /// (lanes plan step 11b).
    pub(super) fn flush_audit(&self, step_id: Option<i64>) -> Res<()> {
        let rows = super::audit::take();
        if rows.is_empty() {
            return Ok(());
        }
        // The slim meter reads each session's new lines under the step too (PLAN-SLIM step 9).
        let mut seen: Vec<(&str, &str)> = Vec::new();
        for r in &rows {
            if !seen.contains(&(r.session_id.as_str(), r.kind)) {
                seen.push((r.session_id.as_str(), r.kind));
                self.meter_note(step_id, &r.session_id, r.kind)?;
            }
        }
        super::audit::store(&self.db, self.plan_id, &self.cfg.run_id, step_id, &rows)
    }

    /// Keeps what a session's lines showed since the last look under the step (PLAN-SLIM step 9).
    pub(super) fn meter_note(&self, step_id: Option<i64>, session_id: &str, kind: &str) -> Res<()> {
        let at = super::meter::At {
            plan_id: self.plan_id,
            run_id: &self.cfg.run_id,
            step_id,
        };
        super::meter::note(&self.db, self.env, at, session_id, kind)
    }

    fn stop_asked(&self) -> bool {
        self.controls.stop_asked().is_some()
    }

    fn check_env<'e>(&mut self) -> (Env<'e>, Option<Box<dyn PageReader + Send>>) {
        let mut e = Env::new(&self.cfg.root);
        e.vars = self.cfg.vars.clone();
        e.timeout = self.cfg.timeout;
        e.urls = self
            .copy_site
            .as_ref()
            .map(|c| c.moves())
            .unwrap_or_default();
        (e, self.page.take())
    }

    /// The whole run.
    pub fn run(mut self, forward: &mut dyn FnMut(&AgentEvent)) -> Res<RunReport> {
        // A proposed start form is answered once before the run: until it is signed the run does not start.
        let scope = startform::Scope {
            ranges: self.cfg.ranges.clone(),
            only_step: self.cfg.only_step.clone(),
        };
        if let Some(why) = startform::waits_for(&self.db, self.plan_id, &scope)? {
            self.line(None, startform::WAITS_EVENT, &why, json!({}))?;
            let project = self.project_label();
            self.tell_owner(
                None,
                "problem",
                None,
                start_form_key(self.plan_id),
                format!("{project}: the run needs its start form"),
                format!("{why}\n\nOpen the plan and answer the start form; the run starts once it is signed."),
            )?;
            self.report.status = "waiting".into();
            self.report.message = why;
            return Ok(self.report);
        }
        self.clear_old_alerts()?;
        db::run_start(&self.db, self.plan_id, &self.cfg.run_id)?;
        db::plan_set_status(&self.db, self.plan_id, "running")?;
        // The owner's start-form choices for owner steps are settings the code applies, not words a model remembers.
        if !super::ownerstep::apply_choices(&self.db, self.plan_id)?.is_empty() {
            self.write_view()?;
        }
        self.line(
            None,
            "run_started",
            "runner v2",
            json!({"root": self.cfg.root}),
        )?;
        self.open_run()?;
        // What the owner settled since the last run is learned first (step 51).
        self.learn_ways()?;
        // Blockers from earlier runs: an item for each open one, superseded ones dropped with theirs.
        self.sync_blockers()?;
        let (env, page) = self.check_env();
        baseline::clean_start(&self.db, self.plan_id, &self.cfg.run_id, &env)?;
        self.page = page;
        // Done steps whose own checks fail now are worked again in this run (earlier.rs).
        self.start_sweep()?;
        self.start_snap = self.snapshot().ok();
        // The plan's index (lanes plan step 3), built from the project as the run finds it.
        if let Err(e) = super::index::build(&self.db, self.plan_id, &self.cfg.root) {
            self.line(None, super::index::FAILED_EVENT, &e, json!({}))?;
        }

        let mut ended: Option<(&'static str, String)> = None;
        // Passes over the plan until one does nothing more: a step skipped for its Needs runs in a later pass once the
        // step it needs is done.
        'passes: loop {
            // More than one agent at a time: the lanes carry the run (lanes plan step 8); one lane runs as below.
            if self.cfg.lanes > 1 {
                ended = self.run_lanes(forward)?;
                break 'passes;
            }
            let mut moved = false;
            let all = db::steps(&self.db, self.plan_id)?;
            for id in work_order(&all) {
                if self.stop_asked() {
                    ended = Some(("stopped", "Stopped by you.".into()));
                    break 'passes;
                }
                let all = db::steps(&self.db, self.plan_id)?;
                let Some(step) = all.iter().find(|s| s.id == id).cloned() else {
                    continue;
                };
                if finished(&step) || step.status.parked() {
                    continue;
                }
                // Outside the steps the owner chose for this run: left as it is, for a later run (F30).
                if !self.cfg.covers(&step, &all) {
                    continue;
                }
                // A plan change waiting for the owner's confirm touches it: it waits; every other step goes on.
                if let Some(c) = change::holding(&self.db, &step)? {
                    if self.held.insert((step.id, c.id)) {
                        self.line(
                            Some(step.id),
                            change::HELD_EVENT,
                            &format!("step {}: waits for plan change {} (your confirm); every other step goes on", step.number, c.id),
                            json!({"change_id": c.id, "handover": false}),
                        )?;
                    }
                    continue;
                }
                let subs: Vec<&Step> = all
                    .iter()
                    .filter(|c| c.parent_id == Some(step.id))
                    .collect();
                if waits_for_subs(&step, &all) {
                    // The parent is done when its sub-steps are; it waits for them.
                    continue;
                }
                if let Some(why) = unmet(&step, &all) {
                    if self.skipped.insert(step.id) {
                        self.line(
                            Some(step.id),
                            "step_skipped",
                            &format!("step {}: {why}", step.number),
                            json!({}),
                        )?;
                    }
                    continue;
                }
                if !subs.is_empty()
                    && subs.iter().all(|c| finished(c) || c.status.gone())
                    && self.parent_done(&step)?
                {
                    moved = true;
                    if let Some(e) = self.pause_after(&step, true)? {
                        ended = Some(e);
                        break 'passes;
                    }
                    continue;
                }
                // The run's own budget is used up: it stops before this step, with nothing half done (F3).
                if self.cfg.budget_usd > 0.0 {
                    let spent = self.run_cost()?;
                    if spent >= self.cfg.budget_usd {
                        let m = format!(
                            "The run reached its budget of ${:.2} (spent ${spent:.2}) before step {}. Raise the budget and resume to go on.",
                            self.cfg.budget_usd, step.number
                        );
                        self.line(
                            Some(step.id),
                            "budget_reached",
                            &m,
                            json!({"budget_usd": self.cfg.budget_usd, "spent_usd": spent}),
                        )?;
                        self.report.budget_reached = Some(self.cfg.budget_usd);
                        self.tell_budget(&step, &m)?;
                        ended = Some(("stopped", m));
                        break 'passes;
                    }
                }
                moved = true;
                let worked = self.work(&step, forward)?;
                match worked {
                    Worked::Stopped => {
                        let why = self
                            .budget_stop
                            .take()
                            .unwrap_or_else(|| "Stopped by you.".into());
                        ended = Some(("stopped", why));
                        break 'passes;
                    }
                    Worked::Paused => {
                        ended = Some((
                            "paused",
                            format!("Paused in step {}. Resume to go on.", step.number),
                        ));
                        break 'passes;
                    }
                    Worked::Done | Worked::SetAside | Worked::Waiting | Worked::Held => {
                        if let Some(e) = self.pause_after(&step, matches!(worked, Worked::Done))? {
                            ended = Some(e);
                            break 'passes;
                        }
                    }
                }
            }
            if !moved {
                // Words the owner typed after the last turns are read before the run ends: a step they add (his
                // confirm of its plan change card) runs in this run.
                let before = db::steps(&self.db, self.plan_id)?.len();
                self.late_words()?;
                if db::steps(&self.db, self.plan_id)?.len() == before {
                    break;
                }
            }
        }

        self.late_words()?;
        let all = db::steps(&self.db, self.plan_id)?;
        // A step done in this run no longer needs what it asked for: its open blockers go, with their items.
        self.sync_blockers()?;
        // Open steps outside the owner's chosen steps are left for a later run: they wait for nothing here (F30).
        let mut left_out: Vec<String> = Vec::new();
        for s in &all {
            if s.status == Status::Waiting && self.cfg.covers(s, &all) {
                self.report
                    .waiting
                    .push((s.number.clone(), self.waiting_words(s)?));
                continue;
            }
            if finished(s) || s.status.parked() {
                continue;
            }
            if !self.cfg.covers(s, &all) {
                left_out.push(s.number.clone());
                continue;
            }
            let why = match change::holding(&self.db, s)? {
                Some(c) => format!("waits for plan change {} (your confirm)", c.id),
                None => unmet(s, &all).unwrap_or_else(|| "waits for its sub-steps".into()),
            };
            self.report.waiting.push((s.number.clone(), why));
        }
        // A step the owner asked for whose card still waits is in no row yet: the run waits for it all the same.
        for c in change::pending(&self.db, self.plan_id)? {
            for (n, title) in change::added(&c) {
                self.report.waiting.push((
                    n.clone(),
                    format!(
                        "step {n} ({title}) waits for plan change {} (your confirm)",
                        c.id
                    ),
                ));
            }
        }
        let status = match &ended {
            Some((status, _)) => *status,
            None if self.report.waiting.is_empty()
                && all.iter().all(|s| finished(s) || s.status.gone()) =>
            {
                "finished"
            }
            None if self.report.waiting.is_empty() && !left_out.is_empty() => {
                ended = Some((
                    "stopped",
                    format!(
                        "The steps you chose are done. Left for a later run: step{} {}.",
                        if left_out.len() == 1 { "" } else { "s" },
                        left_out.join(", ")
                    ),
                ));
                "stopped"
            }
            None => "waiting",
        };
        // The plan's own Done-when checks are run again once the run went through its steps (not when the owner stopped
        // or paused it): each result is a timeline line, and the report reads their last results.
        if matches!(status, "finished" | "waiting") {
            self.report.plan_checks = self.plan_checks()?;
        }
        self.report.judge_model = self.judge_model();
        self.report.judge_free = runjudge::on_free(&self.cfg.setup, &self.report.judge_model);
        let mut end_cost = 0.0;
        let mut status = status;
        if status == "finished" && !self.stop_asked() {
            end_cost = self.last_verdict(forward)?;
            // Step 52b: the plan is not finished without its judge's last verdict; stopped or paused while it waited
            // for the judge, the run ends so, and the next run asks for the verdict again.
            if self.stop_asked() {
                status = "stopped";
                ended = Some(("stopped", "Stopped by you.".into()));
            } else if self.controls.pausing() {
                self.controls.clear_pause();
                status = "paused";
                ended = Some((
                    "paused",
                    "Paused at the plan's end, before the judge's last verdict. Resume to go on."
                        .into(),
                ));
            }
        }
        self.report.status = status.to_string();
        self.report.message = ended.map(|(_, m)| m).unwrap_or_default();
        self.report.cost_usd = self.run_cost()? + end_cost + self.start_cost;
        self.report.decisions = decisions(&self.db, self.plan_id, &self.cfg.run_id)?;
        self.stop_copy_site()?;
        let reason = format!(
            "{} done, {} set aside, {} waiting, ${:.4} spent",
            self.report.done.len(),
            self.report.set_aside.len(),
            self.report.waiting.len(),
            self.report.cost_usd
        );
        self.line(
            None,
            "run_ended",
            &reason,
            json!({"status": status, "message": self.report.message, "cost_usd": self.report.cost_usd, "done": self.report.done, "set_aside": self.report.set_aside, "waiting": self.report.waiting, "not_verified": self.report.not_verified, "review_findings": self.report.review_findings, "decisions": self.report.decisions, "plan_checks": self.report.plan_checks, "judge_model": self.report.judge_model, "judge_free": self.report.judge_free, "last_verdict": self.report.last_verdict, "still_open": self.report.still_open}),
        )?;
        // The return point is closed: the files as the run left them are recorded, so a rewind can tell what changed
        // after it.
        let _ = self.env.return_point_close(&self.cfg.run_id);
        db::run_end(&self.db, &self.cfg.run_id, status)?;
        self.learn_ways()?;
        db::plan_set_status(&self.db, self.plan_id, status)?;
        self.retro()?;
        Ok(self.report)
    }

    /// The plan's judge's model (the owner's pick, else the run's model).
    fn judge_model(&self) -> String {
        if self.cfg.judge_model.trim().is_empty() {
            self.cfg.model.clone()
        } else {
            self.cfg.judge_model.clone()
        }
    }

    /// The model a stuck step's fresh eyes and doctor work with: the plan's judge's, the one picked on the start form
    /// (owner 2026-12-10: no ladder of stronger models in v2). The next step goes back to its own model.
    fn stuck_model(&self) -> String {
        self.judge_model()
    }

    /// Learns how the owner decides from the answers they settled (`ways.rs`, step 51); a timeline line for each keep
    /// question it brings to the Inbox. A learning that fails is a timeline line; the run goes on.
    fn learn_ways(&self) -> Res<()> {
        let after = ways::after(&crate::settings::get_all(&self.db).unwrap_or_default());
        match ways::learn(&self.judge(), Some(&self.cfg.run_id), after) {
            Ok(learned) => {
                for l in learned {
                    if let ways::Learned::Asked(id) = l {
                        self.line(
                            None,
                            LEARNED_EVENT,
                            "the plan's judge asks once whether to keep how you decide (the Inbox)",
                            json!({"way": id}),
                        )?;
                    }
                }
            }
            Err(e) => {
                self.line(
                    None,
                    LEARNED_EVENT,
                    &format!("could not learn from the owner's answers: {e}"),
                    json!({"error": e.to_string()}),
                )?;
            }
        }
        Ok(())
    }

    /// Step 52b: asks the plan's judge and waits for it; the plan never goes on without its one judge. A crashed
    /// session or an answer it could not read is rebuilt at once by the judge itself (`Judge::ask_about`: the same
    /// record, a new session that reads it and everything logged since). When even a new session cannot answer, the
    /// run says so once, waits (until a usage limit resets, else a minute while the provider or network is down) and
    /// asks again. Only the owner's Stop or Pause ends the wait (Err), or an error that is no limit and no outage and
    /// does not clear after `JUDGE_ERRORS` tries: the run then pauses with an Inbox notice (`judge_gave_up`).
    pub(super) fn ask_judge(
        &mut self,
        step: Option<&Step>,
        kind: &str,
        question: &str,
        evidence: &str,
        about: &str,
    ) -> Res<Result<runjudge::Asked, Waited>> {
        let run_id = self.cfg.run_id.clone();
        let step_id = step.map(|s| s.id);
        let mut said = false;
        let mut errors = 0u32;
        loop {
            // Lanes ask the plan's one judge in turn (its session is resumed for every question).
            let shared = self.shared.clone();
            let asked = {
                let _turn = shared.as_ref().map(|sh| sh.judge_turn());
                self.judge()
                    .ask_about(Some(&run_id), step, kind, question, evidence, about)
            };
            self.flush_audit(step_id)?;
            let why = match asked {
                Ok(a) => {
                    if said {
                        self.line(
                            step_id,
                            JUDGE_BACK_EVENT,
                            "the plan's judge answers again; the run goes on",
                            json!({"kind": kind}),
                        )?;
                    }
                    return Ok(Ok(a));
                }
                Err(why) => why,
            };
            let now = self.env.now_ms();
            let reset = crate::plan::limits::limit_reset_at(
                &why,
                jiff::Timestamp::from_millisecond(now).unwrap_or_else(|_| jiff::Timestamp::now()),
            );
            // A usage limit or an outage clears by itself, and the run waits for it however long it lasts. Any other
            // error (an answer no new session can give, a model that is not there, a refused login) is counted, and
            // after JUDGE_ERRORS in a row the run pauses with an Inbox notice (owner 2026-12-10).
            if reset.is_some() || kept::down_after_error(self.env, &self.cfg.setup, &why).is_some()
            {
                errors = 0;
            } else {
                errors += 1;
                if errors >= JUDGE_ERRORS {
                    self.judge_gave_up(step, kind, &why)?;
                    return Ok(Err(Waited::Paused));
                }
            }
            if !said {
                said = true;
                self.line(
                    step_id,
                    JUDGE_WAIT_EVENT,
                    &format!(
                        "the plan's judge is not answering ({}); the run waits for it and goes on by itself when it is back",
                        why.lines().next().unwrap_or("").trim()
                    ),
                    json!({"kind": kind, "why": why, "reset_at": reset}),
                )?;
            }
            let how = match reset {
                Some(at) => kept::wait_until(self.env, self.controls, at),
                None => {
                    let down = crate::plan::health::Down::Provider(why.clone());
                    kept::wait_healthy(self.env, self.controls, &self.cfg.setup, &down, 1).0
                }
            };
            if how != Waited::Back {
                self.line(
                    step_id,
                    JUDGE_WAIT_EVENT,
                    "the run stopped while it waited for the plan's judge",
                    json!({"kind": kind, "ended": format!("{how:?}")}),
                )?;
                return Ok(Err(how));
            }
        }
    }

    /// The plan's judge kept failing with an error that is no limit and no outage: the run pauses (as the owner's Pause
    /// does, so every wait on the judge ends as paused) and the Inbox says what failed and that Resume goes on.
    fn judge_gave_up(&mut self, step: Option<&Step>, kind: &str, why: &str) -> Res<()> {
        let first = why.lines().next().unwrap_or("").trim().to_string();
        let model = self.judge_model();
        self.line(
            step.map(|s| s.id),
            JUDGE_GAVE_UP_EVENT,
            &format!(
                "the plan's judge ({model}) failed {JUDGE_ERRORS} times in a row ({first}); the run pauses until you resume it"
            ),
            json!({"kind": kind, "why": why, "model": model, "tries": JUDGE_ERRORS}),
        )?;
        let at = step.map_or(String::new(), |s| format!(" at step {}", s.number));
        let project = self.project_label();
        self.tell_owner(
            step,
            "problem",
            None,
            format!("judge-failing:{}:{}", self.plan_id, self.cfg.run_id),
            format!("{project}: the run paused, its judge keeps failing"),
            format!(
                "The plan's judge ({model}) failed {JUDGE_ERRORS} times in a row{at}, and the error is not a usage \
                 limit or an outage that clears by itself: {first}. The run paused there with nothing lost. Fix what \
                 the error names (the judge's model in the plan's settings, its login or its provider), then Resume: \
                 the run asks the judge again from where it stopped."
            ),
        )?;
        self.controls.pause();
        Ok(())
    }

    /// The project's name as alerts say it: the real project's folder (not the copy's).
    fn project_label(&self) -> String {
        let folder = self.cfg.real_root.as_deref().unwrap_or(&self.cfg.root);
        folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.env.project_id().to_string())
    }

    /// One Inbox item for a stop the owner has to see (desktop notification and phone push follow from it): `answer`
    /// when only the owner can let the run go on, `problem` when something must be fixed. What the Inbox could not
    /// take is a timeline line; the run goes on.
    fn tell_owner(
        &self,
        step: Option<&Step>,
        kind_of: &str,
        form: Option<Value>,
        key: String,
        title: String,
        text: String,
    ) -> Res<()> {
        let item = NewItem {
            kind_of: kind_of.into(),
            kind: "run".into(),
            title,
            text,
            key: Some(key),
            open: Some(
                json!({"label": "Open the plan", "view": "plan", "projectId": self.env.project_id()}),
            ),
            form,
            source: None,
        };
        if let Err(e) = self.env.inbox_add(&item) {
            self.line(step.map(|s| s.id), "inbox_failed", &e, json!({}))?;
        }
        Ok(())
    }

    /// The run stopped at its budget: the owner hears it, not only the timeline.
    pub(super) fn tell_budget(&self, step: &Step, said: &str) -> Res<()> {
        let project = self.project_label();
        self.tell_owner(
            Some(step),
            "problem",
            None,
            budget_key(self.plan_id),
            format!("{project}: the run stopped at its budget"),
            said.to_string(),
        )
    }

    /// The alerts an earlier stop left that this run's start has answered: the start form is signed, the budget is
    /// raised (the run started again), and steps that no longer wait for the owner lose theirs.
    fn clear_old_alerts(&self) -> Res<()> {
        let mut failed = Vec::new();
        for key in [start_form_key(self.plan_id), budget_key(self.plan_id)] {
            if let Err(e) = self.env.inbox_resolve(&key) {
                failed.push(e);
            }
        }
        let resolve = |k: &str| self.env.inbox_resolve(k);
        if let Err(e) = super::ownerstep::clear_alerts(&self.db, self.plan_id, &resolve) {
            failed.push(e);
        }
        for e in failed {
            self.line(None, "inbox_failed", &e, json!({}))?;
        }
        Ok(())
    }

    /// The plan's judge (`runjudge.rs`), on its model, with its log file kept beside the run's database.
    pub(super) fn judge(&self) -> runjudge::Judge<'_> {
        let dir = self
            .cfg
            .db_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.cfg.root.join(".jagnar"));
        runjudge::Judge {
            db: &self.db,
            env: self.env,
            setup: &self.cfg.setup,
            plan_id: self.plan_id,
            model: self
                .verdict_model
                .clone()
                .unwrap_or_else(|| self.judge_model()),
            root: self.cfg.root.clone(),
            log_file: Some(
                dir.join("judge")
                    .join(format!("plan-{}", self.plan_id))
                    .join("log.txt"),
            ),
        }
    }

    /// The judge's last verdict on the plan, once every step is done (step 47a; it folds in the old finishing pass):
    /// the runner runs the project's full checks and hands the judge them with the run's whole diff; the judge
    /// decides, sends fixes to a worker session it directs (the checks and diff are taken again after each), and ends
    /// with the still-open list. The run waits for the judge (`ask_judge`); stopped or paused while it waited is a
    /// timeline line. Answers the cost.
    fn last_verdict(&mut self, forward: &mut dyn FnMut(&AgentEvent)) -> Res<f64> {
        let mut cost = 0.0;
        for round in 1..=END_ROUNDS {
            let evidence = self.end_evidence();
            let final_model = self.final_model();
            let cheaper = final_model != self.judge_model();
            self.verdict_model = cheaper.then(|| final_model.clone());
            let mut asked = self.ask_judge(None, "plan_end", runjudge::END_QUESTION, &evidence, "");
            self.verdict_model = None;
            // A cheaper verdict never passes what the full one would hold: "decided" with a check the runner saw fail
            // is asked again of the plan's own judge.
            if cheaper
                && evidence_fails(&evidence)
                && let Ok(Ok(first)) = &asked
                && matches!(first.verdict, runjudge::Verdict::Decided { .. })
            {
                let spent = first.cost;
                let again =
                    self.ask_judge(None, "plan_end", runjudge::END_QUESTION, &evidence, "")?;
                asked = Ok(again.map(|mut a| {
                    a.cost += spent;
                    a
                }));
            }
            let asked = asked?;
            let a = match asked {
                Ok(a) => a,
                Err(how) => {
                    self.line(
                        None,
                        PLAN_VERDICT_EVENT,
                        &format!(
                            "the judge gave no last verdict: the run was {} while it waited for the judge",
                            if how == Waited::Paused { "paused" } else { "stopped" }
                        ),
                        json!({"given": false}),
                    )?;
                    return Ok(cost);
                }
            };
            cost += a.cost;
            self.report.still_open = a.still_open.clone();
            let line = a.verdict.line();
            match &a.verdict {
                runjudge::Verdict::SendBack { what, rests_on } if round < END_ROUNDS => {
                    self.line(
                        None,
                        PLAN_VERDICT_EVENT,
                        &format!("the judge sends fixes to a worker session: {line}"),
                        json!({"verdict": "send_back", "round": round, "by": a.by, "cost": a.cost}),
                    )?;
                    let (fixed, c) = self.end_fix(what, rests_on, forward)?;
                    cost += c;
                    runjudge::note(
                        &self.db,
                        self.plan_id,
                        Some(&self.cfg.run_id),
                        None,
                        "event",
                        &format!("the worker session for your fixes ended: {fixed}"),
                    )?;
                    continue;
                }
                runjudge::Verdict::SendBack { what, .. } => {
                    if !self.report.still_open.contains(what) {
                        self.report.still_open.push(what.clone());
                    }
                }
                runjudge::Verdict::Report { line } | runjudge::Verdict::LeaveOpen { line } => {
                    if !self.report.still_open.contains(line) {
                        self.report.still_open.push(line.clone());
                    }
                }
                runjudge::Verdict::AskOwner {
                    problem, options, ..
                } => {
                    let l = if options.is_empty() {
                        format!("for you to decide: {problem}")
                    } else {
                        format!("for you to decide: {problem} ({})", options.join(" / "))
                    };
                    self.report.still_open.push(l);
                }
                runjudge::Verdict::Decided { .. } => {}
            }
            self.report.last_verdict = line.clone();
            self.line(
                None,
                PLAN_VERDICT_EVENT,
                &format!("the judge's last verdict: {line}"),
                json!({"verdict": a.verdict.kind(), "round": round, "by": a.by, "cost": a.cost, "still_open": self.report.still_open, "free": self.report.judge_free}),
            )?;
            return Ok(cost);
        }
        Ok(cost)
    }

    /// The model of the judge's last verdict (step 11c): the owner's setting, else Sonnet when the judge runs on a
    /// stronger model, else the judge's own. The judge's session is rebuilt from its index for it.
    fn final_model(&self) -> String {
        let set = self.cfg.final_model.trim();
        if !set.is_empty() {
            return set.to_string();
        }
        let judge = self.judge_model();
        let l = judge.to_lowercase();
        if l.starts_with("claude-") && !l.contains("sonnet") && !l.contains("haiku") {
            DEFAULT_FINAL_MODEL.to_string()
        } else {
            judge
        }
    }

    /// What the runner hands the judge at the plan's end: the project's full checks run again against the clean
    /// start (tests and static checks), the plan's own checks, and the run's whole diff.
    fn end_evidence(&mut self) -> String {
        let mut p =
            String::from("The project's full checks now (against the run's clean start):\n");
        let (env, page) = self.check_env();
        let starts = baseline::load(&self.db, &self.cfg.run_id).unwrap_or_default();
        if starts.is_empty() {
            p.push_str("(the project has no test command or static checks)\n");
        }
        for start in &starts {
            let now = baseline::take(
                &baseline::Probe {
                    kind: start.kind.clone(),
                    command: start.command.clone(),
                },
                &env,
            );
            let c = baseline::compare(start, &now);
            if c.ok {
                p.push_str(&format!(
                    "`{}` ({}): as good as at the clean start\n",
                    now.command, now.kind
                ));
            } else {
                p.push_str(&format!(
                    "`{}` ({}): worse than at the clean start: {}\n{}\n",
                    now.command,
                    now.kind,
                    baseline::failures(&c).join("; "),
                    now.tail
                ));
            }
        }
        drop(env);
        self.page = page;
        if let Some(ok) = self.report.plan_checks {
            p.push_str(if ok {
                "The plan's own Done-when checks pass.\n"
            } else {
                "The plan's own Done-when checks fail (see the timeline's plan_checks line).\n"
            });
        }
        // Every done step's own checks once more: the run is not finished while a later step broke an earlier one.
        let probes = baseline::probes(&self.db, self.plan_id, &self.cfg.root).unwrap_or_default();
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let broken = earlier::rerun(
            &self.db,
            self.plan_id,
            &self.cfg.run_id,
            None,
            &probes,
            &mut env,
        );
        drop(env);
        self.page = page;
        match broken {
            Ok(b) if b.is_empty() => p.push_str("Every done step's own checks pass now.\n"),
            Ok(b) => {
                p.push_str(&format!(
                    "{} (a later step or a chat broke them; send the fixes back):\n",
                    earlier::END_MARK
                ));
                for x in &b {
                    p.push_str(&format!(
                        "- {}\n",
                        checks::hide(&x.failure(OUTPUT_IN_FAILURE), &self.cfg.vars)
                            .replace('\n', "\n    ")
                    ));
                }
            }
            Err(e) => p.push_str(&format!(
                "The done steps' own checks could not run again: {e}\n"
            )),
        }
        p.push_str("\nThe run's whole diff:\n");
        let changes = self
            .start_snap
            .clone()
            .ok_or_else(|| "no snapshot of the run's start".to_string())
            .and_then(|snap| self.changes_since(&snap));
        match changes {
            Ok((changes, _)) if changes.is_empty() => p.push_str("(no file changed in this run)\n"),
            Ok((changes, _)) => {
                let mut used = 0;
                for c in &changes {
                    if used >= END_DIFF_CHARS {
                        p.push_str(&format!(
                            "{} ({}; diff left out: read the file)\n",
                            c.path, c.kind
                        ));
                        continue;
                    }
                    let d: String = c.diff.chars().take(END_DIFF_CHARS - used).collect();
                    used += d.chars().count();
                    p.push_str(&format!("--- {} ({})\n{d}\n", c.path, c.kind));
                }
            }
            Err(e) => p.push_str(&format!(
                "(the diff could not be taken: {e}; read the files)\n"
            )),
        }
        p
    }

    /// A worker session the judge directs at the plan's end: what to fix and what it rests on, in the project, on the
    /// run's model and mode. Answers how it ended and what it cost.
    fn end_fix(
        &mut self,
        what: &str,
        rests_on: &str,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<(String, f64)> {
        let prompt = format!(
            "Every step of the plan {} is done; its judge looked at the whole run and sends this back.\n\nFix: \
             {what}\nIt rests on: {rests_on}\n\nFix only that, keep everything else as it is, and run the \
             project's tests. End with one short paragraph: what you changed and what you ran.",
            self.plan_file
        );
        let (agent, model) = self.cfg.setup.route(&self.cfg.model);
        let req = crate::plan::env::TurnRequest {
            session_id: None,
            prompt,
            model,
            mode: self.cfg.mode.clone(),
            agent: agent.clone(),
            base_url: self.cfg.setup.base_url.clone(),
            effort: self.cfg.setup.effort.clone(),
            lean: self.cfg.setup.lean,
            index_tools: true,
            browser_tools: false,
            context: None,
            setup: self.cfg.setup.setups.get(&agent).cloned(),
            title: Some(format!("Judge's fixes: {}", self.plan_file)),
            ruled: true,
            plan_rules: self.cfg.setup.plan_rules.clone(),
            mcp_servers: Vec::new(),
        };
        let end = self.env.agent_turn(&req, &mut |e| {
            if let Some(e) = e {
                forward(e);
            }
            crate::plan::env::Flow::Go
        });
        if let Ok(e) = &end {
            self.env.agent_stop(&e.session_id);
        }
        let (said, cost) = match end {
            Ok(e) if !e.is_error => (
                e.result
                    .clone()
                    .unwrap_or_else(|| "it ended without a word".into()),
                e.cost_usd,
            ),
            Ok(e) => (
                format!(
                    "it stopped with an error: {}",
                    e.result.clone().unwrap_or_default()
                ),
                e.cost_usd,
            ),
            Err(e) => (format!("it could not start: {e}"), 0.0),
        };
        self.line(
            None,
            END_FIX_EVENT,
            &format!("the judge's worker session: {}", said.trim()),
            json!({"what": what, "rests_on": rests_on, "cost": cost}),
        )?;
        Ok((said.trim().to_string(), cost))
    }

    /// Before the first step: the done steps' own checks run again (earlier.rs). For each step with one that fails now
    /// (changed since it was done: a later step, a chat, a hand edit) the plan's judge reads the failure; a step it
    /// finds really broken is opened again and worked in this run, a false alarm stays done with the judge's reason.
    fn start_sweep(&mut self) -> Res<()> {
        let all = db::steps(&self.db, self.plan_id)?;
        let probes = baseline::probes(&self.db, self.plan_id, &self.cfg.root).unwrap_or_default();
        let mut any = false;
        for s in all
            .iter()
            .filter(|s| earlier::done(s) && self.cfg.covers(s, &all))
        {
            if db::checks(&self.db, self.plan_id, Some(s.id))?
                .iter()
                .any(|c| earlier::rerunnable(c, &probes))
            {
                any = true;
                break;
            }
        }
        if !any {
            return Ok(());
        }
        self.find_copy_site(None)?;
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let ran = earlier::rerun(
            &self.db,
            self.plan_id,
            &self.cfg.run_id,
            None,
            &probes,
            &mut env,
        );
        drop(env);
        self.page = page;
        let mut by_step: Vec<(Step, Vec<earlier::Broken>)> = Vec::new();
        for b in ran? {
            let Some(s) = all.iter().find(|s| s.id == b.step_id) else {
                continue;
            };
            if !self.cfg.covers(s, &all) {
                continue;
            }
            match by_step.iter_mut().find(|(st, _)| st.id == s.id) {
                Some((_, v)) => v.push(b),
                None => by_step.push((s.clone(), vec![b])),
            }
        }
        for (step, broken) in by_step {
            if self.stop_asked() {
                return Ok(());
            }
            let evidence = checks::hide(
                &broken
                    .iter()
                    .map(|b| {
                        format!(
                            "- {}\n",
                            b.failure(OUTPUT_IN_FAILURE).replace('\n', "\n    ")
                        )
                    })
                    .collect::<String>(),
                &self.cfg.vars,
            );
            let about = format!("step {} is done but its checks fail now", step.number);
            let asked = match self.ask_judge(
                Some(&step),
                earlier::START_KIND,
                &earlier::start_question(&step.number),
                &evidence,
                &about,
            )? {
                Ok(a) => a,
                // Stopped or paused while the judge was asked: the next run reads it again.
                Err(_) => return Ok(()),
            };
            self.start_cost += asked.cost;
            let items: Vec<String> = broken.iter().map(earlier::Broken::item).collect();
            match &asked.verdict {
                runjudge::Verdict::Decided { .. } | runjudge::Verdict::Report { .. } => {
                    let why = match &asked.verdict {
                        runjudge::Verdict::Decided { answer, why, .. } if why.is_empty() => {
                            answer.as_str()
                        }
                        runjudge::Verdict::Decided { why, .. } => why.as_str(),
                        runjudge::Verdict::Report { line } => line.as_str(),
                        _ => "",
                    };
                    self.line(
                        Some(step.id),
                        gate::RULED_EVENT,
                        &format!(
                            "step {}: its checks fail now ({}); the judge finds it a false alarm and it stays done: {why}",
                            step.number,
                            items.join("; ")
                        ),
                        gate::ruled_data(earlier::STAGE, &gate::key(earlier::STAGE, &items), true, asked.verdict.kind(), why),
                    )?;
                }
                _ => {
                    db::step_set_status(&self.db, step.id, Status::Open)?;
                    self.line(
                        Some(step.id),
                        earlier::REOPENED_EVENT,
                        &format!(
                            "step {} was done, but its checks fail now ({}); it is worked again in this run: {}",
                            step.number,
                            items.join("; "),
                            asked.verdict.line()
                        ),
                        json!({"items": items, "verdict": asked.verdict.kind()}),
                    )?;
                }
            }
        }
        self.write_view()
    }

    /// The plan's own Done-when checks (plan level, no step), run again at the end. None when the plan has none.
    fn plan_checks(&mut self) -> Res<Option<bool>> {
        if db::checks(&self.db, self.plan_id, None)?.is_empty() {
            return Ok(None);
        }
        self.find_copy_site(None)?;
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let ran = checks::run_all(
            &self.db,
            self.plan_id,
            None,
            Some(&self.cfg.run_id),
            &mut env,
        );
        drop(env);
        self.page = page;
        let (ok, results) = ran?;
        let failed: Vec<String> = results
            .iter()
            .filter(|(_, o)| o.ok == Some(false))
            .map(|(c, _)| view::check_words(c))
            .collect();
        let reason = if ok {
            "the plan's own checks pass at the end of the run".to_string()
        } else {
            format!(
                "the plan's own checks fail at the end of the run: {}",
                failed.join("; ")
            )
        };
        self.line(
            None,
            PLAN_CHECKS_EVENT,
            &reason,
            json!({"ok": ok, "failed": failed}),
        )?;
        Ok(Some(ok))
    }

    /// The retro of this run (`retro.rs`), started by the run itself once it ended, with the small model on the run's
    /// agent (Jagnar core's free models when it cannot answer; no model: only what the code proves is kept). A run has
    /// one retro: the report window's retro then finds it and asks no model. A retro that cannot run is a timeline
    /// line; the run's end stands.
    fn retro(&self) -> Res<()> {
        let model = if self.cfg.handover_model.is_empty() {
            handover::small_model(&self.cfg.setup, &self.cfg.model)
        } else {
            self.cfg.handover_model.clone()
        };
        let iv = Interviewer {
            db: &self.db,
            env: self.env,
            setup: &self.cfg.setup,
            model: &model,
            reader: &model,
        };
        let inbox = blockers::EnvInbox(self.env);
        let folder = self
            .cfg
            .real_root
            .clone()
            .unwrap_or_else(|| self.cfg.root.clone());
        if let Err(e) = retro::retro(
            &iv,
            &inbox,
            self.plan_id,
            &self.cfg.run_id,
            &folder,
            &folder.join(retro::TASKLIST),
        ) {
            self.line(
                None,
                "retro_failed",
                &format!("the retro could not run: {e}"),
                json!({}),
            )?;
        }
        Ok(())
    }

    /// Before the first step: the return point (files and database) and, in a copy-first run, the copy's note for
    /// every step. A return point that cannot be taken is said, and the run goes on (a failed step is still undone
    /// by its own return point).
    fn open_run(&self) -> Res<()> {
        match kept::return_point_open(self.env, &self.cfg.root, &self.cfg.run_id, &self.plan_file) {
            Ok(said) => self.line(
                None,
                "return_point",
                &format!("{said}; kept before every run, so the whole run can be undone in one action"),
                json!({"saved": true}),
            )?,
            Err(e) => self.line(
                None,
                "return_point",
                &format!("none for this run: {e}; the run goes on, a failed step is still undone by itself"),
                json!({"saved": false}),
            )?,
        }
        if let Some(id) = &self.cfg.copy_id
            && let Some((said, note)) = kept::copy_notes(id)
        {
            self.line(
                None,
                "copy_first",
                &format!("{said}; you chose to work on a copy first for this run"),
                json!({"copy": id}),
            )?;
            kept::copy_fact(&self.db, self.plan_id, &note)?;
        }
        Ok(())
    }

    /// What this run's attempts cost (every try and every wait).
    fn run_cost(&self) -> Res<f64> {
        let mut total = 0.0;
        for s in db::steps(&self.db, self.plan_id)? {
            total += db::attempts(&self.db, s.id)?
                .iter()
                .filter(|a| a.run_id == self.cfg.run_id)
                .map(|a| a.cost)
                .sum::<f64>();
        }
        Ok(total)
    }

    /// After a whole step: the run stops here when the owner pressed Pause, or (after a done step) when it was set
    /// to pause after every step and another step is left. The next run goes on from the next open step.
    fn pause_after(&mut self, step: &Step, done: bool) -> Res<Option<(&'static str, String)>> {
        if self.controls.pausing() {
            self.controls.clear_pause();
            return Ok(Some((
                "paused",
                format!("Paused after step {}. Resume to go on.", step.number),
            )));
        }
        if done && self.cfg.pause == Some(PauseMode::Step) {
            let left = db::steps(&self.db, self.plan_id)?
                .iter()
                .any(|s| !finished(s) && !s.status.parked());
            if left {
                return Ok(Some((
                    "stopped",
                    format!(
                        "Paused after step {}, as chosen. Run again to go on.",
                        step.number
                    ),
                )));
            }
        }
        Ok(None)
    }

    /// A parent whose sub-steps are all done: its own checks (if any) decide. True when it is done now; false when
    /// its checks fail and it gets an attempt of its own.
    fn parent_done(&mut self, step: &Step) -> Res<bool> {
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let shared = self.shared.clone();
        let mut all = || {
            checks::run_all(
                &self.db,
                self.plan_id,
                Some(step.id),
                Some(&self.cfg.run_id),
                &mut env,
            )
        };
        // With lanes, the checks wait until no lane is in a turn (D2).
        let (ok, results) = match &shared {
            Some(sh) => sh.check(all),
            None => all(),
        }?;
        drop(env);
        self.page = page;
        if !ok {
            return Ok(false);
        }
        let mut evidence = vec!["all sub-steps done".to_string()];
        evidence.extend(results.iter().map(|(c, o)| outcome_words(c, o)));
        self.mark_done(step, &evidence)?;
        Ok(true)
    }

    fn mark_done(&mut self, step: &Step, evidence: &[String]) -> Res<()> {
        let note = format!("Checked by the runner: {}.", evidence.join("; "));
        db::step_set_done_note(&self.db, step.id, &note)?;
        db::step_set_status(&self.db, step.id, Status::Done)?;
        self.line(
            Some(step.id),
            "step_done",
            &format!("step {} done", step.number),
            json!({"evidence": evidence}),
        )?;
        self.report.done.push(step.number.clone());
        // A retro's lesson about steps that are all done now is no longer needed (its Inbox item goes at the next sync).
        change::close_stale_lessons(&self.db, self.plan_id, Some(&self.cfg.run_id))?;
        for c in std::mem::take(&mut self.not_verified) {
            self.report.not_verified.push((step.number.clone(), c));
        }
        for f in std::mem::take(&mut self.review_notes) {
            self.report.review_findings.push((step.number.clone(), f));
        }
        self.review_list(step)?;
        self.write_view()
    }

    /// A done step's "eyes" checks go on the plan's one review list in the Inbox (the old runner's item, so the plan
    /// view marks the step and "All fine" or the owner's words answer it); what an earlier run put there and nobody
    /// answered yet stays. The run is never held for it.
    fn review_list(&mut self, step: &Step) -> Res<()> {
        use crate::plan::review as look;
        use crate::plan::runner::LookItem;
        let whats: Vec<String> = db::checks(&self.db, self.plan_id, Some(step.id))?
            .iter()
            .filter(|c| c.kind == "eyes")
            .map(|c| eyes_words(&view::check_words(c)))
            .collect();
        if whats.is_empty() || self.plan_file.is_empty() {
            return Ok(());
        }
        let pid = self.env.project_id().to_string();
        let key = look::key(&pid, &self.plan_file);
        let mut entries = look::open_entries(self.env.inbox_by_key(&key).ok().flatten().as_ref());
        for what in whats {
            let item = LookItem {
                number: Some(step.number.clone()),
                title: step.title.clone(),
                what,
            };
            if !entries.contains(&item) {
                entries.push(item);
            }
        }
        let preview = self
            .env
            .project_settings()
            .map(|p| p.preview_url)
            .unwrap_or_default();
        let folder = self.cfg.real_root.as_deref().unwrap_or(&self.cfg.root);
        let project = folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let item = look::inbox_item(
            &pid,
            &project,
            &self.plan_file,
            &self.cfg.run_id,
            &preview,
            &entries,
        );
        if let Err(e) = self.env.inbox_add(&item) {
            self.line(Some(step.id), "inbox_failed", &e, json!({}))?;
        }
        Ok(())
    }

    /// A short line for what is ready for the owner: the step's own summary of its prep, else the judge's line, else the
    /// first piece of evidence, else a plain default. One line, no brackets (the plan file puts it in brackets).
    fn ready_words(&self, step: &Step, v: &Verdict) -> String {
        let summary = claims::ready_of(&self.db, &self.cfg.run_id, step.id)
            .ok()
            .flatten()
            .map(|(s, _)| s)
            .filter(|s| !s.trim().is_empty());
        let raw = summary
            .or_else(|| v.left_open.clone())
            .or_else(|| v.evidence.first().cloned())
            .unwrap_or_else(|| format!("the prep for step {} is done", step.number));
        let line = raw
            .lines()
            .next()
            .unwrap_or_default()
            .replace(['(', ')'], "");
        let line = line.trim();
        let cut: String = line.chars().take(160).collect();
        if cut.is_empty() {
            format!("the prep for step {} is done", step.number)
        } else {
            cut
        }
    }

    /// The words for a step that waits for the owner: what is ready for the owner.
    fn waiting_words(&self, step: &Step) -> Res<String> {
        let ready = db::owner_step(&self.db, step.id)?
            .map(|o| o.ready)
            .unwrap_or_default();
        Ok(if ready.trim().is_empty() {
            "waits for you: the step is yours to do".to_string()
        } else {
            format!("waits for you: {}", ready.trim())
        })
    }

    /// An owner step the owner chose to leave open finished its prep and passed its checks: the code (not the judge)
    /// puts it in the waiting-for-owner state; the work stays, the plan file says what is ready.
    fn wait_for_owner(&mut self, step: &Step, ready: &str) -> Res<()> {
        db::step_set_status(&self.db, step.id, Status::Waiting)?;
        db::owner_step_ready(&self.db, step.id, ready)?;
        self.line(
            Some(step.id),
            WAITING_EVENT,
            &format!("step {}: waits for you: {ready}", step.number),
            json!({"ready": ready}),
        )?;
        let project = self.project_label();
        self.tell_owner(
            Some(step),
            "answer",
            Some(super::ownerstep::alert_form()),
            super::ownerstep::alert_key(self.plan_id, step.id),
            format!("{project}: step {} waits for you", step.number),
            format!(
                "Step {} ({}) is yours to do, and the run has it ready: {ready}\n\nWhen it is done, answer I did it (here or in the Plan view), or let the run do it.",
                step.number, step.title
            ),
        )?;
        self.write_view()
    }

    fn set_aside(&mut self, step: &Step, why: &str) -> Res<()> {
        db::step_set_status(&self.db, step.id, Status::SetAside)?;
        self.line(
            Some(step.id),
            "step_set_aside",
            &format!("step {}: {why}; the run goes on", step.number),
            json!({}),
        )?;
        self.report
            .set_aside
            .push((step.number.clone(), why.to_string()));
        self.write_view()
    }

    /// A question for the owner that shares its cause with another step's open question becomes one question
    /// (`blockers::join`; seen 2026-12-16: one false scan alarm raised four blockers in four steps). The same grant or
    /// secret joins at once; any other kind is the plan's judge's to read: it names the open question it is the same
    /// as, or none. Stopped while the judge was asked: the blocker stays its own question.
    pub(super) fn merge_blockers(&mut self) -> Res<()> {
        let run_id = self.cfg.run_id.clone();
        for (b, leads) in blockers::merge_candidates(&self.db, self.plan_id)? {
            if let Some(l) = leads.iter().find(|l| blockers::same_by_kind(&b, l)) {
                blockers::join(&self.db, &b, l, Some(&run_id), "the same question")?;
                continue;
            }
            let num = |id: Option<i64>| {
                id.and_then(|i| db::step_get(&self.db, i).ok())
                    .map(|s| s.number)
                    .unwrap_or_default()
            };
            let step = match b.step_id {
                Some(id) => Some(db::step_get(&self.db, id)?),
                None => None,
            };
            let evidence = checks::hide(
                &format!(
                    "Blocker {} of step {} ({}): {}\nTried: {}\n\nOpen with the owner now, from other steps:\n{}",
                    b.id,
                    num(b.step_id),
                    b.kind,
                    b.need.trim(),
                    b.tried.trim(),
                    leads
                        .iter()
                        .map(|l| format!(
                            "- blocker {} of step {}: {}\n",
                            l.id,
                            num(l.step_id),
                            l.need.trim()
                        ))
                        .collect::<String>()
                ),
                &self.cfg.vars,
            );
            let question = format!(
                "Step {} brings a question to the owner (blocker {}). Other steps have questions of the same kind open \
                 with the owner (in the evidence). Is blocker {} the same cause as one of them, so that the owner's one \
                 answer settles both? Answer \"decided\" with \"answer\" the number of the blocker it is the same as, \
                 or \"none\" when it asks the owner something else.",
                num(b.step_id),
                b.id,
                b.id
            );
            let about = format!(
                "whether step {}'s question is one the owner is already asked",
                num(b.step_id)
            );
            let Ok(a) = self.ask_judge(step.as_ref(), MERGE_KIND, &question, &evidence, &about)?
            else {
                return Ok(());
            };
            self.audit_cost += a.cost;
            let lead = match &a.verdict {
                runjudge::Verdict::Decided { answer, why, .. } => {
                    let ids = numbers_in(answer);
                    leads.iter().find(|l| ids.contains(&l.id)).map(|l| {
                        (
                            l,
                            if why.is_empty() {
                                answer.clone()
                            } else {
                                why.clone()
                            },
                        )
                    })
                }
                _ => None,
            };
            match lead {
                Some((l, why)) => blockers::join(&self.db, &b, l, Some(&run_id), &why)?,
                None => blockers::mark_compared(&self.db, &b)?,
            }
        }
        Ok(())
    }

    /// One Inbox item per open blocker, none for a closed or superseded one (`blockers::sync`). What the Inbox could
    /// not take is a timeline line; the run goes on.
    pub(super) fn sync_blockers(&self) -> Res<()> {
        let inbox = blockers::EnvInbox(self.env);
        // Steps set aside on questions older than the judge's reading go back to open (their items go below).
        super::judgeread::reopen_set_aside(&self.db, self.plan_id)?;
        for p in blockers::sync(&self.db, &inbox, self.plan_id, Some(&self.cfg.run_id))? {
            self.line(None, "inbox_failed", &p, json!({}))?;
        }
        // One item per plan change waiting for the owner's confirm, none for a decided one.
        for p in change::sync(&self.db, &inbox, self.plan_id, Some(&self.cfg.run_id))? {
            self.line(None, "inbox_failed", &p, json!({}))?;
        }
        Ok(())
    }

    pub(super) fn write_view(&self) -> Res<()> {
        if !self.plan_file.is_empty() {
            super::view::write(
                &self.db,
                self.plan_id,
                &self.cfg.root.join(&self.plan_file),
                Some(&self.cfg.run_id),
            )?;
            // Slim runner step 4: the plan's notes folder follows every state change. It is the run's memory, not its
            // state, so a write that fails never stops the run.
            if let Err(e) =
                super::notes::write(&self.db, self.plan_id, &self.cfg.root, &self.plan_file)
            {
                eprintln!("plan notes not written: {e}");
            }
        }
        Ok(())
    }

    /// The plan's index learns what the step changed since it started in this run (its `step_started` snapshot) and,
    /// for a done step, the functions and types it added. A failure is a timeline line; the run goes on.
    fn index_step_end(&self, step: &Step) -> Res<()> {
        let snap = db::timeline_of_run(&self.db, &self.cfg.run_id)?
            .into_iter()
            .rev()
            .find(|e| e.step_id == Some(step.id) && e.event == "step_started")
            .and_then(|e| e.data["snapshot"].as_str().map(str::to_string));
        let touched = match snap.as_deref().map(|s| (s, self.changes_since(s))) {
            Some((s, Ok((changes, _)))) => changes
                .iter()
                .map(|c| super::index::Touched {
                    path: c.path.clone(),
                    kind: c.kind.clone(),
                    before: (c.kind != "added")
                        .then(|| crate::snapshots::file_at(s, &c.path).ok().flatten())
                        .flatten()
                        .map(|b| String::from_utf8_lossy(&b).to_string()),
                })
                .collect(),
            Some((_, Err(e))) => {
                self.line(Some(step.id), super::index::FAILED_EVENT, &e, json!({}))?;
                Vec::new()
            }
            None => Vec::new(),
        };
        if let Err(e) =
            super::index::step_ended(&self.db, self.plan_id, step.id, &self.cfg.root, &touched)
        {
            self.line(Some(step.id), super::index::FAILED_EVENT, &e, json!({}))?;
        }
        Ok(())
    }

    fn snapshot(&self) -> Result<String, String> {
        crate::snapshots::take(&self.cfg.root, &[]).map(|t| t.id)
    }

    /// The files changed since a snapshot (the plan's view left out), and the snapshot taken now.
    fn changes_since(&self, snap: &str) -> Result<(Vec<Changed>, String), String> {
        let plan_file = self.plan_file.replace('\\', "/");
        let c = crate::snapshots::changes(&self.cfg.root, snap, &[], false, &|p| p == plan_file)?;
        let mut out: Vec<Changed> = c.changes.iter().map(Changed::from).collect();
        // A step in a lane sees only its own files (D3): the other lanes' work is not its change.
        if let (Some(l), Some(sh)) = (&self.lane, &self.shared) {
            let own = sh.own(l.step);
            out.retain(|c| own.contains(&c.path));
        }
        Ok((out, c.after))
    }

    /// A step's attempts: turns until the runner's check passes or the step is blocked. A failure goes back to the same
    /// session while the work moves; the loop guard (`loopguard.rs`) brings fresh eyes when it stops moving, and the
    /// doctor when fresh eyes stop moving too (`call_doctor`). Handovers start new sessions as often as needed.
    fn work(&mut self, step: &Step, forward: &mut dyn FnMut(&AgentEvent)) -> Res<Worked> {
        self.work_from(step, None, forward)
    }

    /// The blocked step's chat works the step as its next attempt (`chat.rs`): the same loop, checks, loop guard,
    /// doctor and handover as the run's own attempts, starting in the chat's session from the owner's go-ahead. Only
    /// the runner's check makes it done.
    pub(super) fn chat_work(
        &mut self,
        step: &Step,
        start: ChatStart,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<Worked> {
        self.work_from(step, Some(start), forward)
    }

    /// One turn of the blocker's chat while it talks (`chat.rs`): the step's session setup with the runner's tools,
    /// under the step's gate and grants, in the agent's read-only mode (nothing is changed on the side). The session is
    /// closed after the turn; the chat's next turn takes it up again.
    pub(super) fn chat_talk(
        &mut self,
        step: &Step,
        session: Option<&str>,
        prompt: &str,
        mode: &str,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<crate::plan::turn::Turn> {
        let model = self.step_model(step).0;
        let (t, _) = self.one_turn(step, session, prompt, &model, false, mode, forward)?;
        if let Some(id) = t.session_id.as_deref().or(session) {
            self.env.agent_stop(id);
        }
        Ok(t)
    }

    /// What this runner's work has given so far (done, set aside, not verified, review findings).
    pub(super) fn report(&self) -> &RunReport {
        &self.report
    }

    fn work_from(
        &mut self,
        step: &Step,
        chat: Option<ChatStart>,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<Worked> {
        // The copy's addresses are found before the servers are listed, so the runner's own server for the copy is
        // not taken for one the step left running.
        self.find_copy_site(Some(step))?;
        let listening = self.env.servers_listening();
        let r = self.work_inner(step, chat, forward);
        if matches!(&r, Ok(w) if !matches!(w, Worked::Paused)) {
            self.index_step_end(step)?;
        }
        // A run that waits (for the owner, a reset or the provider) holds no agent: the step's session is closed when
        // the step ends, however it ends. Only a pause keeps it, for Resume.
        if !matches!(r, Ok(Worked::Paused))
            && let Some(id) = self.open_session.take()
        {
            self.env.agent_stop(&id);
        }
        if !matches!(r, Ok(Worked::Paused)) {
            self.stop_left_servers(step, &listening)?;
        }
        r
    }

    /// A copy-first run (F18, Zorin 2026-12-10): the url and page checks of the step (or the plan's own with `None`)
    /// that name the original project's site are moved to where the copy is served. Each address moved and each
    /// server started for the copy is one timeline line; the step's packet reads them (`handover::packet`). A run not
    /// on a copy moves nothing.
    fn find_copy_site(&mut self, step: Option<&Step>) -> Res<()> {
        let Some(real) = self.cfg.real_root.clone() else {
            return Ok(());
        };
        if real == self.cfg.root {
            return Ok(());
        }
        // Command checks that fetch the site (`curl http://127.0.0.1:4300/ | grep ...`) count too (F49, Zorin b4).
        let urls: Vec<String> = db::checks(&self.db, self.plan_id, step.map(|s| s.id))?
            .iter()
            .flat_map(|c| match c.kind.as_str() {
                "url" | "page" => c.spec["url"]
                    .as_str()
                    .map(str::to_string)
                    .into_iter()
                    .collect(),
                "command" | "tests" => copysite::urls_in(c.spec["command"].as_str().unwrap_or("")),
                _ => Vec::new(),
            })
            .collect();
        if urls.is_empty() {
            return Ok(());
        }
        let site = self
            .copy_site
            .get_or_insert_with(|| copysite::CopySite::new(&real, &self.cfg.root));
        let found = site.find(&urls, self.env);
        self.own_urls
            .set(site.moves().into_iter().map(|(_, to)| to).collect());
        for m in found {
            if let Some((port, dir)) = &m.served {
                self.line(
                    step.map(|s| s.id),
                    copysite::SERVER_STARTED_EVENT,
                    &format!(
                        "serving the copy's {} on port {port} for this run's url checks",
                        dir.display()
                    ),
                    json!({"port": port, "dir": dir}),
                )?;
            }
            self.line(
                step.map(|s| s.id),
                copysite::EVENT,
                &m.why,
                json!({"from": m.from, "to": m.to, "note": copysite::note(&m.from, &m.to)}),
            )?;
        }
        Ok(())
    }

    /// The runner's servers for a copy-first run's copy are stopped when the run ends, each with a timeline line.
    fn stop_copy_site(&mut self) -> Res<()> {
        let ports = self
            .copy_site
            .as_mut()
            .map(|c| c.stop())
            .unwrap_or_default();
        for port in ports {
            self.line(
                None,
                copysite::SERVER_STOPPED_EVENT,
                &format!("stopped the copy's server on port {port}: the run ended"),
                json!({"port": port}),
            )?;
        }
        Ok(())
    }

    /// Step 64: the test servers the step started and left running are stopped when it ends (a pause keeps them), so
    /// the next step and the owner find their ports free. Each stop is a timeline line.
    fn stop_left_servers(&self, step: &Step, before: &[crate::step_servers::Listener]) -> Res<()> {
        let now = self.env.servers_listening();
        for l in crate::step_servers::new_since(before, &now) {
            if self.env.stop_step_server(l.pid) {
                self.line(
                    Some(step.id),
                    SERVER_STOPPED_EVENT,
                    &format!(
                        "step {}: stopped the test server it left running on port {}",
                        step.number, l.port
                    ),
                    json!({"pid": l.pid, "port": l.port}),
                )?;
            }
        }
        Ok(())
    }

    fn work_inner(
        &mut self,
        step: &Step,
        chat: Option<ChatStart>,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<Worked> {
        let (mut model, moved) = self.step_model(step);
        db::step_set_status(&self.db, step.id, Status::Working)?;
        let return_point = match self.snapshot() {
            Ok(id) => id,
            Err(e) => {
                self.set_aside(
                    step,
                    &format!("could not take the step's return point: {e}"),
                )?;
                return Ok(Worked::SetAside);
            }
        };
        let from = if chat.is_some() { " in its chat" } else { "" };
        // Plan changes about this step from here on are read at the end of each turn (its safe point).
        let mut since = db::timeline(&self.db, self.plan_id, 0)?
            .last()
            .map_or(0, |e| e.id);
        self.line(
            Some(step.id),
            "step_started",
            &format!("step {} started{from} ({model})", step.number),
            json!({"snapshot": return_point, "model": model, "chat": chat.as_ref().map(|c| c.blocker_id)}),
        )?;
        // The plan names a Claude model that is no longer served: the step log says which one it uses instead.
        if let Some(why) = moved {
            self.line(
                Some(step.id),
                "model_switch",
                &why,
                json!({"from": step.model, "to": model}),
            )?;
        }
        let (mut session, mut prompt, mut carry, mut spent) = match chat {
            // The blocker's chat goes on in its own session: its first message is the go-ahead with the packet.
            Some(c) => (c.session, c.prompt, 0.0, c.spent),
            // The owner settled the judge's question this step waited on: its own session goes on with the owner's
            // final word (step 50).
            None if let Some((sid, instruction)) = self.settled_start(step, since)? => {
                (Some(sid), instruction, 0.0, 0.0f64)
            }
            // Paused, stopped, or ended by a restart or a wait: the step's own session goes on when its conversation
            // is still there (owner 2026-12-10).
            None if let Some((sid, instruction)) = self.own_session_start(step)? => {
                (Some(sid), instruction, 0.0, 0.0f64)
            }
            None => {
                // A step that has a handover (an earlier run's session wrote one) starts from it, as after a handover;
                // one whose earlier session is gone without one starts from the runner's record of it.
                let (start, carry) = match self.handover_start(step, &return_point)? {
                    (None, c) => (self.lost_session_start(step, &return_point)?, c),
                    got => got,
                };
                (
                    None,
                    start.unwrap_or_else(|| first_prompt(step, &self.plan_file)),
                    carry,
                    0.0f64,
                )
            }
        };
        let mut before_turn = return_point.clone();
        // Why the session is writing its handover (None: it is not) and whether it was sent back already (its turns
        // then do not ask again).
        let mut handing: Option<Handing> = None;
        let mut sent_back = false;
        // The loop guard (section 6): how far it has gone in this step, the approach the session named, and, for fresh
        // eyes, whether they were already told to name one and the refusals seen so far.
        let mut stage = Stage::First;
        let mut approach = String::new();
        let mut naming_asked = false;
        let mut refused_seen: Vec<String> = Vec::new();
        // The doctor: whether it was already told to write its diagnosis, the rejections seen so far, and the newest
        // diagnosis acted on.
        let mut diagnosis_asked = false;
        let mut rejected_seen: Vec<String> = Vec::new();
        let mut handled_diagnosis = 0i64;
        // Whether the session was told, after its last turn, that the step is checked only after step_ready.
        let mut ready_asked = false;
        // The session whose totals the last turn ended with, and those totals (what the next turn of it used is the
        // difference).
        let mut used: (String, db::TurnUse) = (String::new(), db::TurnUse::default());
        loop {
            // Paused or stopped between two turns of the step (it was going back for another round, or its session
            // just handed over and a new one would start from the handover): it ends here. dirova 2026-12-17: with
            // the check skipped for a step with no session open, every handover started a new session after a Pause.
            if self.stop_asked() {
                return self.stopped_in(step, forward);
            }
            if self.controls.pausing() {
                return self.paused_in(step, forward);
            }
            // Lanes plan step 5: the step was split and a piece is ready (its turn just ended so, or a Stop or a Pause
            // cut the pieces in an earlier run): the pieces run in sessions of their own, then this session goes on
            // with their reports.
            if super::pieces::due(&super::pieces::of_step(&self.db, step.id)?) {
                let back = match self.run_pieces(step, &model, forward)? {
                    Ok(back) => back,
                    Err(worked) => return Ok(worked),
                };
                prompt = if prompt.trim().is_empty() {
                    back
                } else {
                    format!("{prompt}\n\n{back}")
                };
            }
            let checks_before = self.checks_passing(step)?;
            let attempt = db::attempt_start(
                &self.db,
                step.id,
                &self.cfg.run_id,
                &model,
                session.as_deref().unwrap_or(""),
                &approach,
                checks_before,
            )?;
            // A Pause or a Stop after this turn asks its session for a note, unless the turn asked already (or the
            // session wrote one in it).
            self.note = NoteState {
                asked: false,
                mark: db::handover_newest(&self.db, step.id)?.map_or(0, |h| h.0),
                spent,
                attempt: attempt.id,
            };
            let lines_before = session
                .as_deref()
                .map_or(0, |id| self.env.session_lines(id).len());
            let mark = db::timeline(&self.db, self.plan_id, 0)?
                .last()
                .map_or(0, |e| e.id);
            // Blockers already open for the step (the one its chat is about) do not set it aside again: only one this
            // turn raises does.
            let open_before: HashSet<i64> = db::blockers_open(&self.db, self.plan_id)?
                .iter()
                .filter(|b| b.step_id == Some(step.id))
                .map(|b| b.id)
                .collect();
            let mode = self.cfg.mode.clone();
            let fresh = session.is_none();
            let (t, asked) = self.one_turn(
                step,
                session.as_deref(),
                &prompt,
                &model,
                handing.is_none(),
                &mode,
                forward,
            )?;
            // Step 67: the model the owner picked in the chat during the turn goes on from the step's next turn.
            if let Some(m) = self.owner_model.take() {
                model = m;
            }
            if t.session_id.is_some() {
                session = t.session_id.clone();
            }
            let sid = session.clone().unwrap_or_default();
            db::attempt_set_session(&self.db, attempt.id, &sid)?;
            // What the turn used, and for a fresh session its start-up size (lanes plan step 1).
            if let Some(e) = &t.last {
                let total = session_use(e);
                let base = if used.0 == sid {
                    used.1
                } else {
                    db::TurnUse::default()
                };
                let mut turn_use = use_since(&total, &base);
                if fresh && !sid.is_empty() {
                    turn_use.start_tokens =
                        crate::plan::guidance::start_size(&self.env.session_lines(&sid)) as i64;
                }
                used = (sid.clone(), total);
                db::attempt_set_usage(&self.db, attempt.id, &turn_use)?;
            }
            self.meter_note(Some(step.id), &sid, super::meter::STEP)?;
            let total = t.last.as_ref().map_or(spent, |e| e.cost_usd);
            let cost = (total - spent).max(0.0) + std::mem::take(&mut carry);
            spent = spent.max(total);
            self.note.spent = spent;

            self.open_session = session.clone();
            // A turn cut by Stop or Pause, or one that failed after either was asked (dirova 2026-12-17: its agent was
            // closed by hand after a Stop and the step was set aside as a failed session), ends the step as asked.
            let cut = matches!(t.outcome, TurnOutcome::Stopped | TurnOutcome::Error);
            if cut && self.stop_asked() {
                db::attempt_finish(&self.db, attempt.id, "stopped", checks_before, "", cost)?;
                return self.stopped_in(step, forward);
            }
            if cut && self.controls.pausing() {
                db::attempt_finish(&self.db, attempt.id, "paused", checks_before, "", cost)?;
                return self.paused_in(step, forward);
            }
            // A usage limit or a provider outage is no failure and no try: the run waits (saying so once), then the
            // same prompt goes again.
            let waits = if matches!(t.outcome, TurnOutcome::Error | TurnOutcome::Idle) {
                kept::detect(self.env, &self.cfg.setup, &sid, lines_before).or_else(|| {
                    (t.outcome == TurnOutcome::Error)
                        .then(|| kept::down_after_error(self.env, &self.cfg.setup, &t.note))
                        .flatten()
                })
            } else {
                None
            };
            if let Some(w) = waits {
                if let Some(worked) = self.wait_out(step, w, attempt.id, checks_before, cost)? {
                    return Ok(worked);
                }
                continue;
            } else if self.outage.is_on() {
                self.outage.over();
            }
            if t.outcome == TurnOutcome::Error {
                db::attempt_finish(&self.db, attempt.id, "error", checks_before, "", cost)?;
                let why = if t.note.is_empty() {
                    "the agent's session failed".to_string()
                } else {
                    format!("the agent's session failed: {}", t.note)
                };
                self.set_aside(step, &why)?;
                return Ok(Worked::SetAside);
            }

            // What the agent said through the runner tools during this turn.
            let events: Vec<db::Event> = db::timeline(&self.db, self.plan_id, mark)?
                .into_iter()
                .filter(|e| e.step_id == Some(step.id))
                .collect();
            let blocked = events.iter().any(|e| e.event == "step_blocked");
            let ready = events.iter().any(|e| e.event == "step_ready");
            // A blocker raised in this turn gets its one Inbox item now.
            if events
                .iter()
                .any(|e| e.event == "step_blocked" || e.event == "grant_requested")
            {
                self.merge_blockers()?;
                self.sync_blockers()?;
            }
            let open_blocker = db::blockers_open(&self.db, self.plan_id)?
                .into_iter()
                .find(|b| b.step_id == Some(step.id) && !open_before.contains(&b.id));
            // Paused in this turn: the step stops here (its session was asked for a handover, Resume goes on from
            // it). A step its agent called ready is checked first; a pause holds it before any next round.
            if !ready && self.controls.pausing() {
                db::attempt_finish(&self.db, attempt.id, "paused", checks_before, "", cost)?;
                return self.paused_in(step, forward);
            }
            // Stopped in this turn and its agent did as told (the turn ended, not cut off): no checks, no next round.
            if !ready && self.stop_asked() {
                db::attempt_finish(&self.db, attempt.id, "stopped", checks_before, "", cost)?;
                return self.stopped_in(step, forward);
            }
            if blocked || (!ready && open_blocker.is_some()) {
                db::attempt_finish(&self.db, attempt.id, "blocked", checks_before, "", cost)?;
                // Step 53 (found live on Zorin): the owner answered this turn's blocker while the turn was still
                // ending. The answer is in: the step stays open and the run takes it up again with it.
                let answered = open_blocker.is_none()
                    && db::step_get(&self.db, step.id)?.status == Status::Working
                    && db::blockers(&self.db, self.plan_id)?.iter().any(|b| {
                        b.step_id == Some(step.id)
                            && b.status == "resolved"
                            && !open_before.contains(&b.id)
                    });
                if answered {
                    db::step_set_status(&self.db, step.id, Status::Open)?;
                    self.line(
                        Some(step.id),
                        "step_goes_on",
                        &format!(
                            "step {}: your answer came while its turn was ending; the step goes on with it",
                            step.number
                        ),
                        json!({}),
                    )?;
                    return Ok(Worked::Held);
                }
                let why = match &open_blocker {
                    Some(b) => format!("blocked ({}): {}", b.kind, b.need),
                    None => "blocked".to_string(),
                };
                self.set_aside(step, &why)?;
                return Ok(Worked::SetAside);
            }
            // Step 49: the agent asked the plan's judge (and ended its turn to wait): the judge's answer goes into
            // the same session; only what the judge brings to the owner sets the step aside.
            if !ready && events.iter().any(|e| e.event == tools::JUDGE_ASKED_EVENT) {
                let (answered, judge_cost) = self.judge_answers(step, &events)?;
                let cost = cost + judge_cost;
                match answered {
                    asks::Answered::GoOn(p) => {
                        let passing = self.checks_passing(step)?;
                        db::attempt_finish(&self.db, attempt.id, "asked_judge", passing, "", cost)?;
                        prompt = p;
                        continue;
                    }
                    asks::Answered::Halted => {
                        let passing = self.checks_passing(step)?;
                        db::attempt_finish(&self.db, attempt.id, "asked_judge", passing, "", cost)?;
                        if self.controls.pausing() {
                            return self.paused_in(step, forward);
                        }
                        return self.stopped_in(step, forward);
                    }
                    asks::Answered::Owner(why) => {
                        db::attempt_finish(
                            &self.db,
                            attempt.id,
                            "blocked",
                            checks_before,
                            "",
                            cost,
                        )?;
                        self.set_aside(step, &why)?;
                        return Ok(Worked::SetAside);
                    }
                }
            }
            // The approach the session named (and the code accepted) is kept with this try and the ones after it.
            if let Some(a) = loopguard::named(&events) {
                approach = a;
                db::attempt_set_approach(&self.db, attempt.id, &approach)?;
            }
            // Lanes plan step 5: the turn split the step into pieces (or left some not run): they run before the step
            // goes on (at the top of the loop), and this session then hears their reports. Nothing is checked yet.
            if handing.is_none() && super::pieces::due(&super::pieces::of_step(&self.db, step.id)?)
            {
                let passing = self.checks_passing(step)?;
                db::attempt_finish(&self.db, attempt.id, PIECES_OUTCOME, passing, "", cost)?;
                (prompt, ready_asked) = (String::new(), false);
                continue;
            }

            let (turn_changes, after) = match self.changes_since(&before_turn) {
                Ok(c) => c,
                Err(e) => {
                    db::attempt_finish(&self.db, attempt.id, "error", checks_before, "", cost)?;
                    self.set_aside(step, &format!("could not read what the step changed: {e}"))?;
                    return Ok(Worked::SetAside);
                }
            };
            before_turn = after;

            // The end of a turn is the step's safe point: a plan change that touches it (asked while it worked) stops
            // it here. The session writes its handover (it was told already when the change was asked), the runner
            // checks it as any other, and the step waits for the change; the run goes on with every other step.
            if handing.is_none()
                && let Some(c) = change::touching(&self.db, self.plan_id, step.id, since)?
            {
                if matches!(c.status.as_str(), "proposed" | "applied") {
                    handing = Some(Handing::Change(c.id));
                    self.line(
                        Some(step.id),
                        "handover_asked",
                        &format!("step {}: plan change {} touches it; at this safe point its session writes its handover and stops", step.number, c.id),
                        json!({"session_id": sid, "change_id": c.id}),
                    )?;
                    if !events.iter().any(|e| e.event == "handover_written") {
                        let passing = self.checks_passing(step)?;
                        db::attempt_finish(&self.db, attempt.id, "held", passing, "", cost)?;
                        prompt = change::hold_message(step, &c);
                        continue;
                    }
                } else {
                    // Left as it was (or replaced by a change that does not touch it): the step goes on. A session
                    // that was told to stop and did goes on where it stopped; one that said it is ready is checked.
                    let was_told = change::told(&self.db, self.plan_id, step.id, since)?;
                    since = db::timeline(&self.db, self.plan_id, 0)?
                        .last()
                        .map_or(since, |e| e.id);
                    if was_told && !ready {
                        let passing = self.checks_passing(step)?;
                        db::attempt_finish(&self.db, attempt.id, "held", passing, "", cost)?;
                        self.line(
                            Some(step.id),
                            change::RESUMED_EVENT,
                            &format!("step {}: plan change {} was left as it was; it goes on in the same session", step.number, c.id),
                            json!({"change_id": c.id, "session_id": sid}),
                        )?;
                        prompt = change::go_on_message(step, &c);
                        continue;
                    }
                }
            }

            // The context grew too big and the step is not ready: the session writes its handover.
            if asked > 0 && !ready && handing.is_none() {
                handing = Some(Handing::Context(asked));
                self.line(
                    Some(step.id),
                    "handover_asked",
                    &format!("step {}: the context reached about {}k tokens; the session writes its handover", step.number, asked / 1000),
                    json!({"session_id": sid, "context": asked}),
                )?;
            }
            // Putting a context handover right, the session called the step ready instead: the runner checks it.
            if matches!(handing, Some(Handing::Context(_))) && ready {
                (handing, sent_back) = (None, false);
            }
            // A handover is no try and no failure. The runner checks it; a bad one goes back to this session with the
            // gap named, a good one ends the session and a new one starts from it (fresh eyes when the loop guard
            // asked for it).
            if let Some(h) = handing.clone() {
                let written = events.iter().any(|e| e.event == "handover_written");
                let (gap, review_cost) =
                    match db::handover_newest(&self.db, step.id)?.filter(|_| written) {
                        None => (
                            Some("no handover was written with handover_write".to_string()),
                            0.0,
                        ),
                        Some((id, _, body)) => {
                            let r = self.check_handover(step, id, body, &return_point)?;
                            ((!r.ok).then_some(r.gap), r.cost)
                        }
                    };
                let passing = self.checks_passing(step)?;
                db::attempt_finish(
                    &self.db,
                    attempt.id,
                    "handed_over",
                    passing,
                    "",
                    cost + review_cost,
                )?;
                // Sent back once only (owner 2026-12-17: each round re-reads the whole big context); a gap left after
                // that does not hold the step: the new session goes on and is told the gap.
                let moving = !sent_back;
                if let Some(g) = gap.as_ref().filter(|_| moving) {
                    self.line(
                        Some(step.id),
                        "handover_sent_back",
                        &format!("step {}: the handover is not right yet: {g}", step.number),
                        json!({"session_id": sid, "gap": g}),
                    )?;
                    prompt = handover::send_back(g);
                    sent_back = true;
                    continue;
                }
                if let Some(id) = session.take() {
                    self.env.agent_stop(&id);
                }
                self.open_session = None;
                let packet = handover::start(&self.db, step.id)?;
                match h {
                    Handing::Change(id) => {
                        // A change applied meanwhile may have dropped or split the step: only a step still marked at
                        // work goes back to open. The run works it again once the change is decided, from this handover.
                        if db::step_get(&self.db, step.id)?.status == Status::Working {
                            db::step_set_status(&self.db, step.id, Status::Open)?;
                        }
                        self.line(
                            Some(step.id),
                            change::HELD_EVENT,
                            &format!(
                                "step {}: stopped at a safe point for plan change {id}; its handover is kept and it goes on from it once the change is decided",
                                step.number
                            ),
                            json!({"change_id": id, "handover": true, "from_session": sid, "gap": gap}),
                        )?;
                        self.held.insert((step.id, id));
                        self.write_view()?;
                        return Ok(Worked::Held);
                    }
                    Handing::Context(at) => {
                        let why = format!("its context reached about {}k tokens", at / 1000);
                        self.line(
                            Some(step.id),
                            "handover_taken",
                            &format!(
                                "step {}: {why}; a new session goes on from its handover",
                                step.number
                            ),
                            json!({"from_session": sid, "gap": gap}),
                        )?;
                        prompt = if stage == Stage::Doctor
                            && doctor::diagnosis_due(&self.db, &self.cfg.run_id, step.id)?
                        {
                            // The doctor's session filled up before its diagnosis was taken: the new one is the doctor.
                            let why = format!(
                                "the doctor's last session handed over ({why}) before its diagnosis was taken"
                            );
                            self.doctor_prompt(step, &why, &return_point)?
                        } else {
                            handover::resume_prompt(
                                step,
                                &why,
                                &packet,
                                &self.plan_file,
                                gap.as_deref(),
                            )
                        };
                    }
                    Handing::FreshEyes(why) => {
                        stage = Stage::FreshEyes;
                        model = self.stuck_model();
                        self.line(
                            Some(step.id),
                            "handover_taken",
                            &format!(
                                "step {}: not moving; fresh eyes go on from its handover",
                                step.number
                            ),
                            json!({"from_session": sid, "gap": gap}),
                        )?;
                        self.line(
                            Some(step.id),
                            loopguard::FRESH_EYES_EVENT,
                            &format!(
                                "step {}: {why}; a new session ({model}) with the approaches already tried must name a different one",
                                step.number
                            ),
                            json!({"from_session": sid, "model": model, "why": why}),
                        )?;
                        prompt = loopguard::fresh_eyes_prompt(
                            &self.db,
                            step,
                            &why,
                            &packet,
                            &self.plan_file,
                            gap.as_deref(),
                        )?;
                        (approach, naming_asked) = (String::new(), false);
                        refused_seen.clear();
                    }
                }
                (handing, sent_back, spent) = (None, false, 0.0);
                continue;
            }

            // Fresh eyes name a different approach before they start: until the code accepts one, nothing is checked.
            // Told once to name it; after that a turn that brings no new approach is not moving.
            if stage == Stage::FreshEyes
                && loopguard::naming_due(&self.db, &self.cfg.run_id, step.id)?
            {
                let refused = loopguard::refusals(&events);
                let new_refusal = refused
                    .iter()
                    .any(|(a, _)| !refused_seen.iter().any(|s| loopguard::same_approach(a, s)));
                let passing = self.checks_passing(step)?;
                db::attempt_finish(&self.db, attempt.id, "no_approach", passing, "", cost)?;
                if naming_asked && !new_refusal {
                    let why = "fresh eyes named no approach the tried list does not already hold";
                    prompt = self.call_doctor(step, why, &return_point, &mut session)?;
                    (stage, model, spent) = (Stage::Doctor, self.stuck_model(), 0.0);
                    (approach, diagnosis_asked, handled_diagnosis) = (String::new(), false, 0);
                    rejected_seen.clear();
                    continue;
                }
                refused_seen.extend(refused.iter().map(|(a, _)| a.clone()));
                naming_asked = true;
                self.line(
                    Some(step.id),
                    "approach_asked",
                    &format!("step {}: fresh eyes have no accepted approach yet; nothing is checked until they name one", step.number),
                    json!({"session_id": sid, "refused": refused.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>()}),
                )?;
                prompt = loopguard::name_first(&refused);
                continue;
            }

            // The doctor writes its diagnosis with evidence before anything else: until one is taken, nothing is checked.
            // Told once; after that a turn that brings no new rejection (or no diagnosis at all) ends the step there:
            // the doctor found no diagnosis it could back with evidence.
            if stage == Stage::Doctor {
                if doctor::diagnosis_due(&self.db, &self.cfg.run_id, step.id)? {
                    let rejected = doctor::rejections(&events);
                    let new_rejection = rejected.iter().any(|r| !rejected_seen.contains(r));
                    let passing = self.checks_passing(step)?;
                    db::attempt_finish(&self.db, attempt.id, "no_diagnosis", passing, "", cost)?;
                    if diagnosis_asked && !new_rejection {
                        let last = rejected_seen
                            .last()
                            .map_or("none was written".to_string(), |r| {
                                format!("the last was rejected: {r}")
                            });
                        let why = format!(
                            "the doctor gave no diagnosis it could back with evidence ({last})"
                        );
                        self.line(
                            Some(step.id),
                            "doctor_ended",
                            &format!("step {}: {why}", step.number),
                            json!({"why": why}),
                        )?;
                        self.set_aside(step, &why)?;
                        return Ok(Worked::SetAside);
                    }
                    rejected_seen.extend(rejected.iter().cloned());
                    diagnosis_asked = true;
                    self.line(
                        Some(step.id),
                        "diagnosis_asked",
                        &format!("step {}: the doctor has no diagnosis taken yet; nothing is checked until it has one", step.number),
                        json!({"session_id": sid, "rejected": rejected}),
                    )?;
                    prompt = doctor::send_back(&rejected);
                    continue;
                }
                if let Some((id, d)) = doctor::newest(&self.db, &self.cfg.run_id, step.id)?
                    && id > handled_diagnosis
                {
                    handled_diagnosis = id;
                    if d.decision != "approach" {
                        let passing = self.checks_passing(step)?;
                        db::attempt_finish(&self.db, attempt.id, "diagnosed", passing, "", cost)?;
                        return self.doctor_decided(step, &d);
                    }
                    // (a) The doctor's approach: kept with this try and the ones after it, worked in the doctor's session.
                    approach = d.approach.clone();
                    db::attempt_set_approach(&self.db, attempt.id, &approach)?;
                    if !ready {
                        let passing = self.checks_passing(step)?;
                        db::attempt_finish(&self.db, attempt.id, "diagnosed", passing, "", cost)?;
                        prompt = doctor::go_on(&d);
                        continue;
                    }
                }
            }

            // A turn that ended without step_ready is not checked: its agent may be half-way (the Linux pass saw a
            // check run before the agent said the file was written). It is told once to go on; a second such turn in a
            // row is checked as before, so an agent that never calls step_ready cannot hold the run.
            if !ready && !ready_asked {
                ready_asked = true;
                let passing = self.checks_passing(step)?;
                db::attempt_finish(&self.db, attempt.id, "not_ready", passing, "", cost)?;
                self.line(
                    Some(step.id),
                    READY_ASKED_EVENT,
                    &format!(
                        "step {}: the turn ended without step_ready; nothing is checked yet, the session goes on",
                        step.number
                    ),
                    json!({"session_id": sid}),
                )?;
                prompt = ready_prompt(step);
                continue;
            }
            ready_asked = false;
            let last = t
                .last
                .as_ref()
                .and_then(|e| e.result.clone())
                .unwrap_or_default();
            let v = self.verify(step, &return_point, &last)?;
            let cost = cost + std::mem::take(&mut self.audit_cost);
            let checks_after = self.checks_passing(step)?;
            if v.ok {
                db::attempt_finish(&self.db, attempt.id, "done", checks_after, "", cost)?;
                // The owner's structured choice for this step always wins over the judge's verdict.
                match db::owner_step(&self.db, step.id)?.map(|o| o.mode) {
                    Some(db::OwnerMode::LeaveOpen) => {
                        let ready = self.ready_words(step, &v);
                        self.wait_for_owner(step, &ready)?;
                        return Ok(Worked::Waiting);
                    }
                    Some(db::OwnerMode::DoIt) => {}
                    // No structured choice (an older plan): the judge's verdict is the fallback.
                    _ => {
                        if let Some(line) = &v.left_open {
                            self.set_aside(step, line)?;
                            return Ok(Worked::SetAside);
                        }
                    }
                }
                self.mark_done(step, &v.evidence)?;
                return Ok(Worked::Done);
            }
            // Paused or stopped while the judge's verdict was awaited: no verdict came, so no failed try and nothing
            // for the loop guard; the step is checked again when the run goes on.
            if v.stage == Some(VERDICT_CUT) {
                let stop = self.stop_asked();
                let how = if stop { "stopped" } else { "paused" };
                db::attempt_finish(&self.db, attempt.id, how, checks_after, "", cost)?;
                return if stop {
                    self.stopped_in(step, forward)
                } else {
                    self.paused_in(step, forward)
                };
            }
            // The loop guard: progress (checks passing), the fingerprint, the earlier tries.
            let judged = loopguard::judge(
                &self.db,
                &self.cfg.run_id,
                step,
                &attempt,
                &v,
                &turn_changes,
                checks_after,
            )?;
            db::attempt_finish(
                &self.db,
                attempt.id,
                "not_yet",
                checks_after,
                &judged.fingerprint,
                cost,
            )?;
            // Stopped while the step was checked: it is not sent back, handed over or given to the doctor.
            if self.stop_asked() {
                return self.stopped_in(step, forward);
            }
            if self.controls.pausing() {
                return self.paused_in(step, forward);
            }
            if !judged.moving {
                if stage != Stage::First {
                    // Fresh eyes stopped moving too, or the doctor's last approach did: the doctor (again), in a new
                    // session, with every earlier diagnosis.
                    let why = if stage == Stage::Doctor {
                        format!("the doctor's approach stopped moving: {}", judged.why)
                    } else {
                        format!("fresh eyes also stopped moving: {}", judged.why)
                    };
                    prompt = self.call_doctor(step, &why, &return_point, &mut session)?;
                    (stage, model, spent) = (Stage::Doctor, self.stuck_model(), 0.0);
                    (approach, diagnosis_asked, handled_diagnosis) = (String::new(), false, 0);
                    rejected_seen.clear();
                    continue;
                }
                // Not moving: the session writes its handover, then fresh eyes take over.
                self.line(
                    Some(step.id),
                    "handover_asked",
                    &format!(
                        "step {}: not moving ({}); the session writes its handover for fresh eyes",
                        step.number, judged.why
                    ),
                    json!({"session_id": sid, "fresh_eyes": true}),
                )?;
                prompt = loopguard::handover_request(step, &judged.why);
                handing = Some(Handing::FreshEyes(judged.why));
                continue;
            }
            self.line(
                Some(step.id),
                "sent_back",
                &format!(
                    "step {}: {} failed, back to the same session ({})",
                    step.number,
                    v.stage.unwrap_or("a check"),
                    judged.why
                ),
                json!({"session_id": sid, "failures": v.failures}),
            )?;
            prompt = fix_prompt(step, &v);
        }
    }

    /// The loop guard found the step not moving after fresh eyes (or after the doctor's last approach): the doctor takes
    /// over (section 6). The stuck session is closed; the doctor works in a new session with the strongest model, and
    /// its first message (answered here) holds the timeline, every attempt, the failures, the diff and every earlier
    /// diagnosis.
    fn call_doctor(
        &mut self,
        step: &Step,
        why: &str,
        return_point: &str,
        session: &mut Option<String>,
    ) -> Res<String> {
        if let Some(id) = session.take() {
            self.env.agent_stop(&id);
        }
        self.open_session = None;
        let model = self.stuck_model();
        let earlier = doctor::diagnoses(&self.db, step)?.len();
        let seen = if earlier == 0 {
            "no earlier diagnosis".to_string()
        } else {
            "every earlier diagnosis".to_string()
        };
        self.line(
            Some(step.id),
            doctor::CALLED_EVENT,
            &format!(
                "step {}: {why}; the doctor ({model}) looks for the root cause, with {seen}",
                step.number
            ),
            json!({"why": why, "model": model, "earlier": earlier}),
        )?;
        self.doctor_prompt(step, why, return_point)
    }

    fn doctor_prompt(&mut self, step: &Step, why: &str, return_point: &str) -> Res<String> {
        let base = self.step_base(step, return_point)?;
        let changes = match self.changes_since(&base) {
            Ok((c, _)) => c,
            Err(_) => self
                .changes_since(return_point)
                .map(|(c, _)| c)
                .unwrap_or_default(),
        };
        let diff = doctor::Diff {
            lines: changes.iter().map(handover::diff_line).collect(),
            text: checks::hide(
                &changes
                    .iter()
                    .map(|c| c.diff.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                &self.cfg.vars,
            ),
        };
        let packet = handover::packet(&self.db, step.id)?;
        doctor::prompt(&self.db, step, why, &packet, &diff, &self.plan_file)
    }

    /// The doctor decided (b) to (e): a plan change that waits for the owner's confirm, a question only the owner can
    /// answer, or the step cannot be done in this plan. Each sets the step aside with the diagnosis; the run goes on.
    fn doctor_decided(&mut self, step: &Step, d: &doctor::Diagnosis) -> Res<Worked> {
        self.line(
            Some(step.id),
            "doctor_decided",
            &format!("step {}: {}", step.number, d.decided()),
            json!({"decision": d.decision, "hypothesis": d.hypothesis}),
        )?;
        let why = match d.decision.as_str() {
            "split" | "check_wrong" => {
                // The same path as a change asked in chat: the step waits for it, its card goes to the Inbox, and the
                // owner's confirm (by meaning, `change::say`) applies it and the step goes on.
                let c = doctor::propose(&self.db, &self.cfg.run_id, step, d)?;
                // A check fault the owner already said yes for all to is settled now, without asking him again.
                let model = handover::small_model(&self.cfg.setup, &self.cfg.model);
                let reader = blockers::Reader {
                    env: self.env,
                    setup: &self.cfg.setup,
                    model: &model,
                    judge: None,
                };
                if change::settle_same_fault(&self.db, &reader, &c, Some(&self.cfg.run_id))?
                    .is_some()
                {
                    self.write_view()?;
                    return Ok(Worked::Held);
                }
                change::hold(&self.db, None, &c, Some(&self.cfg.run_id))?;
                self.sync_blockers()?;
                format!(
                    "the doctor proposes a plan change (change {}), which waits for your confirm: {}. Its diagnosis: {}",
                    c.id,
                    c.card.replace('\n', " "),
                    d.summary()
                )
            }
            "owner" => {
                let b = doctor::ask_owner(&self.db, Some(&self.cfg.run_id), step, d)?;
                self.merge_blockers()?;
                self.sync_blockers()?;
                format!(
                    "needs you (blocker {}, stuck): {}. The doctor's diagnosis: {}",
                    b.id,
                    d.question,
                    d.summary()
                )
            }
            _ => format!(
                "cannot be done in this plan: {}. The doctor's diagnosis: {}",
                d.reasons,
                d.summary()
            ),
        };
        self.set_aside(step, &why)?;
        Ok(Worked::SetAside)
    }

    fn checks_passing(&self, step: &Step) -> Res<i64> {
        Ok(db::checks(&self.db, self.plan_id, Some(step.id))?
            .iter()
            .filter(|c| c.last_ok == Some(true))
            .count() as i64)
    }

    /// Where the step's diff counts from: the snapshot its first start took (an earlier run's work is part of it),
    /// else this start's.
    fn step_base(&self, step: &Step, return_point: &str) -> Res<String> {
        Ok(db::timeline(&self.db, self.plan_id, 0)?
            .iter()
            .find(|e| e.step_id == Some(step.id) && e.event == "step_started")
            .and_then(|e| e.data["snapshot"].as_str().map(str::to_string))
            .unwrap_or_else(|| return_point.to_string()))
    }

    /// The runner adds what it knows for certain to a handover (the check results now, the diff since the step
    /// started, the grants, the facts, the failed tries) and a small model compares the two. The record is kept with
    /// the handover, the check in the timeline.
    fn check_handover(
        &mut self,
        step: &Step,
        id: i64,
        mut body: Value,
        return_point: &str,
    ) -> Res<handover::Review> {
        let base = self.step_base(step, return_point)?;
        let changes = match self.changes_since(&base) {
            Ok((c, _)) => c,
            Err(_) => self
                .changes_since(return_point)
                .map(|(c, _)| c)
                .unwrap_or_default(),
        };
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let ran = checks::run_all(
            &self.db,
            self.plan_id,
            Some(step.id),
            Some(&self.cfg.run_id),
            &mut env,
        );
        drop(env);
        self.page = page;
        let (_, results) = ran?;
        let rec = handover::record(&self.db, step, &results, &changes)?;
        body["runner"] = rec.to_json();
        db::handover_set_body(&self.db, id, &body)?;
        let diff_text = checks::hide(
            &changes
                .iter()
                .map(|c| c.diff.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            &self.cfg.vars,
        );
        let brief = db::plan_get(&self.db, self.plan_id)?.brief;
        let model = if self.cfg.handover_model.is_empty() {
            handover::small_model(&self.cfg.setup, &self.cfg.model)
        } else {
            self.cfg.handover_model.clone()
        };
        let r = handover::review(
            self.env,
            &self.cfg.setup,
            &model,
            &brief,
            step,
            &body,
            &rec,
            &diff_text,
            &self.case_of(step),
        );
        let reason = match (r.ok, r.compared) {
            (true, true) => format!(
                "step {}: the handover matches the diff and the checks ({})",
                step.number, r.by
            ),
            (true, false) => format!(
                "step {}: the handover was taken without a model's comparison: {}",
                step.number, r.by
            ),
            (false, _) => format!(
                "step {}: the handover has a gap ({}): {}",
                step.number, r.by, r.gap
            ),
        };
        self.line(
            Some(step.id),
            "handover_checked",
            &reason,
            json!({"handover_id": id, "ok": r.ok, "compared": r.compared, "gap": r.gap, "by": r.by, "cost_usd": r.cost}),
        )?;
        Ok(r)
    }

    /// The step's latest try ended without a verdict (the owner paused or stopped the run, a master restart closed
    /// it, or the run stopped while it waited for the provider), or its checks failed and the owner's pause or stop
    /// ended the run before its next round (found live in step 62): what it was and its session, None for any other
    /// end.
    fn cut_try(&self, step: &Step) -> Res<Option<(&'static str, String)>> {
        let Some(last) = db::own_attempts(&self.db, step.id)?.into_iter().last() else {
            return Ok(None);
        };
        let why = match last.outcome.as_str() {
            "paused" => "was paused",
            "stopped" => "was stopped",
            "waited" => "stopped while it waited for the model provider",
            "not_yet" => match self.last_step_end(step)?.as_deref() {
                Some("step_paused") => "was paused after its checks failed",
                Some("step_stopped") => "was stopped after its checks failed",
                _ => return Ok(None),
            },
            // Lanes plan step 5: cut while the step's pieces ran in sessions of their own.
            PIECES_OUTCOME => match self.last_step_end(step)?.as_deref() {
                Some("step_paused") => "was paused while its pieces ran",
                Some("step_stopped") => "was stopped while its pieces ran",
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        Ok((!last.session_id.trim().is_empty()).then_some((why, last.session_id)))
    }

    /// How the step's work in an earlier run ended on the timeline: started, paused, stopped (None before any). This
    /// run's own lines (its step_started) are left out.
    fn last_step_end(&self, step: &Step) -> Res<Option<String>> {
        Ok(db::timeline(&self.db, step.plan_id, 0)?
            .into_iter()
            .rev()
            .find(|e| {
                e.step_id == Some(step.id)
                    && e.run_id.as_deref() != Some(self.cfg.run_id.as_str())
                    && matches!(
                        e.event.as_str(),
                        "step_started" | "step_paused" | "step_stopped"
                    )
            })
            .map(|e| e.event))
    }

    /// Resume after a cut try goes on in the step's own session when the agent still has its conversation: it keeps
    /// everything it knew, and is told only that the run goes on. A step stopped for a plan change goes on from its
    /// handover as before. Answers the session and its first message.
    fn own_session_start(&mut self, step: &Step) -> Res<Option<(String, String)>> {
        if change::resume_why(&self.db, step)?.is_some() {
            return Ok(None);
        }
        let Some((why, sid)) = self.cut_try(step)? else {
            return Ok(None);
        };
        if !self.env.session_resumable(&sid) {
            return Ok(None);
        }
        // Slim runner (dirova run 2026-12-16, B16): a session cut more than an hour ago has lost its prompt cache, and
        // going on in it loads its whole conversation again at the full price (five steps re-sent 60k-147k each after
        // a usage-limit wait). It goes on in a new session from its handover or the runner's record instead.
        let ended = db::own_attempts(&self.db, step.id)?
            .into_iter()
            .last()
            .and_then(|a| a.ended_at.or(Some(a.started_at)))
            .unwrap_or(0);
        // The attempt's times come from the database clock (seconds), so the age is measured on the same clock.
        if crate::store::now() - ended > COLD_SESSION_SECS {
            return Ok(None);
        }
        // dirova 2026-12-17: a session already past the handover limit would hand over at its first call anyway, after
        // its whole conversation was loaded again: it goes on in a new session from its handover or the record.
        // dirova 2026-12-17 (0.1.106): step 14 resumed just under the limit and handed over 85 s later, a wasted
        // session. From 80% of the limit it also goes on in a new session.
        let size = crate::plan::guidance::context_size(&self.env.session_lines(&sid));
        if self.cfg.handover_limit > 0 && size >= self.cfg.handover_limit / 5 * 4 {
            self.line(
                Some(step.id),
                FULL_SESSION_EVENT,
                &format!(
                    "step {}: its session is at about {}k tokens, near or past the handover limit ({}k); a new session goes on from its handover or the runner's record",
                    step.number,
                    size / 1000,
                    self.cfg.handover_limit / 1000
                ),
                json!({"session_id": sid, "context": size, "limit": self.cfg.handover_limit}),
            )?;
            return Ok(None);
        }
        self.line(
            Some(step.id),
            OWN_SESSION_EVENT,
            &format!(
                "step {}: its own session goes on from where the run {why}",
                step.number
            ),
            json!({"session_id": sid}),
        )?;
        // Its checks failed after its last turn: the session has not seen that yet, so it is told what failed.
        let failed = if why.ends_with("checks failed") {
            handover::record(&self.db, step, &[], &[])?.tried
        } else {
            Vec::new()
        };
        Ok(Some((
            sid,
            handover::own_session_prompt(step, why, &failed),
        )))
    }

    /// A cut try whose session cannot go on (its conversation is gone) and that left no handover: a new session
    /// starts from all the runner knows instead of from nothing: the packet, the diff since the step started, the
    /// failed tries, the checks' last results and the end of the earlier session's own words.
    fn lost_session_start(&mut self, step: &Step, return_point: &str) -> Res<Option<String>> {
        let Some((why, sid)) = self.cut_try(step)? else {
            return Ok(None);
        };
        let base = self.step_base(step, return_point)?;
        let changes = self
            .changes_since(&base)
            .map(|(c, _)| c)
            .unwrap_or_default();
        let rec = handover::record(&self.db, step, &[], &changes)?;
        let said: Vec<String> = self
            .env
            .session_lines(&sid)
            .iter()
            .filter_map(|l| crate::plan::env::assistant_text(l))
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let history: Vec<String> = said[said.len().saturating_sub(LOST_HISTORY)..]
            .iter()
            .map(|t| {
                let t = checks::hide(t, &self.cfg.vars);
                match t.char_indices().nth(LOST_HISTORY_CHARS) {
                    Some((i, _)) => format!("{}…", &t[..i]),
                    None => t,
                }
            })
            .collect();
        let packet = handover::start(&self.db, step.id)?;
        self.line(
            Some(step.id),
            LOST_SESSION_EVENT,
            &format!(
                "step {}: the run {why} and its session cannot go on; a new session takes over from the runner's record",
                step.number
            ),
            json!({"session_id": sid, "changed": rec.diff.len(), "history": history.len()}),
        )?;
        Ok(Some(handover::lost_session_prompt(
            step,
            &packet,
            &rec,
            &history,
            &self.plan_file,
        )))
    }

    /// A step that already has a handover (an earlier run's session wrote it) starts from it: a handover the runner has
    /// not checked yet is checked now (its session is closed, so a gap is told to the new session). Answers the first
    /// prompt, None when the step has no handover, and what the check cost.
    fn handover_start(&mut self, step: &Step, return_point: &str) -> Res<(Option<String>, f64)> {
        let Some((id, _, body)) = db::handover_newest(&self.db, step.id)? else {
            return Ok((None, 0.0));
        };
        let (mut gap, mut cost) = (None, 0.0);
        if body.get("runner").is_none_or(Value::is_null) {
            let r = self.check_handover(step, id, body, return_point)?;
            cost = r.cost;
            gap = (!r.ok).then_some(r.gap);
        }
        let packet = handover::start(&self.db, step.id)?;
        // A step that stopped for a plan change goes on with what came of the change.
        let why = change::resume_why(&self.db, step)?;
        let said = match &why {
            Some(w) => format!(
                "step {}: a new session goes on from its handover; {w}",
                step.number
            ),
            None => format!(
                "step {}: a new session goes on from the handover an earlier session wrote",
                step.number
            ),
        };
        self.line(
            Some(step.id),
            "handover_taken",
            &said,
            json!({"handover_id": id, "gap": gap, "plan_change": why.is_some()}),
        )?;
        let why = why.unwrap_or_else(|| "in an earlier run".into());
        Ok((
            Some(handover::resume_prompt(
                step,
                &why,
                &packet,
                &self.plan_file,
                gap.as_deref(),
            )),
            cost,
        ))
    }

    fn stopped_in(&mut self, step: &Step, forward: &mut dyn FnMut(&AgentEvent)) -> Res<Worked> {
        self.ask_note(step, "stopped", forward)?;
        db::step_set_status(&self.db, step.id, Status::Open)?;
        self.line(
            Some(step.id),
            "step_stopped",
            &format!("step {}: the owner stopped the run", step.number),
            json!({}),
        )?;
        Ok(Worked::Stopped)
    }

    /// Lanes plan step 5: runs the step's pieces that are ready, one at a time (needs first, then in number order), each
    /// in a fresh session of its own with the piece's model (its suggested one, else the step's) and its short brief
    /// (`pieces::brief`), not the step's packet. Each turn is an attempt of the step marked with the piece, so its cost
    /// and tokens count toward the step and the run's budget. Stop, Pause and the budget are checked before each piece;
    /// a piece cut by one stays unfinished and runs again when the run goes on. Answers the message the step's own
    /// session goes on with (every report, or the failed piece and why), or how the step ended.
    fn run_pieces(
        &mut self,
        step: &Step,
        step_model: &str,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<Result<String, Worked>> {
        use super::pieces as pc;
        // The step's own session is idle while its pieces run: a Stop or a Pause asks it for no note (the pieces' state
        // is the runner's record).
        self.note.asked = true;
        loop {
            let all = pc::of_step(&self.db, step.id)?;
            let Some(p) = pc::next(&all).cloned() else {
                return Ok(Ok(pc::reports_prompt(step, &all)));
            };
            if self.stop_asked() {
                return Ok(Err(self.stopped_in(step, forward)?));
            }
            if self.controls.pausing() {
                return Ok(Err(self.paused_in(step, forward)?));
            }
            if self.cfg.budget_usd > 0.0 {
                let spent = self.run_cost()?;
                if spent >= self.cfg.budget_usd {
                    let m = format!(
                        "The run reached its budget of ${:.2} (spent ${spent:.2}) before piece {} of step {}. Raise the budget and resume to go on.",
                        self.cfg.budget_usd, p.number, step.number
                    );
                    self.line(
                        Some(step.id),
                        "budget_reached",
                        &m,
                        json!({"budget_usd": self.cfg.budget_usd, "spent_usd": spent, "piece": p.number}),
                    )?;
                    self.report.budget_reached = Some(self.cfg.budget_usd);
                    self.tell_budget(step, &m)?;
                    db::step_set_status(&self.db, step.id, Status::Open)?;
                    self.line(
                        Some(step.id),
                        "step_stopped",
                        &format!(
                            "step {}: the run reached its budget between its pieces",
                            step.number
                        ),
                        json!({"budget": true}),
                    )?;
                    self.budget_stop = Some(m);
                    return Ok(Err(Worked::Stopped));
                }
            }
            let model = if p.model.trim().is_empty() {
                step_model.to_string()
            } else {
                p.model.trim().to_string()
            };
            let label = pc::label(&step.number, &p, all.len());
            let brief = pc::brief(&self.db, step, &p, &all)?;
            pc::set_state(&self.db, step.id, p.number, pc::RUNNING, &p.report)?;
            self.line(
                Some(step.id),
                pc::STARTED_EVENT,
                &format!("{label} ({model})"),
                json!({"piece": p.number, "model": model, "count": all.len(), "again": p.state == pc::RUNNING}),
            )?;
            let checks_before = self.checks_passing(step)?;
            let attempt = db::attempt_start_piece(
                &self.db,
                step.id,
                &self.cfg.run_id,
                &model,
                p.number,
                checks_before,
            )?;
            let mark = db::timeline(&self.db, self.plan_id, 0)?
                .last()
                .map_or(0, |e| e.id);
            let mode = self.cfg.mode.clone();
            self.piece = Some((p.clone(), all.len()));
            let r = self.one_turn(step, None, &brief, &model, false, &mode, forward);
            self.piece = None;
            let (t, _) = r?;
            let sid = t.session_id.clone().unwrap_or_default();
            db::attempt_set_session(&self.db, attempt.id, &sid)?;
            let cost = t.last.as_ref().map_or(0.0, |e| e.cost_usd).max(0.0)
                + std::mem::take(&mut self.audit_cost);
            if let Some(e) = &t.last {
                let mut turn_use = session_use(e);
                if !sid.is_empty() {
                    turn_use.start_tokens =
                        crate::plan::guidance::start_size(&self.env.session_lines(&sid)) as i64;
                }
                db::attempt_set_usage(&self.db, attempt.id, &turn_use)?;
            }
            self.meter_note(Some(step.id), &sid, super::meter::STEP)?;
            // A piece's session does its one piece: it is closed when its turn ends, whatever comes next.
            if !sid.is_empty() {
                self.env.agent_stop(&sid);
            }
            let passing = self.checks_passing(step)?;
            let reported = db::timeline(&self.db, self.plan_id, mark)?.iter().any(|e| {
                e.step_id == Some(step.id)
                    && e.event == pc::REPORTED_EVENT
                    && e.data["piece"].as_i64() == Some(p.number)
            });
            // Cut by a Stop or a Pause: the piece stays unfinished (what it reported is kept for its next session).
            let cut = self.stop_asked() || self.controls.pausing();
            if cut && t.outcome != TurnOutcome::Error {
                let how = if self.stop_asked() {
                    "stopped"
                } else {
                    "paused"
                };
                db::attempt_finish(&self.db, attempt.id, how, passing, "", cost)?;
                continue;
            }
            let now = pc::of_step(&self.db, step.id)?;
            let report = now
                .iter()
                .find(|x| x.number == p.number)
                .map(|x| x.report.clone())
                .unwrap_or_default();
            let failed = if t.outcome == TurnOutcome::Error {
                Some(if t.note.is_empty() {
                    "its session failed".to_string()
                } else {
                    format!("its session failed: {}", t.note)
                })
            } else if !reported {
                Some("its session ended without piece_done (no report)".to_string())
            } else {
                None
            };
            match failed {
                None => {
                    db::attempt_finish(&self.db, attempt.id, "piece_done", passing, "", cost)?;
                    pc::set_state(&self.db, step.id, p.number, pc::DONE, &report)?;
                    self.line(
                        Some(step.id),
                        pc::DONE_EVENT,
                        &format!("{label}: done"),
                        json!({"piece": p.number, "session_id": sid, "cost_usd": cost}),
                    )?;
                    let _ = super::index::rewrite(&self.db, self.plan_id);
                }
                Some(why) => {
                    db::attempt_finish(&self.db, attempt.id, "piece_failed", passing, "", cost)?;
                    pc::set_state(&self.db, step.id, p.number, pc::FAILED, &report)?;
                    self.line(
                        Some(step.id),
                        pc::FAILED_EVENT,
                        &format!("{label}: failed, {why}; back to the step's session"),
                        json!({"piece": p.number, "session_id": sid, "why": why, "cost_usd": cost}),
                    )?;
                    let _ = super::index::rewrite(&self.db, self.plan_id);
                    let after = pc::of_step(&self.db, step.id)?;
                    let failed = after
                        .iter()
                        .find(|x| x.number == p.number)
                        .cloned()
                        .unwrap_or(p);
                    return Ok(Ok(pc::failed_prompt(step, &failed, &why, &after)));
                }
            }
        }
    }

    fn paused_in(&mut self, step: &Step, forward: &mut dyn FnMut(&AgentEvent)) -> Res<Worked> {
        self.ask_note(step, "paused", forward)?;
        self.controls.clear_pause();
        db::step_set_status(&self.db, step.id, Status::Open)?;
        self.line(
            Some(step.id),
            "step_paused",
            &format!(
                "step {}: the owner paused the run; the session is kept",
                step.number
            ),
            json!({}),
        )?;
        Ok(Worked::Paused)
    }

    /// Every Pause and every first Stop asks the step's session for its handover note (owner 2026-12-10), so the next
    /// run goes on from it whatever happens to the session. A turn at work was asked in the turn (`turn.rs`); a session
    /// that was idle (the step was being checked, or waited for the judge) gets one short turn that only asks for it.
    /// Nothing is asked when there is no session open (none worked yet, or it was closed for a wait on the provider),
    /// after a second Stop (the owner wants it at once), or when the session wrote its note in its latest turn.
    fn ask_note(
        &mut self,
        step: &Step,
        how: &str,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<()> {
        let Some(sid) = self.open_session.clone() else {
            return Ok(());
        };
        if self.note.asked || self.controls.stop_asked() == Some(StopAsk::Now) {
            return Ok(());
        }
        let wrote = |me: &Self| -> Res<bool> {
            Ok(db::handovers(&me.db, step.id)?
                .iter()
                .any(|(id, s, _)| *id > me.note.mark && *s == sid))
        };
        if wrote(self)? {
            return Ok(());
        }
        self.note.asked = true;
        let ask = if how == "stopped" {
            handover::stop_request()
        } else {
            handover::pause_request()
        };
        let model = self.step_model(step).0;
        let mode = self.cfg.mode.clone();
        self.note_only = true;
        let r = self.one_turn(step, Some(&sid), &ask, &model, false, &mode, forward);
        self.note_only = false;
        let (t, _) = r?;
        let total = t.last.as_ref().map_or(self.note.spent, |e| e.cost_usd);
        let cost = (total - self.note.spent).max(0.0);
        self.note.spent = self.note.spent.max(total);
        if cost > 0.0 && self.note.attempt > 0 {
            db::attempt_add_cost(&self.db, self.note.attempt, cost)?;
        }
        let written = wrote(self)?;
        self.line(
            Some(step.id),
            NOTE_EVENT,
            &if written {
                format!(
                    "step {}: its session wrote its handover before the run {how}",
                    step.number
                )
            } else {
                format!(
                    "step {}: its session was asked for its handover before the run {how}, and wrote none",
                    step.number
                )
            },
            json!({"session_id": sid, "how": how, "written": written, "cost_usd": cost}),
        )?;
        Ok(())
    }

    /// The agent's own error end named something to wait for. The attempt is closed as a wait (its cost counts, it is no
    /// failed try), the session is closed while the run waits, the wait is said in the timeline, and the answer is None
    /// when the step is to be tried again, or how the step ended (the owner stopped or paused, or an outage that never
    /// goes away set it aside).
    fn wait_out(
        &mut self,
        step: &Step,
        w: Wait,
        attempt: i64,
        checks_before: i64,
        cost: f64,
    ) -> Res<Option<Worked>> {
        db::attempt_finish(&self.db, attempt, "waited", checks_before, "", cost)?;
        if let Some(id) = self.open_session.take() {
            self.env.agent_stop(&id);
        }
        let how = match w {
            Wait::Limit(at) => {
                self.line(
                    Some(step.id),
                    "limit_wait",
                    &format!("step {}: the agent hit its usage limit; the run waits for the reset and goes on by itself", step.number),
                    json!({"reset_at": at}),
                )?;
                let how = kept::wait_until(self.env, self.controls, at);
                if how == Waited::Back {
                    self.line(
                        Some(step.id),
                        "limit_over",
                        &format!(
                            "step {}: the usage limit has reset; the step is tried again",
                            step.number
                        ),
                        json!({}),
                    )?;
                }
                how
            }
            Wait::Down(down) => {
                let now = self.env.now_ms();
                let in_a_row = self.outage.met(step.id, now);
                if self.outage.too_long(now) {
                    self.outage.over();
                    let words = match &down {
                        crate::plan::health::Down::Provider(notice) => notice.clone(),
                        other => other.says(),
                    };
                    let why = format!(
                        "the model provider kept failing for {} hours ({words})",
                        crate::plan::health::GIVE_UP_AFTER.as_secs() / 3600
                    );
                    self.set_aside(step, &why)?;
                    return Ok(Some(Worked::SetAside));
                }
                if self.outage.say_once() {
                    self.line(
                        Some(step.id),
                        "outage_wait",
                        &kept::outage_said(&down),
                        json!({}),
                    )?;
                }
                let (how, minutes) =
                    kept::wait_healthy(self.env, self.controls, &self.cfg.setup, &down, in_a_row);
                let detail = format!("{}; waited {minutes} min", kept::outage_detail(&down));
                let verdict = if how == Waited::Back {
                    "waited, then went on"
                } else {
                    "waited, then stopped"
                };
                self.line(
                    Some(step.id),
                    "outage_waited",
                    &format!("{verdict}: {detail}"),
                    json!({"minutes": minutes}),
                )?;
                how
            }
        };
        Ok(match how {
            Waited::Back => None,
            Waited::Stopped => {
                db::step_set_status(&self.db, step.id, Status::Open)?;
                self.line(
                    Some(step.id),
                    "step_stopped",
                    &format!(
                        "step {}: the owner stopped the run while it waited",
                        step.number
                    ),
                    json!({}),
                )?;
                Some(Worked::Stopped)
            }
            Waited::Paused => Some(self.paused_in(step, &mut |_| {})?),
        })
    }

    /// One agent turn with the runner tools attached and the session under the v2 gate. With `ask_handover`, a context
    /// past the run's handover limit asks the agent for its handover; the answer's second part is the context size that
    /// did (0: none asked). `mode` is the session's permission mode (the run's; read-only for the blocker's chat
    /// while it talks).
    #[allow(clippy::too_many_arguments)]
    fn one_turn(
        &mut self,
        step: &Step,
        session: Option<&str>,
        prompt: &str,
        model: &str,
        ask_handover: bool,
        mode: &str,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<(crate::plan::turn::Turn, u64)> {
        let mut setup = self.cfg.setup.clone();
        let entry = match &self.piece {
            Some((p, _)) => tools::piece_entry(
                &self.cfg.exe,
                &self.cfg.root,
                &self.cfg.db_file,
                &self.cfg.run_id,
                step.id,
                p.number,
            ),
            None => tools::server_entry(
                &self.cfg.exe,
                &self.cfg.root,
                &self.cfg.db_file,
                &self.cfg.run_id,
                step.id,
                session.unwrap_or(crate::agent::SESSION_ARG),
            ),
        };
        setup.mcp_servers.retain(|(n, _)| n != tools::SERVER_NAME);
        setup
            .mcp_servers
            .push((tools::SERVER_NAME.to_string(), entry));
        let plan_path = self.cfg.root.join(&self.plan_file);
        let mut gate = grants::Gate::for_step(
            &self.db,
            self.plan_id,
            Some(step.id),
            &self.cfg.root,
            &plan_path,
        )?;
        // Auto: what needs no grant and is not on the never-list goes ahead (owner's rule, step 35); the outside
        // files it writes are kept with the run's return point.
        gate.auto = self.cfg.mode == "auto";
        gate.run_id = self.cfg.run_id.clone();
        gate.own_urls = self.own_urls.clone();
        // The gate's Judge: the run's small model reads a command the parser does not know (served below while the
        // turn runs; the judge itself only holds the channel).
        let (judge_tx, judge_rx) = std::sync::mpsc::channel::<judge::Ask>();
        let new_judge = |tx: &std::sync::mpsc::Sender<judge::Ask>| -> Option<Box<dyn grants::Judge + Send + Sync>> {
            Some(Box::new(judge::ModelJudge::new(tx.clone())))
        };
        let mut gated: Option<String> = None;
        let watch_db = self.db.clone();
        let title = match &self.piece {
            Some((p, count)) => super::pieces::label(&step.number, p, *count),
            None => format!("Step {}: {}", step.number, step.title),
        };
        // A lane's session writes under the per-file lock (lanes plan step 6): its first write to a file takes it.
        let lane_lock = self
            .lane
            .map(|l| (self.db.clone(), self.cfg.run_id.clone(), l.n, title.clone()));
        let lock_session = |id: &str| {
            if let Some((db, run, n, why)) = &lane_lock {
                grants::session_lock(id, db.clone(), run, *n, why);
            }
        };
        if let Some(id) = session {
            grants::gate_session(id, gate.clone(), new_judge(&judge_tx));
            grants::session_watch(id, self.db.clone());
            lock_session(id);
            gated = Some(id.to_string());
        }
        let (pause_ask, stop_ask) = if self.piece.is_some() {
            (
                super::pieces::PAUSE_ASK.to_string(),
                super::pieces::STOP_ASK.to_string(),
            )
        } else {
            (handover::pause_request(), handover::stop_request())
        };
        let mut watch = StepWatch {
            pause_ask: Some(pause_ask),
            stop_ask: Some(stop_ask),
            note_only: self.note_only,
            plan_view: true,
            ..StepWatch::default()
        };
        if ask_handover {
            watch.handover_limit = self.cfg.handover_limit;
            watch.handover_ask = Some(handover::request());
        }
        let reader = handover::small_model(&self.cfg.setup, model);
        let ask_setup = self.cfg.setup.clone();
        let root = self.cfg.root.clone();
        let env = self.env;
        let served = std::sync::atomic::AtomicBool::new(false);
        let readings = std::sync::Mutex::new(Vec::<judge::Reading>::new());
        // A lane's turn waits while another lane's checks run, and notes what the project looked like (D2).
        let lane_snap = self.lane_turn_begin();
        // What the lane's own calls wrote to, to tell its files from the other lanes' (D3).
        let mut said = String::new();
        let t = std::thread::scope(|s| {
            s.spawn(|| {
                judge::serve(judge_rx, &served, |command| {
                    let r = judge::read(env, &ask_setup, &reader, &root, command);
                    let ops = r.ops.clone();
                    readings.lock().unwrap_or_else(|e| e.into_inner()).push(r);
                    ops
                })
            });
            // The judge's server ends with the turn, even one that panics (else the scope waits for it forever).
            struct Served<'s>(&'s std::sync::atomic::AtomicBool);
            impl Drop for Served<'_> {
                fn drop(&mut self) {
                    self.0.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
            let _served = Served(&served);
            let mut outer = |e: &AgentEvent| {
                if lane_snap.is_some()
                    && let AgentEvent::Line { line } = e
                {
                    said.push_str(&lanerun::writing_calls(line));
                    if let Some((l, sh)) = self.lane.zip(self.shared.as_ref()) {
                        sh.heard(l.step, &lanerun::named_calls(line));
                    }
                }
                if let AgentEvent::Session { session } = e
                    && gated.is_none()
                {
                    grants::gate_session(&session.id, gate.clone(), new_judge(&judge_tx));
                    grants::session_watch(&session.id, watch_db.clone());
                    lock_session(&session.id);
                    gated = Some(session.id.clone());
                }
                forward(e);
            };
            turn(
                self.env,
                self.controls,
                &mut watch,
                &setup,
                session,
                prompt,
                model,
                mode,
                &title,
                &mut outer,
            )
        });
        self.lane_turn_end(step, gated.as_deref(), lane_snap, &said)?;
        for r in readings.into_inner().unwrap_or_else(|e| e.into_inner()) {
            self.audit_cost += r.cost;
            self.line(
                Some(step.id),
                "gate_read",
                &r.line(),
                json!({"command": r.command, "by": r.by, "readable": r.ops.is_some(), "cost": r.cost}),
            )?;
        }
        if let Some(id) = &gated {
            for (path, kept) in grants::session_take_outside(id) {
                let p = path.to_string_lossy().to_string();
                self.line(
                    Some(step.id),
                    "outside_changed",
                    &format!("allowed: writes {p} (outside the project), {kept}"),
                    json!({"path": p, "kept": kept}),
                )?;
            }
            for (grant, reminder) in grants::session_take_followed(id) {
                // The owner's remembered decision was followed: the timeline says so, with when it was given.
                self.line(
                    Some(step.id),
                    "decision_followed",
                    &format!("{reminder}, so it was followed"),
                    json!({"grant": grant}),
                )?;
            }
            for (what, d) in grants::session_take_refused(id) {
                // What was asked and why it was refused, for the retro (a refusal the grants allowed is a mistake).
                let refused = match &d {
                    grants::Decision::Need(_) => "need",
                    grants::Decision::Never(_) => "never",
                    grants::Decision::Wait(_) => "wait",
                    grants::Decision::Allow(_) => "allow",
                };
                let part = match &d {
                    grants::Decision::Need(n) => n.part.clone(),
                    _ => String::new(),
                };
                self.line(
                    Some(step.id),
                    "gate_refused",
                    &format!("{}: {}", short_command(&what), d.message()),
                    json!({"what": what, "refused": refused, "part": part}),
                )?;
            }
            grants::ungate_session(id);
        }
        if let Some(m) = watch.switched.take().filter(|m| m != model) {
            self.line(
                Some(step.id),
                OWNER_MODEL_EVENT,
                &format!(
                    "step {}: you picked {m}; its next turn works on it",
                    step.number
                ),
                json!({"from": model, "to": m}),
            )?;
            self.owner_model = Some(m);
        }
        self.note.asked |= watch.note_asked;
        // PLAN-JUDGE-CHAT step 2: owner words the judge passed to this step were taken by this turn: the agent's reply,
        // in short, follows the judge's "Told step N" line.
        if self.controls.told_waiting() == 0 {
            let reply = t
                .last
                .as_ref()
                .and_then(|e| e.result.clone())
                .unwrap_or_default();
            let run_id = self.cfg.run_id.clone();
            runjudge::told_reply(&self.db, self.plan_id, Some(&run_id), step, &reply)?;
        }
        self.chat_to_judge(step, &watch.messages)?;
        Ok((t, watch.handover))
    }

    /// Step 52a: the owner's words in the run chat during this turn (not a stop or pause) go to the plan's judge, which
    /// overturns its own answers they go against and passes on what the plan's other steps must follow. Step 52b: the
    /// words are in its log at once; the judge reads every word it has not read yet (earlier ones a stop or pause left
    /// unread too), and the run waits for it when it does not answer.
    fn chat_to_judge(
        &mut self,
        step: &Step,
        messages: &[crate::plan::ownermsg::Record],
    ) -> Res<()> {
        use crate::plan::ownermsg::Kind;
        let words: Vec<String> = messages
            .iter()
            .filter(|m| !matches!(m.kind, Kind::Stop | Kind::Pause))
            .map(|m| m.text.clone())
            .collect();
        let at_work = self.at_work(step);
        self.judge_reads_chat(step, &words, true, &at_work)
    }

    /// This runner's step at work, reached through its own controls (the turn's watch hands its agent the owner's
    /// words, so it already has them).
    fn at_work(&self, step: &Step) -> Vec<runjudge::AtWork<'a>> {
        vec![runjudge::AtWork {
            step: step.clone(),
            lane: self.lane.map(|l| l.n as usize),
            controls: self.controls,
        }]
    }

    /// Step 61: words the owner typed after the last step's turns (no turn came to take them) are not lost: the plan's
    /// judge reads them now, with the step done last in this run, so the plan's end and the next run follow.
    fn late_words(&mut self) -> Res<()> {
        let all = db::steps(&self.db, self.plan_id)?;
        let last = self
            .report
            .done
            .last()
            .and_then(|n| all.iter().find(|s| &s.number == n))
            .or_else(|| all.iter().find(|s| !finished(s)))
            .or(all.last())
            .cloned();
        if let Some(step) = last {
            self.words_waiting(&step, false)?;
        }
        Ok(())
    }

    /// Step 61: the owner's words waiting in the run's controls, typed after the step's last turn ended (during its
    /// checks, or while the judge decided). The judge reads them at once, as words from a turn; answers the words.
    /// `live`: the step is still at work (its verdict reads the words); else no step is at work any more.
    fn words_waiting(&mut self, step: &Step, live: bool) -> Res<Vec<String>> {
        let words = self.controls.take_all_said();
        if !words.is_empty() {
            let at_work = if live { self.at_work(step) } else { Vec::new() };
            self.judge_reads_chat(step, &words, live, &at_work)?;
        }
        Ok(words)
    }

    /// The owner's chat words go into the plan judge's log, and the judge reads every word it has not read yet.
    /// `had`: the agent of `step` already has the words; `at_work`: the steps at work the judge may pass words to
    /// (PLAN-JUDGE-CHAT step 2).
    fn judge_reads_chat(
        &mut self,
        step: &Step,
        words: &[String],
        had: bool,
        at_work: &[runjudge::AtWork],
    ) -> Res<()> {
        let run_id = self.cfg.run_id.clone();
        runjudge::chat_record(&self.judge(), Some(&run_id), step, words, had)?;
        let unread = runjudge::chat_unread(&self.db, self.plan_id)?;
        if unread.is_empty() {
            return Ok(());
        }
        let ask = runjudge::chat_ask(&self.db, self.plan_id, &unread, at_work)?;
        let a = match self.ask_judge(
            Some(step),
            "owner_chat",
            runjudge::CHAT_QUESTION,
            &ask.evidence,
            &ask.said,
        )? {
            Ok(a) => a,
            // Stopped or paused while it waited: the words stay unread in its log, read in the next run.
            Err(_) => return Ok(()),
        };
        let t = runjudge::chat_apply(&self.judge(), Some(&run_id), step, &ask, &a)?;
        self.audit_cost += t.cost;
        let told = runjudge::tell_steps(&self.judge(), Some(&run_id), step, &ask, &t, at_work)?;
        let mut l = format!(
            "step {}: the judge read your words in the run chat",
            step.number
        );
        if !told.is_empty() {
            l.push_str(&format!(
                "; it passed them on to step {}",
                told.join(", step ")
            ));
        }
        if !t.overturned.is_empty() {
            l.push_str(&format!(
                "; they overturn {} of its answers",
                t.overturned.len()
            ));
        }
        if !t.pass_on.is_empty() {
            l.push_str(&format!("; {}{}", change::SAVED_LEAD, t.pass_on));
        }
        if t.plan_change {
            l.push_str("; they are about the plan itself, so the plan agent reads them");
        }
        self.line(
            Some(step.id),
            runjudge::CHAT_READ_EVENT,
            &l,
            json!({"given": true, "overturned": t.overturned, "pass_on": t.pass_on, "plan_change": t.plan_change, "cost": t.cost}),
        )?;
        if t.plan_change {
            self.plan_chat(&ask.said)?;
        }
        Ok(())
    }

    /// The owner's run-chat words about the plan itself go to the plan's chat (`change::say`, docs/RUNNER-V2.md
    /// section 1): a change becomes its card, pausing only the steps it touches, and waits for the owner's confirm; a
    /// confirm applies it (a step it adds runs in this run), a decline leaves the plan as it is.
    fn plan_chat(&mut self, said: &str) -> Res<()> {
        let model = handover::small_model(&self.cfg.setup, &self.cfg.model);
        let inbox = blockers::EnvInbox(self.env);
        let run_id = self.cfg.run_id.clone();
        let chat = change::Chat {
            db: &self.db,
            inbox: &inbox,
            reader: blockers::Reader {
                env: self.env,
                setup: &self.cfg.setup,
                model: &model,
                judge: None,
            },
            controls: Some(self.controls),
            run_id: Some(&run_id),
            view: (!self.plan_file.is_empty()).then(|| self.cfg.root.join(&self.plan_file)),
        };
        if let Err(why) = change::say(&chat, self.plan_id, None, said) {
            self.line(
                None,
                change::ANSWER_EVENT,
                &format!("your words about the plan could not be read ({why}); say them again in the run chat"),
                json!({"error": why}),
            )?;
        }
        Ok(())
    }

    /// Stages a-g, stopping at the first that fails. `last` is the agent's last message (the claims audit reads it).
    pub fn verify(&mut self, step: &Step, return_point: &str, last: &str) -> Res<Verdict> {
        let mut v = Verdict::default();
        self.not_verified.clear();
        self.review_notes.clear();
        self.proved.clear();
        self.unproved.clear();
        // PLAN-SLIM step 6: the claims audit and the reviews are questions in one checker session, which reads a short
        // case first and the rest itself (step 44's whole case pasted into every question cost ~26k tokens each).
        self.case = super::case::short(&self.db, step).unwrap_or_default();
        self.checker = handover::CheckerState::default();
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        // With lanes, the step's checks wait until no other lane is in a turn (D2).
        let shared = self.shared.clone();
        let staged = match &shared {
            Some(sh) => sh.check(|| self.stages(step, return_point, &mut env, &mut v)),
            None => self.stages(step, return_point, &mut env, &mut v),
        };
        let r = staged.and_then(|passed| match passed {
            Some((results, changes)) => {
                // Step 48: the claims audit and the reviews are evidence; the plan's judge decides from them.
                let held = self.claims_stage(step, last, &results, &changes, &mut env, &mut v)?;
                // The step's own checks that gave no pass or fail (eyes, words only) are unproved like a claim
                // with no proof: asked for once, then the judge's (a dirova step was accepted on "not a pass or fail").
                self.unproved
                    .extend(
                        results
                            .iter()
                            .filter(|(_, o)| o.ok.is_none())
                            .map(|(c, _)| {
                                claims::no_result_line(&format!(
                                    "check {} ({})",
                                    c.id,
                                    view::check_words(c)
                                ))
                            }),
                    );
                let (stage, held) = if held.is_empty() {
                    self.review_stages(step, &changes, &mut env, &mut v)?
                } else {
                    (Some("claims"), held)
                };
                if held.is_empty()
                    && !self.unproved.is_empty()
                    && !claims::proof_asked(&self.db, &self.cfg.run_id, step.id)?
                {
                    return self.ask_proofs(step, &mut v);
                }
                self.step_verdict(step, stage, held, &mut v)
            }
            None => Ok(()),
        });
        drop(env);
        self.page = page;
        r?;
        v.ok = v.stage.is_none();
        let reason = if v.ok {
            format!("step {}: every stage passed", step.number)
        } else {
            format!(
                "step {}: {} failed",
                step.number,
                v.stage.unwrap_or("a check")
            )
        };
        self.line(
            Some(step.id),
            if v.ok { "verified" } else { "not_yet" },
            &reason,
            json!({"stage": v.stage, "failures": v.failures, "evidence": v.evidence, "gate_key": v.gate_key}),
        )?;
        Ok(v)
    }

    /// Stages a-d. When all pass, the step's check results and its changes, for stage e.
    #[allow(clippy::type_complexity)]
    fn stages(
        &mut self,
        step: &Step,
        return_point: &str,
        env: &mut Env<'_>,
        v: &mut Verdict,
    ) -> Res<Option<(Vec<(db::Check, checks::Outcome)>, Vec<Changed>)>> {
        let run_id = self.cfg.run_id.clone();
        let run_id = run_id.as_str();
        // a. The step's own checks.
        let (ok, results) =
            checks::run_all(&self.db, self.plan_id, Some(step.id), Some(run_id), env)?;
        for (c, o) in &results {
            if o.ok == Some(false) {
                v.failures.push(format!(
                    "{}:\n{}",
                    outcome_words(c, o),
                    checks::tail(&o.output, OUTPUT_IN_FAILURE)
                ));
            } else {
                v.evidence.push(outcome_words(c, o));
            }
        }
        // The step's own checks are the plan's measure of done: a failing one holds (a wrong check is a plan change,
        // which the doctor proposes and the judge reads).
        if !ok {
            v.stage = Some("checks");
            return Ok(None);
        }

        // From the step's first start (F48, Zorin b3 r71: a step stopped and resumed counted only what it did after
        // the resume, and its red proof said "no code changed"); in a fresh run that is this run's return point.
        let base = self.step_base(step, return_point)?;
        let (changes, before) = match self.changes_since(&base) {
            Ok((c, _)) => (c, base),
            Err(_) if base != return_point => match self.changes_since(return_point) {
                Ok((c, _)) => (c, return_point.to_string()),
                Err(e) => {
                    v.stage = Some("red_proof");
                    v.failures
                        .push(format!("could not read what the step changed: {e}"));
                    return Ok(None);
                }
            },
            Err(e) => {
                v.stage = Some("red_proof");
                v.failures
                    .push(format!("could not read what the step changed: {e}"));
                return Ok(None);
            }
        };

        // b. Red proof: the step's tests fail on the code from before it and pass now.
        let tests_required = results.iter().any(|(c, _)| c.kind == "tests");
        let command = results
            .iter()
            .find(|(c, _)| c.kind == "tests")
            .and_then(|(c, _)| c.spec["command"].as_str().map(str::to_string))
            .or_else(|| {
                baseline::probes(&self.db, self.plan_id, &self.cfg.root)
                    .ok()?
                    .into_iter()
                    .find(|p| p.kind == "tests")
                    .map(|p| p.command)
            })
            .unwrap_or_default();
        let proof = redproof::prove_step(
            &self.db,
            self.plan_id,
            run_id,
            step.id,
            env,
            &before,
            &changes,
            &command,
        )?;
        if !proof.passes(tests_required) {
            v.stage = Some("red_proof");
            v.failures.push(if proof.status == "no_tests" {
                "red proof: code changed but no test was added or changed, and this step's checks name tests; add \
                 a test that fails without the change"
                    .to_string()
            } else {
                format!("red proof ({}): {}", proof.status, proof.reason)
            });
            if self.gate_holds(step, "red_proof", &[proof.status.to_string()], false, v)? {
                return Ok(None);
            }
        } else {
            v.evidence
                .push(format!("red proof: {} ({})", proof.status, proof.reason));
        }

        // c. The secret scan (a secret fails at once), then the static checks.
        let secrets =
            static_scan::scan_step(&self.db, self.plan_id, run_id, step.id, &changes, env)?;
        if !secrets.is_empty() {
            v.stage = Some("secrets");
            for s in &secrets {
                v.failures.push(format!(
                    "secret in the diff: {}:{} ({}); take it out and use the project's secrets instead",
                    s.file, s.line, s.kind
                ));
            }
            // A real key beyond doubt fails at once; anything else the judge reads first, with the lines.
            if secrets.iter().any(gate::hard_secret) {
                v.gate_key = Some(gate::key("secrets", &gate::secret_items(&secrets)));
                return Ok(None);
            }
            let lines: Vec<String> = secrets
                .iter()
                .map(|s| {
                    let line = std::fs::read_to_string(self.cfg.root.join(&s.file))
                        .ok()
                        .and_then(|t| t.lines().nth(s.line.saturating_sub(1)).map(str::to_string))
                        .unwrap_or_default();
                    let line: String = line.trim().chars().take(240).collect();
                    checks::hide(
                        &format!("{}:{} reads: {line}", s.file, s.line),
                        &self.cfg.vars,
                    )
                })
                .collect();
            v.failures.extend(lines);
            if self.gate_holds(step, "secrets", &gate::secret_items(&secrets), true, v)? {
                return Ok(None);
            }
        } else {
            v.evidence.push("secret scan: nothing found".into());
        }
        let st = static_scan::check_static(&self.db, self.plan_id, run_id, step.id, env)?;
        if !st.ok {
            v.stage = Some("static");
            let items = baseline::failures(&st);
            v.failures
                .extend(items.iter().map(|f| format!("static check: {f}")));
            if self.gate_holds(step, "static", &items, true, v)? {
                return Ok(None);
            }
        } else {
            v.evidence.push(
                st.notes
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "static checks: nothing new".into()),
            );
        }

        // d. The whole project against the clean start.
        let whole = baseline::check_step(&self.db, self.plan_id, run_id, step.id, env)?;
        if !whole.ok {
            v.stage = Some("whole_project");
            let items = baseline::failures(&whole);
            v.failures.extend(items.iter().cloned());
            if self.gate_holds(step, "whole_project", &items, true, v)? {
                return Ok(None);
            }
        }
        let known = if whole.known.is_empty() {
            String::new()
        } else {
            format!(" ({} known from the clean start)", whole.known.len())
        };
        v.evidence
            .push(format!("whole project: nothing new broken{known}"));

        // d2. The done steps' own checks again: a step is not done when it broke what an earlier one finished.
        let probes = baseline::probes(&self.db, self.plan_id, &self.cfg.root).unwrap_or_default();
        let broken = earlier::rerun(&self.db, self.plan_id, run_id, Some(step), &probes, env)?;
        if !broken.is_empty() {
            v.stage = Some(earlier::STAGE);
            for b in &broken {
                self.line(
                    Some(step.id),
                    earlier::BROKEN_EVENT,
                    &format!("step {}: after it, {} fails", step.number, b.item()),
                    json!({"check_id": b.check.id, "of_step": b.number}),
                )?;
                v.failures.push(format!(
                    "{}\nThis step broke it: make it pass again without undoing this step's work (if the old check \
                     itself is now wrong, say so and why).",
                    b.failure(OUTPUT_IN_FAILURE)
                ));
            }
            let items: Vec<String> = broken.iter().map(earlier::Broken::item).collect();
            if self.gate_holds(step, earlier::STAGE, &items, true, v)? {
                return Ok(None);
            }
        } else {
            v.evidence
                .push("done steps' own checks: all still pass".into());
        }
        Ok(Some((results, changes)))
    }

    /// A gate failed (`v.stage`, its lines in `v.failures`): whether it holds the step. The plan's judge reads it first
    /// (`gate.rs`) when the gate is a scanner's (`every_time`) or the same failure came back after a send-back; a false
    /// alarm it names clears the gate (the failures become evidence, the reason a timeline line and a report note)
    /// and the stages go on. A real one holds with the judge's words; so does a question only the owner can answer
    /// (the loop guard, the doctor and one blocker follow as before). Stopped or paused while the judge was asked: the
    /// step is checked again when the run goes on (`VERDICT_CUT`).
    fn gate_holds(
        &mut self,
        step: &Step,
        stage: &'static str,
        items: &[String],
        every_time: bool,
        v: &mut Verdict,
    ) -> Res<bool> {
        let run_id = self.cfg.run_id.clone();
        let key = gate::key(stage, items);
        v.gate_key = Some(key.clone());
        let clear = |runner: &mut Self, v: &mut Verdict, why: &str| {
            let what = std::mem::take(&mut v.failures);
            v.stage = None;
            v.gate_key = None;
            v.evidence.push(format!(
                "{}: the judge ruled it a false alarm for this step ({why}); it failed on: {}",
                gate::name(stage),
                what.iter()
                    .map(|f| f.lines().next().unwrap_or("").trim())
                    .filter(|f| !f.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
            runner.review_notes.push(format!(
                "the judge cleared {} as a false alarm: {why}",
                gate::name(stage)
            ));
        };
        if let Some(why) = gate::cleared_before(&self.db, &run_id, step.id, &key)? {
            clear(self, v, &why);
            return Ok(false);
        }
        if !every_time && !gate::repeats(&self.db, &run_id, step.id, &key)? {
            return Ok(true);
        }
        let evidence = checks::hide(
            &format!(
                "{} failed step {}:\n{}",
                gate::name(stage),
                step.number,
                v.failures
                    .iter()
                    .map(|f| format!(
                        "- {}\n",
                        checks::tail(f.trim(), OUTPUT_IN_FAILURE).replace('\n', "\n    ")
                    ))
                    .collect::<String>()
            ),
            &self.cfg.vars,
        );
        let about = format!("{} failed step {}", gate::name(stage), step.number);
        let question = gate::question(&step.number, stage);
        let asked = match self.ask_judge(Some(step), gate::KIND, &question, &evidence, &about)? {
            Ok(a) => a,
            Err(_) => {
                v.stage = Some(VERDICT_CUT);
                v.failures.push(
                    "the run stopped while it waited for the plan's judge; the step is checked again when the run \
                     goes on"
                        .into(),
                );
                return Ok(true);
            }
        };
        self.audit_cost += asked.cost;
        let (cleared, why) = match &asked.verdict {
            runjudge::Verdict::Decided { answer, why, .. } => (
                true,
                if why.is_empty() {
                    answer.clone()
                } else {
                    why.clone()
                },
            ),
            runjudge::Verdict::Report { line } => (true, line.clone()),
            runjudge::Verdict::SendBack { what, rests_on } => {
                v.failures.push(format!(
                    "the judge read this and finds it real: {what} (rests on: {rests_on})"
                ));
                (false, what.clone())
            }
            runjudge::Verdict::AskOwner { problem, .. } => (false, problem.clone()),
            runjudge::Verdict::LeaveOpen { line } => (false, line.clone()),
        };
        self.line(
            Some(step.id),
            gate::RULED_EVENT,
            &format!(
                "step {}: the judge read {}: {}",
                step.number,
                gate::name(stage),
                if cleared {
                    format!("a false alarm, cleared ({why})")
                } else {
                    format!("it holds ({})", asked.verdict.line())
                }
            ),
            gate::ruled_data(stage, &key, cleared, asked.verdict.kind(), &why),
        )?;
        if cleared {
            clear(self, v, &why);
        }
        Ok(!cleared)
    }

    /// e. The claims audit (section 5e, 10b): the checker session lists the claims, the runner runs each proof itself.
    /// Answers the claims whose proof the runner ran and saw fail (hard evidence for the judge, `step_verdict`); a
    /// claim with no proof, one whose proof the runner cannot run and one only a person can judge are kept as not
    /// verified for the report.
    fn claims_stage(
        &mut self,
        step: &Step,
        last: &str,
        results: &[(db::Check, checks::Outcome)],
        changes: &[Changed],
        env: &mut Env<'_>,
        v: &mut Verdict,
    ) -> Res<Vec<String>> {
        let (summary, given) =
            claims::ready_of(&self.db, &self.cfg.run_id, step.id)?.unwrap_or_default();
        // PLAN-SLIM step 6: the claims are the first question of the step's checker session, on the checker's model;
        // a claims model the owner picked that differs from it asks in a session of its own.
        let checker_model = self.checker_model(step);
        let own = !self.cfg.claims_model.is_empty() && self.cfg.claims_model != checker_model;
        let model = if own {
            self.cfg.claims_model.clone()
        } else {
            checker_model
        };
        let diff_lines: Vec<String> = changes.iter().map(handover::diff_line).collect();
        let diff_text = checks::hide(
            &changes
                .iter()
                .map(|c| c.diff.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            &self.cfg.vars,
        );
        let last = checks::hide(last, &self.cfg.vars);
        let chk = handover::Checker::new(self.env, &self.cfg.setup, &model, &self.case);
        let listing = claims::list(&chk, step, &summary, &given, &last, &diff_lines, &diff_text);
        if !own {
            self.checker = chk.state();
        }
        self.audit_cost += listing.cost;
        // A proof command the parser does not know is read by the same small model (the verdict stays the gate's).
        let reader = judge::Direct::new(self.env, &self.cfg.setup, &model, &self.cfg.root);
        // What earlier rounds of this step judged: a claim keeps its first reading, and a proof the runner cannot run
        // is sent back once only.
        let earlier = claims::earlier(&self.db, &self.cfg.run_id, step.id)?;
        let mut listed = listing.claims.clone();
        claims::hold_readings(&mut listed, &earlier);
        let mut judged = claims::judge(
            &self.db,
            step,
            &self.cfg.root,
            results,
            env,
            &given,
            &listed,
            &diff_text,
            Some(&reader),
        )?;
        claims::said_once(&mut judged, &earlier);
        for r in reader.take() {
            self.audit_cost += r.cost;
            self.line(
                Some(step.id),
                "gate_read",
                &r.line(),
                json!({"command": r.command, "by": r.by, "readable": r.ops.is_some(), "cost": r.cost}),
            )?;
        }
        claims::record(
            &self.db,
            self.plan_id,
            &self.cfg.run_id,
            step,
            &listing,
            &judged,
        )?;
        let held: Vec<String> = judged
            .iter()
            .filter(|j| j.holds_the_step())
            .map(claims::Judged::line)
            .collect();
        if !held.is_empty() {
            return Ok(held);
        }
        if judged.is_empty() {
            v.evidence.push("claims: none made".into());
        }
        // Step 45: a claim with no proof, or one the runner cannot run, never holds the step; the report says it was
        // not verified and why.
        v.evidence.extend(claims::evidence(&judged));
        for j in &judged {
            // A test or check the step itself says fails is unproved, whatever its reading or proof: the step is
            // asked once to make it pass, then the judge reads it (never set aside as a setup fact).
            if claims::failure_claim(&j.claim) {
                let line = claims::failing_line(&j.claim);
                self.unproved.push(line.clone());
                self.not_verified.push(line);
            } else if j.found == claims::Found::Proved {
                self.proved.push(checks::hide(
                    &format!(
                        "claim \"{}\" (proof: {}) showed: {}",
                        j.claim,
                        j.proof,
                        checks::tail(j.detail.trim(), 800)
                    ),
                    &self.cfg.vars,
                ));
            } else {
                let line = format!("{} ({})", j.claim, j.not_verified_why());
                if j.found == claims::Found::NoProof {
                    self.unproved.push(line.clone());
                }
                self.not_verified.push(line);
            }
        }
        Ok(Vec::new())
    }

    /// Sends the step back once, asking only for runnable proofs of its unproved results (no judge question, no redo).
    fn ask_proofs(&mut self, step: &Step, v: &mut Verdict) -> Res<()> {
        v.stage = Some(PROOF_STAGE);
        v.failures.extend(claims::proof_request(&self.unproved));
        self.line(
            Some(step.id),
            claims::PROOF_ASKED_EVENT,
            &format!(
                "step {}: asked once for runnable proofs of {} unproved result{}",
                step.number,
                self.unproved.len(),
                if self.unproved.len() == 1 { "" } else { "s" }
            ),
            json!({"unproved": self.unproved}),
        )
    }

    /// The model of the step's checker session (claims, spec and quality): the review model the owner set, else the
    /// step's own model, else the run's.
    fn checker_model(&self, step: &Step) -> String {
        if !self.cfg.review_model.is_empty() {
            self.cfg.review_model.clone()
        } else {
            self.step_model(step).0
        }
    }

    /// The step's model as it runs: its written one (else the run's), kept while it is still served; when the Claude
    /// model table (knowledge release, then built-in) marks it retired, its family's current model, with the plain
    /// reason for the step log.
    fn step_model(&self, step: &Step) -> (String, Option<String>) {
        let written = if step.model.trim().is_empty() {
            self.cfg.model.clone()
        } else {
            step.model.clone()
        };
        if !written.starts_with("claude-") {
            return (written, None);
        }
        crate::claude_models::served_or_current(
            &written,
            &crate::claude_models::rows(&self.db),
            &crate::plan::prompts::claude_code_models(),
            &crate::claude_models::today(),
        )
    }

    /// The step's short case for its handover check (empty when it cannot be built: the check is still asked, without
    /// it). PLAN-SLIM step 7: short, the check reads the rest through the files it names and the read-only tools.
    fn case_of(&self, step: &Step) -> String {
        let step = db::step_get(&self.db, step.id).unwrap_or_else(|_| step.clone());
        super::case::short(&self.db, &step).unwrap_or_default()
    }

    /// f. The spec review, then g. the quality review (sections 5f, 5g, 10b; `review.rs`). Answers what would hold
    /// the step, with its stage, for the judge (`step_verdict`): a requirement not met whose gap a command the runner
    /// ran showed (f), a critical finding the runner reproduced (g). Everything else they find is kept for the report.
    fn review_stages(
        &mut self,
        step: &Step,
        changes: &[Changed],
        env: &mut Env<'_>,
        v: &mut Verdict,
    ) -> Res<(Option<&'static str>, Vec<String>)> {
        let summary = claims::ready_of(&self.db, &self.cfg.run_id, step.id)?
            .map(|(s, _)| s)
            .unwrap_or_default();
        let model = self.checker_model(step);
        let brief = db::plan_get(&self.db, self.plan_id)?.brief;
        let diff_text = checks::hide(
            &changes
                .iter()
                .map(|c| c.diff.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            &self.cfg.vars,
        );
        let mut work = review::Work::of(
            &checks::hide(&summary, &self.cfg.vars),
            changes,
            &diff_text,
            &v.evidence,
        );
        work.claims = self.proved.clone();
        // A re-review after a fix reads only the diff since the last review and its findings (step 11c).
        let now: Vec<(String, String)> = changes
            .iter()
            .map(|c| (c.path.clone(), c.diff.clone()))
            .collect();
        if let Some(memo) = self.last_review.get(&step.id).cloned() {
            let vars = self.cfg.vars.clone();
            work.narrow(changes, &memo, &|t| checks::hide(t, &vars));
        }
        work.owner = handover::owner_words(&self.db, step)?
            .iter()
            .map(|w| checks::hide(w, &self.cfg.vars))
            .collect();

        let chk = handover::Checker::new(self.env, &self.cfg.setup, &model, &self.case)
            .with_state(self.checker.clone());
        let spec = review::spec_review(&chk, &self.db, &self.cfg.root, &brief, step, env, &work)?;
        self.audit_cost += spec.cost;
        review::record_spec(&self.db, self.plan_id, &self.cfg.run_id, step, &spec)?;
        let held = spec.holds();
        let mut earlier = vec![spec.summary()];
        earlier.extend(held.iter().cloned());
        earlier.extend(spec.report());
        if !held.is_empty() {
            self.last_review.insert(
                step.id,
                review::Memo {
                    diffs: now,
                    earlier,
                },
            );
            self.review_notes = spec.report();
            return Ok((Some("spec"), held));
        }
        v.evidence.push(spec.evidence());
        self.unproved.extend(
            spec.gaps
                .iter()
                .map(|(claim, missing)| review::gap_line(claim, missing)),
        );
        let mut notes = spec.report();

        let quality =
            review::quality_review(&chk, &self.db, &self.cfg.root, &brief, step, env, &work)?;
        self.audit_cost += quality.cost;
        review::record_quality(&self.db, self.plan_id, &self.cfg.run_id, step, &quality)?;
        let held = quality.holds();
        notes.extend(quality.report());
        earlier.push(quality.summary());
        earlier.extend(held.iter().cloned());
        earlier.extend(quality.report());
        self.last_review.insert(
            step.id,
            review::Memo {
                diffs: now,
                earlier,
            },
        );
        self.review_notes = notes;
        if !held.is_empty() {
            return Ok((Some("quality"), held));
        }
        v.evidence.push(quality.evidence());
        Ok((None, Vec::new()))
    }

    /// The step's verdict comes from the plan's judge (step 48). The step's checks, red proof, secret scan, static
    /// checks and whole project held mechanically before this (facts); what the claims audit and the reviews found
    /// is evidence: what would hold the step (a proof the runner saw fail, a gap a command showed, a reproduced bug)
    /// and what is only for the report. Nothing found: the judge is only told (no question). The judge decides done
    /// (what would hold goes to the report as let pass), send back (naming what it rests on) or report; no answer
    /// from it, or a question only the owner can answer, leaves the mechanical rule: only hard evidence holds.
    ///
    /// Step 61: the owner's words typed since the step's last turn are read first, and words that come while the
    /// judge decides are read before the step is marked done (the judge is asked again with them); a word that
    /// changes the step sends it back with the words.
    fn step_verdict(
        &mut self,
        step: &Step,
        stage: Option<&'static str>,
        held: Vec<String>,
        v: &mut Verdict,
    ) -> Res<()> {
        let mut words = self.words_waiting(step, true)?;
        loop {
            let notes = self.review_notes.len();
            self.verdict_once(step, stage, held.clone(), &words, v)?;
            if v.stage.is_some() {
                return Ok(());
            }
            let more = self.words_waiting(step, true)?;
            if more.is_empty() {
                return Ok(());
            }
            self.review_notes.truncate(notes);
            words.extend(more);
        }
    }

    fn verdict_once(
        &mut self,
        step: &Step,
        stage: Option<&'static str>,
        held: Vec<String>,
        words: &[String],
        v: &mut Verdict,
    ) -> Res<()> {
        let run_id = self.cfg.run_id.clone();
        let unproved = self.unproved.clone();
        let soft: Vec<String> = self
            .not_verified
            .iter()
            .filter(|n| !unproved.contains(n))
            .map(|n| format!("not verified: {n}"))
            .chain(
                self.review_notes
                    .iter()
                    .filter(|n| !unproved.contains(n))
                    .cloned(),
            )
            .collect();
        if held.is_empty() && soft.is_empty() && unproved.is_empty() && words.is_empty() {
            runjudge::note(
                &self.db,
                self.plan_id,
                Some(&run_id),
                Some(step.id),
                "event",
                &format!(
                    "step {}: every check, proof and review passed; nothing was left to decide",
                    step.number
                ),
            )?;
            return Ok(());
        }
        let summary = claims::ready_of(&self.db, &run_id, step.id)?
            .map(|(s, _)| s)
            .unwrap_or_default();
        let list = |xs: &[String]| -> String {
            if xs.is_empty() {
                "(none)\n".into()
            } else {
                xs.iter()
                    .map(|x| format!("- {}\n", x.trim().replace('\n', "\n    ")))
                    .collect()
            }
        };
        let evidence = checks::hide(
            &format!(
                "The agent's step_ready summary:\n{}\n\nWhat passed (facts the runner ran):\n{}\nWhat would hold \
                 the step (a proof the runner saw fail, a gap a command showed, a bug the runner reproduced):\n{}\n\
                 Unproved (results the agent claimed that no proof showed working; the runner already asked the agent \
                 once for runnable proofs): check each in the project's code with your read-only tools; send the step \
                 back when the code shows it is not done, else let it pass with a line for the owner's report:\n{}\n\
                 Found, with nothing that fails (for the report unless you decide otherwise):\n{}",
                summary.trim(),
                list(&v.evidence),
                list(&held),
                list(&unproved),
                list(&soft)
            ),
            &self.cfg.vars,
        );
        let evidence = if words.is_empty() {
            evidence
        } else {
            format!(
                "{evidence}\n\nThe owner wrote in the run chat after the agent's last turn (their own word, final):\n{}",
                checks::hide(&list(words), &self.cfg.vars)
            )
        };
        let question = format!(
            "The step's agent says step {} is done. Its checks, red proof, secret scan, static checks and the whole \
             project passed (or you ruled them false alarms, in the evidence). Decide from the evidence whether the \
             step is done: \"decided\" (done), \"send_back\" \
             (what the agent must change, and the output, file and line or failed proof it rests on), or \"report\" \
             (done, with a line for the owner's report), or \"leave_open\" with a \"line\" when the owner said in the start \
             form or the run chat to leave this step open (the step's own work is kept, the step is not \
             marked done and waits for the owner). An opinion with nothing that fails never sends the step \
             back. When the agent answered an earlier send-back of yours with its reasons, keep it or withdraw it.{}",
            step.number,
            if words.is_empty() {
                ""
            } else {
                " The owner wrote in the run chat after the agent's last turn (in the evidence): when their words \
                 change this step or ask for more in it, send it back with what they ask; words about other steps \
                 do not hold this one."
            }
        );
        let asked = self.ask_judge(Some(step), "step_verdict", &question, &evidence, "")?;
        let mechanical = |v: &mut Verdict, held: &[String]| {
            if !held.is_empty() {
                v.stage = stage;
                v.failures.extend(held.iter().cloned());
            }
        };
        let a = match asked {
            Ok(a) => a,
            Err(_) => {
                // Stopped or paused while it waited for the judge: the step is not done; it is checked again when
                // the run goes on. No failed try: the caller ends the try as paused or stopped (stage `cut`).
                v.stage = Some(VERDICT_CUT);
                v.failures.push(
                    "the run stopped while it waited for the plan's judge; the step is checked again when the run \
                     goes on"
                        .into(),
                );
                return Ok(());
            }
        };
        self.audit_cost += a.cost;
        let let_pass = |why: &str, notes: &mut Vec<String>| {
            for h in &held {
                notes.push(format!(
                    "the judge let this pass: {} ({why})",
                    h.lines().next().unwrap_or("").trim()
                ));
            }
        };
        match &a.verdict {
            runjudge::Verdict::Decided { answer, why, .. } => {
                let why = if why.is_empty() { answer } else { why };
                let_pass(why, &mut self.review_notes);
            }
            runjudge::Verdict::Report { line } => {
                let_pass(line, &mut self.review_notes);
                self.review_notes.push(format!("the judge: {line}"));
            }
            runjudge::Verdict::LeaveOpen { line } => {
                let_pass(line, &mut self.review_notes);
                v.left_open = Some(line.clone());
            }
            runjudge::Verdict::SendBack { what, rests_on } => {
                v.stage = Some("judge");
                v.failures.push(format!(
                    "the judge sends it back: {what} (rests on: {rests_on})"
                ));
                for w in words {
                    v.failures
                        .push(format!("the owner wrote in the run chat: \"{w}\""));
                }
            }
            runjudge::Verdict::AskOwner { problem, .. } => {
                self.review_notes
                    .push(format!("the judge would ask you: {problem}"));
                mechanical(v, &held);
            }
        }
        self.line(
            Some(step.id),
            JUDGE_VERDICT_EVENT,
            &format!("step {}: {}", step.number, a.verdict.line()),
            json!({"given": true, "verdict": a.verdict.kind(), "by": a.by, "cost": a.cost, "held": held, "entry": a.entry}),
        )?;
        Ok(())
    }
}

#[path = "run_asks.rs"]
pub mod asks;

#[path = "lanerun.rs"]
pub(super) mod lanerun;

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "decide_tests.rs"]
mod decide_tests;

#[cfg(test)]
#[path = "resume_tests.rs"]
mod resume_tests;

#[cfg(test)]
#[path = "pieces_run_tests.rs"]
mod pieces_run_tests;

#[cfg(test)]
#[path = "lanes_run_tests.rs"]
mod lanes_run_tests;

/// The judge's question kind for two owner questions of different steps with one cause (`merge_blockers`).
pub const MERGE_KIND: &str = "same_cause";

/// The numbers in a judge's answer ("blocker 8", "8").
fn numbers_in(s: &str) -> Vec<i64> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// A refused command for the timeline: its first line, bounded (a heredoc body is not repeated).
fn short_command(what: &str) -> String {
    let first = what.lines().next().unwrap_or("").trim();
    let cut: String = first.chars().take(160).collect();
    if cut.len() < first.len() || what.trim().lines().count() > 1 {
        format!("{cut} ...")
    } else {
        cut
    }
}
