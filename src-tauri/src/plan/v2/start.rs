//! Runner v2 from a plan run start (PLAN-RUNNER-V2 step 29a). With the machine's `runner_v2` setting on, the master's
//! plan run start comes here instead of v1's `plan/run.rs`: the Markdown plan is imported once (a v2 plan already
//! there is taken as it is), the run goes through `run::run_plan` on the run's own thread, and the owner reaches it
//! through the same `Shared` handle v1 uses: Stop and Pause are its `Controls`, the step sessions' agent events go to
//! its forward path, and the run's status is a `PlanRun` kept and shown as v1's is (running while it works, then how
//! it ended), so the window's Run panel and the phone read it the same way.
//!
//! The end of a copy-first run never applies the copy by itself: the copy stays open and the owner picks in the end
//! report (`report::choose`: apply the copy, open a PR or keep it), told so in the Inbox.

use super::db::{self, Plan, Status};
use super::import;
use super::run::{self, RunConfig, RunReport};
use crate::agent::AgentEvent;
use crate::inbox::NewItem;
use crate::plan::env::RunEnv;
use crate::plan::housekeeping::archive_path;
use crate::plan::run::{RunSetup, Shared, status_word};
use crate::plan::runner::{PlanRun, RunStatus, RunStepStatus, StepRun};
use crate::plan::tasklist::parse_plan;
use crate::store::Db;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;

/// The timeline line said once, when a Markdown plan becomes a v2 plan.
pub const IMPORTED_EVENT: &str = "imported";

/// Where a v2 run works and what it gets besides the window's start.
#[derive(Clone, Debug, Default)]
pub struct Place {
    /// The project folder (or its copy in a copy-first run).
    pub root: PathBuf,
    /// The real project of a copy-first run (None: `root` is the real project).
    pub real_root: Option<PathBuf>,
    /// The database file the runner tools open (the same database as the run's).
    pub db_file: PathBuf,
    /// Jagnar's own program, which serves the runner tools (`--mcp-run`).
    pub exe: PathBuf,
    /// The copy a copy-first run works in.
    pub copy_id: Option<String>,
    /// The project's secrets, given to checks and never shown.
    pub vars: Vec<(String, String)>,
}

/// The v2 plan of `file`: imported from its Markdown text once, taken as it is from then on. Answers the plan and
/// whether it was imported now (said in its timeline).
pub fn plan_of(db: &Db, env: &dyn RunEnv, file: &str) -> Result<(Plan, bool), String> {
    let e = |x: rusqlite::Error| x.to_string();
    if let Some(p) = db::plan_find(db, env.project_id(), file).map_err(e)?
        && !db::steps(db, p.id).map_err(e)?.is_empty()
    {
        return Ok((p, false));
    }
    let text = env.read(file)?.text;
    let archive = env.read(&archive_path(file)).ok().map(|f| f.text);
    let (plan, new) =
        import::import_layout_once(db, env.project_id(), file, &text, archive.as_deref())
            .map_err(e)?;
    if !new {
        return Ok((plan, false));
    }
    let steps = db::steps(db, plan.id).map_err(e)?.len();
    db::timeline_add(
        db,
        plan.id,
        None,
        None,
        "runner",
        IMPORTED_EVENT,
        &format!("{file} laid out as a runner v2 plan ({steps} steps); the plan's judge reads what they mean next"),
        &json!({"file": file, "steps": steps}),
    )
    .map_err(e)?;
    Ok((plan, true))
}

/// The run's settings from the window's start and the place it works in.
pub fn config(setup: &RunSetup, place: &Place, run_id: &str, plan_text: &str) -> RunConfig {
    let model = setup
        .options
        .model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .or_else(|| Some(setup.default_model.clone()).filter(|m| !m.trim().is_empty()))
        .or_else(|| setup.models.first().map(|m| m.id.clone()))
        .unwrap_or_default();
    let mut cfg = RunConfig::new(&place.root, &place.db_file, &place.exe, run_id, &model);
    if !setup.options.mode.trim().is_empty() {
        cfg.mode = setup.options.mode.clone();
    }
    let mut turns = setup.turns.clone();
    turns.ruled = true;
    turns.plan_rules = crate::run_rules::plan_rules(plan_text);
    cfg.setup = turns;
    cfg.vars = place.vars.clone();
    cfg.pause = setup.options.pause;
    cfg.copy_id = place.copy_id.clone();
    cfg.real_root = place.real_root.clone();
    cfg.judge_model = super::runjudge::pick_model(
        setup.options.judge_model.as_deref(),
        &setup.models,
        &setup.default_model,
        &model,
    );
    cfg.final_model = setup.options.final_model.clone().unwrap_or_default();
    // OWNER 2026-12-17: reviews and helpers are picked on the run's start screen like the judge; reviews default to
    // Sonnet (the agent's least costly model on other agents), helpers too.
    cfg.review_model = super::runjudge::pick_review_model(
        setup.options.review_model.as_deref(),
        &setup.turns,
        &setup.models,
    );
    // OWNER 2026-12-17: the helpers (handover check, retro) default as the reviews do, Sonnet on Claude Code: the retro's
    // lessons go to every later session without a confirm, so they are written by a model that writes them well.
    cfg.handover_model = super::runjudge::pick_review_model(
        setup.options.helper_model.as_deref(),
        &setup.turns,
        &setup.models,
    );
    if let Some(limit) = setup.options.handover_limit {
        cfg.handover_limit = limit.max(0.0) as u64;
    }
    cfg.budget_usd = setup.options.budget_usd.max(0.0);
    cfg.lanes = setup.options.lanes.max(1);
    // The steps the owner chose in the window (F30): a range, or only the step at the start line.
    if setup.options.only_one {
        cfg.only_step = crate::plan::tasklist::parse_plan(plan_text)
            .steps
            .into_iter()
            .find(|s| s.line == setup.options.from_line)
            .and_then(|s| s.number)
            // A chosen step that is not found runs nothing, never the whole plan.
            .or(Some(String::new()));
    } else {
        cfg.ranges = crate::plan::runner::parse_ranges(setup.options.ranges.as_deref()).ranges;
        // No range: the run starts at the start line's step (as the first runner did); from the top, every step.
        if cfg.ranges.is_empty() && setup.options.from_line > 0 {
            let from = crate::plan::tasklist::parse_plan(plan_text)
                .steps
                .into_iter()
                .filter(|s| s.line >= setup.options.from_line)
                .find_map(|s| s.number)
                .and_then(|n| {
                    n.chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect::<String>()
                        .parse::<u64>()
                        .ok()
                });
            if let Some(n) = from.filter(|n| *n > 1) {
                cfg.ranges = vec![(n, u64::MAX)];
            }
        }
    }
    cfg
}

/// How a v2 run's end reads as a run status the window and the phone know.
pub fn status_of(report: &RunReport) -> RunStatus {
    match report.status.as_str() {
        "finished" => RunStatus::Done,
        "waiting" => RunStatus::NeedsYou,
        "stopped" => RunStatus::Stopped,
        "paused" => RunStatus::Paused,
        _ => RunStatus::Failed,
    }
}

fn step_status(s: Status) -> RunStepStatus {
    match s {
        Status::Open => RunStepStatus::Waiting,
        Status::Working => RunStepStatus::Running,
        Status::Done => RunStepStatus::Done,
        Status::SetAside => RunStepStatus::SetAside,
        Status::Dropped | Status::Skipped => RunStepStatus::Skipped,
        Status::Waiting => RunStepStatus::Held,
    }
}

/// The run's steps as the window lists them: every step not done when the run started, with its state now.
fn steps_now(db: &Db, plan_id: i64, ids: &[i64], lines: &HashMap<String, usize>) -> Vec<StepRun> {
    let all = db::steps(db, plan_id).unwrap_or_default();
    ids.iter()
        .filter_map(|id| all.iter().find(|s| s.id == *id))
        .map(|s| StepRun {
            line: lines.get(&s.number).copied().unwrap_or(0),
            number: Some(s.number.clone()),
            title: s.title.clone(),
            attempts: vec![],
            status: step_status(s.status),
            held: None,
            waits_for: None,
            answer: None,
            instruction: None,
            talk: None,
            retry_from: None,
            rerun_after: None,
            job_type: None,
            choice: None,
            replaced_by: None,
            replaces: None,
            changed: None,
            reason: None,
        })
        .collect()
}

fn save(env: &dyn RunEnv, sh: &Shared, run: &PlanRun) {
    if let Ok(data) = serde_json::to_string(run) {
        let _ = env.save_run(&run.id, &run.file, &status_word(run.status), &data);
    }
    sh.publish(run);
}

/// Runs the plan of `setup.file` with runner v2 on the handle `sh` (called on the run's own thread). Errors only
/// when it cannot start (no agent, the plan cannot be read or imported); a run that ends with an error is answered as
/// a failed run with the error as its message.
pub fn run_v2(
    db: &Db,
    env: &dyn RunEnv,
    sh: &Shared,
    setup: RunSetup,
    place: Place,
) -> Result<PlanRun, String> {
    if let Some(why) = env.agent_missing(&setup.provider) {
        return Err(why);
    }
    let file = setup.file.clone();
    let (plan, _) = plan_of(db, env, &file)?;
    let text = env.read(&file).map(|f| f.text).unwrap_or_default();
    let lines: HashMap<String, usize> = parse_plan(&text)
        .steps
        .into_iter()
        .filter_map(|s| Some((s.number?, s.line)))
        .collect();
    let ids: Vec<i64> = db::steps(db, plan.id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|s| {
            !s.archived && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
        })
        .map(|s| s.id)
        .collect();
    sh.begin();
    let run_id = uuid::Uuid::new_v4().to_string();
    let cfg = config(&setup, &place, &run_id, &text);
    let model = cfg.model.clone();
    let mut run = new_run(
        env,
        &setup,
        &place,
        run_id,
        steps_now(db, plan.id, &ids, &lines),
    );
    save(env, sh, &run);

    let out = {
        // Every agent event goes where v1's go; a new session means a step started: the list and the model at work
        // are shown again.
        let mut forward = |e: &AgentEvent| {
            sh.forward(e);
            if matches!(e, AgentEvent::Session { .. }) {
                run.steps = steps_now(db, plan.id, &ids, &lines);
                let at_work = db::steps(db, plan.id)
                    .ok()
                    .and_then(|all| all.into_iter().find(|s| s.status == Status::Working))
                    .map(|s| s.model)
                    .filter(|m| !m.is_empty());
                sh.set_current_model(at_work.as_deref().unwrap_or(&model));
                save(env, sh, &run);
            }
        };
        run::run_plan(db, plan.id, cfg, env, &sh.controls, &mut forward)
    };
    run.steps = steps_now(db, plan.id, &ids, &lines);
    match out {
        Ok(r) => {
            run.status = status_of(&r);
            run.message = r.message;
            run.budget_reached = r.budget_reached;
        }
        Err(e) => {
            run.status = RunStatus::Failed;
            run.message = format!("Runner v2 stopped with an error: {e}");
        }
    }
    run.ended_at = Some(env.now_ms() as f64);
    sh.set_current_model("");
    save(env, sh, &run);
    if let Some(id) = &place.copy_id {
        copy_left_open(env, &setup.project_name, id);
    }
    Ok(run)
}

/// A run's record as the window and the phone read it, at its start.
fn new_run(
    env: &dyn RunEnv,
    setup: &RunSetup,
    place: &Place,
    id: String,
    steps: Vec<StepRun>,
) -> PlanRun {
    let mut options = setup.options.clone();
    options.copy_id = place.copy_id.clone().or(options.copy_id);
    PlanRun {
        id,
        project_id: env.project_id().to_string(),
        file: setup.file.clone(),
        provider: setup.provider.clone(),
        options,
        steps,
        status: RunStatus::Running,
        message: String::new(),
        budget_reached: None,
        stopped_by: None,
        started_at: env.now_ms() as f64,
        ended_at: None,
        paused_session: None,
        decisions: None,
        notes: None,
        decider_calls: None,
        snapshot: None,
        finish: None,
        branch: None,
        commits: None,
        report: None,
        review: None,
        test_hint: None,
    }
}

/// What the owner asks of a blocker's chat (PLAN-RUNNER-V2 29c).
#[derive(Clone, Debug, PartialEq)]
pub enum ChatAsk {
    /// The owner's words, read by their meaning (`chat::say`): an answer, talk, or a go-ahead to work here.
    Say(String),
    /// "Do it here" given directly (`chat::do_here`); `screen`: with the screen hands, for an owner action's guided
    /// steps (the confirmed "on my screen" card).
    DoHere { words: String, screen: bool },
}

/// A blocker's chat on the project's run handle `sh` (called on the run's own thread, so Stop and Pause reach an
/// attempt and its agent events go where a run's go). Kept as a run of its own whose message is what the chat said;
/// the chat's lines are in the blocker's run's timeline.
pub fn chat_v2(
    db: &Db,
    env: &dyn RunEnv,
    sh: &Shared,
    setup: RunSetup,
    place: Place,
    blocker_id: i64,
    ask: ChatAsk,
) -> Result<PlanRun, String> {
    if let Some(why) = env.agent_missing(&setup.provider) {
        return Err(why);
    }
    let (b, step) = super::blockers::open_blocker(db, blocker_id)?;
    let text = env.read(&setup.file).map(|f| f.text).unwrap_or_default();
    let line = parse_plan(&text)
        .steps
        .into_iter()
        .find(|s| s.number.as_deref() == Some(step.number.as_str()))
        .map_or(0, |s| s.line);
    let lines: HashMap<String, usize> = HashMap::from([(step.number.clone(), line)]);
    sh.begin();
    // The chat works in the blocker's run (`chat::runner` takes its id); its record here is the chat's own.
    let cfg = config(
        &setup,
        &place,
        b.run_id.as_deref().unwrap_or_default(),
        &text,
    );
    sh.set_current_model(&cfg.model);
    let mut run = new_run(
        env,
        &setup,
        &place,
        uuid::Uuid::new_v4().to_string(),
        steps_now(db, b.plan_id, &[step.id], &lines),
    );
    save(env, sh, &run);
    let out = {
        let mut forward = |e: &AgentEvent| sh.forward(e);
        match ask {
            ChatAsk::Say(words) => {
                super::chat::say(db, cfg, env, &sh.controls, blocker_id, &words, &mut forward)
                    .map(|s| s.words())
            }
            ChatAsk::DoHere { words, screen } => super::chat::do_here(
                db,
                cfg,
                env,
                &sh.controls,
                blocker_id,
                &words,
                screen,
                &mut forward,
            )
            .map(|a| a.message),
        }
    };
    run.steps = steps_now(db, b.plan_id, &[step.id], &lines);
    match out {
        Ok(said) => {
            let done = run.steps.iter().all(|s| s.status == RunStepStatus::Done);
            run.status = if done {
                RunStatus::Done
            } else {
                RunStatus::NeedsYou
            };
            run.message = said;
        }
        Err(e) => {
            run.status = RunStatus::Failed;
            run.message = format!("The step's chat stopped with an error: {e}");
        }
    }
    run.ended_at = Some(env.now_ms() as f64);
    sh.set_current_model("");
    save(env, sh, &run);
    Ok(run)
}

/// A copy-first run ended: its copy is not applied by itself. When the copy is still open the Inbox says where the
/// work is and that the run's end report offers the choice.
fn copy_left_open(env: &dyn RunEnv, project_name: &str, copy_id: &str) {
    let Some(st) = crate::copy_first::load(copy_id)
        .filter(|c| matches!(c.status.as_str(), "working" | "kept"))
    else {
        return;
    };
    let name = if project_name.is_empty() {
        env.project_id()
    } else {
        project_name
    };
    let _ = env.inbox_add(&NewItem {
        kind_of: "info".into(),
        kind: "run".into(),
        title: format!("{name}: the work is on the copy"),
        text: format!(
            "The run worked on a copy at {} and its work is not applied by itself. Open the run's end report to apply the \
             copy, open a PR or keep it for later.",
            st.copy
        ),
        key: Some(format!("copy:{copy_id}")),
        open: Some(json!({"label": "Open the plan", "view": "plan", "projectId": env.project_id()})),
        form: None,
        source: None,
    });
}

#[cfg(test)]
#[path = "start_tests.rs"]
pub(crate) mod tests;
