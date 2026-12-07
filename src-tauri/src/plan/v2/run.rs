//! The v2 run loop (docs/RUNNER-V2.md sections 5 and 10; PLAN-RUNNER-V2 step 13). Steps and sub-steps run in plan
//! order with their Needs; each attempt is one agent turn through `turn.rs` with the runner's tools attached
//! (`tools.rs`) and the session under the v2 gate (`grants.rs`). The agent cannot mark a step done: when its turn
//! ends the runner checks the step itself, stage by stage, and stops at the first that fails:
//!
//! a. the step's own checks, b. red proof, c. the secret scan and static checks, d. the whole project against the
//! clean start.
//!
//! A failure goes back to the same session, naming exactly what failed. A blocked step is set aside and the run goes
//! on with everything else. Every move is a line in the run's timeline. Runner v2 is behind the `runner_v2` setting
//! (off by default); v1 (`plan/run.rs`) stays the default path until the switch-over.

use super::checks::{self, Env, Outcome, PageReader};
use super::db::{self, Check, Res, Status, Step};
use super::redproof::Changed;
use super::view::check_words;
use super::{baseline, grants, redproof, static_scan, tools};
use crate::agent::AgentEvent;
use crate::plan::env::RunEnv;
use crate::plan::turn::{turn, Controls, StepWatch, TurnOutcome, TurnSetup};
use crate::store::Db;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The setting that sends plan runs to runner v2 (off by default; v1 stays the default path).
pub const SETTING: &str = "runner_v2";

/// Whether the machine's settings send plan runs to runner v2. Off unless set to true.
pub fn on(settings: &Map<String, Value>) -> bool {
    settings.get(SETTING).and_then(Value::as_bool).unwrap_or(false)
}

/// How a v2 run works: where, with which agent setup, and the session's server.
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
            setup: TurnSetup { provider: "claude-code".into(), ruled: true, ..Default::default() },
        }
    }
}

/// How a run ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunReport {
    /// `finished` (every step done), `waiting` (steps set aside or waiting for their Needs) or `stopped`.
    pub status: String,
    /// Step numbers in the order they were done.
    pub done: Vec<String>,
    /// Steps set aside in this run: number and why.
    pub set_aside: Vec<(String, String)>,
    /// Steps still waiting for a step they need at the end: number and why.
    pub waiting: Vec<(String, String)>,
}

/// What the runner's check of a step found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub ok: bool,
    /// The stage that failed: `checks`, `red_proof`, `secrets`, `static` or `whole_project`.
    pub stage: Option<&'static str>,
    /// Exactly what failed, one line each (sent back to the session).
    pub failures: Vec<String>,
    /// What passed, one line each (the step's Done note).
    pub evidence: Vec<String>,
}

enum Worked {
    Done,
    SetAside,
    Stopped,
}

const OUTPUT_IN_FAILURE: usize = 1500;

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
         step_ready, giving each claim and its proof; the runner then checks the step itself. If something only the \
         owner can give stops you, call step_blocked with what you tried.{file}",
        step.number,
        step.title,
        tools::SERVER_NAME
    )
}

fn fix_prompt(step: &Step, v: &Verdict) -> String {
    format!(
        "The runner checked step {} and it is not done yet ({} failed). What failed:\n{}\n\nFix exactly this, then \
         call step_ready again.",
        step.number,
        v.stage.unwrap_or("a check"),
        v.failures.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n")
    )
}

fn finished(s: &Step) -> bool {
    s.archived || s.status == Status::Done
}

/// Why a step cannot run yet (a step it needs is not done), or None.
fn unmet(step: &Step, all: &[Step]) -> Option<String> {
    for n in &step.needs {
        match all.iter().find(|s| s.number == *n) {
            None => return Some(format!("needs step {n}, which is not in this plan")),
            Some(s) if !finished(s) => return Some(format!("needs step {n}, which is not done yet")),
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
    for s in all.iter().filter(|s| s.parent_id.is_none_or(|p| !all.iter().any(|x| x.id == p))) {
        push(s, all, &mut out);
    }
    out
}

fn outcome_words(c: &Check, o: &Outcome) -> String {
    let count = o.count.map(|(ran, failed)| format!(", {ran} tests ran, {failed} failed")).unwrap_or_default();
    let verdict = match o.ok {
        Some(true) => "passed",
        Some(false) => "failed",
        None => "not a pass or fail",
    };
    format!("check {} ({}) {verdict}{count}", c.id, check_words(c))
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
    plan_file: String,
    skipped: HashSet<i64>,
    report: RunReport,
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
    pub fn new(db: &Db, plan_id: i64, cfg: RunConfig, env: &'a dyn RunEnv, controls: &'a Controls) -> Res<Runner<'a>> {
        let plan = db::plan_get(db, plan_id)?;
        Ok(Runner {
            db: db.clone(),
            plan_id,
            cfg,
            env,
            controls,
            page: None,
            plan_file: plan.file,
            skipped: HashSet::new(),
            report: RunReport::default(),
        })
    }

    fn line(&self, step_id: Option<i64>, event: &str, reason: &str, data: Value) -> Res<()> {
        db::timeline_add(&self.db, self.plan_id, Some(&self.cfg.run_id), step_id, "runner", event, reason, &data)?;
        Ok(())
    }

    fn stop_asked(&self) -> bool {
        self.controls.stop_asked().is_some()
    }

    fn check_env<'e>(&mut self) -> (Env<'e>, Option<Box<dyn PageReader + Send>>) {
        let mut e = Env::new(&self.cfg.root);
        e.vars = self.cfg.vars.clone();
        e.timeout = self.cfg.timeout;
        (e, self.page.take())
    }

    /// The whole run.
    pub fn run(mut self, forward: &mut dyn FnMut(&AgentEvent)) -> Res<RunReport> {
        db::run_start(&self.db, self.plan_id, &self.cfg.run_id)?;
        db::plan_set_status(&self.db, self.plan_id, "running")?;
        self.line(None, "run_started", "runner v2", json!({"root": self.cfg.root}))?;
        let (env, page) = self.check_env();
        baseline::clean_start(&self.db, self.plan_id, &self.cfg.run_id, &env)?;
        self.page = page;

        let mut stopped = false;
        // Passes over the plan until one does nothing more: a step skipped for its Needs runs in a later pass once the
        // step it needs is done.
        'passes: loop {
            let mut moved = false;
            let all = db::steps(&self.db, self.plan_id)?;
            for id in work_order(&all) {
                if self.stop_asked() {
                    stopped = true;
                    break 'passes;
                }
                let all = db::steps(&self.db, self.plan_id)?;
                let Some(step) = all.iter().find(|s| s.id == id).cloned() else { continue };
                if finished(&step) || matches!(step.status, Status::Dropped | Status::SetAside) {
                    continue;
                }
                let subs: Vec<&Step> = all.iter().filter(|c| c.parent_id == Some(step.id)).collect();
                if !subs.is_empty() && subs.iter().any(|c| !finished(c) && c.status != Status::Dropped) {
                    // The parent is done when its sub-steps are; it waits for them.
                    continue;
                }
                if let Some(why) = unmet(&step, &all) {
                    if self.skipped.insert(step.id) {
                        self.line(Some(step.id), "step_skipped", &format!("step {}: {why}", step.number), json!({}))?;
                    }
                    continue;
                }
                if !subs.is_empty() && self.parent_done(&step)? {
                    moved = true;
                    continue;
                }
                moved = true;
                if let Worked::Stopped = self.work(&step, forward)? {
                    stopped = true;
                    break 'passes;
                }
            }
            if !moved {
                break;
            }
        }

        let all = db::steps(&self.db, self.plan_id)?;
        for s in &all {
            if finished(s) || matches!(s.status, Status::Dropped | Status::SetAside) {
                continue;
            }
            let why = unmet(s, &all).unwrap_or_else(|| "waits for its sub-steps".into());
            self.report.waiting.push((s.number.clone(), why));
        }
        let status = if stopped {
            "stopped"
        } else if all.iter().all(|s| finished(s) || s.status == Status::Dropped) {
            "finished"
        } else {
            "waiting"
        };
        self.report.status = status.to_string();
        let reason = format!(
            "{} done, {} set aside, {} waiting",
            self.report.done.len(),
            self.report.set_aside.len(),
            self.report.waiting.len()
        );
        self.line(
            None,
            "run_ended",
            &reason,
            json!({"status": status, "done": self.report.done, "set_aside": self.report.set_aside, "waiting": self.report.waiting}),
        )?;
        db::run_end(&self.db, &self.cfg.run_id, status)?;
        db::plan_set_status(&self.db, self.plan_id, status)?;
        Ok(self.report)
    }

    /// A parent whose sub-steps are all done: its own checks (if any) decide. True when it is done now; false when
    /// its checks fail and it gets an attempt of its own.
    fn parent_done(&mut self, step: &Step) -> Res<bool> {
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let (ok, results) = checks::run_all(&self.db, self.plan_id, Some(step.id), Some(&self.cfg.run_id), &mut env)?;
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
        self.line(Some(step.id), "step_done", &format!("step {} done", step.number), json!({"evidence": evidence}))?;
        self.report.done.push(step.number.clone());
        self.write_view()
    }

    fn set_aside(&mut self, step: &Step, why: &str) -> Res<()> {
        db::step_set_status(&self.db, step.id, Status::SetAside)?;
        self.line(Some(step.id), "step_set_aside", &format!("step {}: {why}; the run goes on", step.number), json!({}))?;
        self.report.set_aside.push((step.number.clone(), why.to_string()));
        self.write_view()
    }

    fn write_view(&self) -> Res<()> {
        if !self.plan_file.is_empty() {
            super::view::write(&self.db, self.plan_id, &self.cfg.root.join(&self.plan_file), Some(&self.cfg.run_id))?;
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
        Ok((c.changes.iter().map(Changed::from).collect(), c.after))
    }

    /// A step's attempts: turns in one session until the runner's check passes, the step is blocked, or it stops
    /// moving (a follow-up that changes nothing and fails the same way).
    fn work(&mut self, step: &Step, forward: &mut dyn FnMut(&AgentEvent)) -> Res<Worked> {
        let model = if step.model.trim().is_empty() { self.cfg.model.clone() } else { step.model.clone() };
        db::step_set_status(&self.db, step.id, Status::Working)?;
        let return_point = match self.snapshot() {
            Ok(id) => id,
            Err(e) => {
                self.set_aside(step, &format!("could not take the step's return point: {e}"))?;
                return Ok(Worked::SetAside);
            }
        };
        self.line(
            Some(step.id),
            "step_started",
            &format!("step {} started ({model})", step.number),
            json!({"snapshot": return_point, "model": model}),
        )?;
        let mut session: Option<String> = None;
        let mut prompt = first_prompt(step, &self.plan_file);
        let mut before_turn = return_point.clone();
        let mut last_failures: Option<Vec<String>> = None;
        let mut spent = 0.0f64;
        loop {
            let checks_before = db::checks(&self.db, self.plan_id, Some(step.id))?
                .iter()
                .filter(|c| c.last_ok == Some(true))
                .count() as i64;
            let attempt = db::attempt_start(
                &self.db,
                step.id,
                &self.cfg.run_id,
                &model,
                session.as_deref().unwrap_or(""),
                "",
                checks_before,
            )?;
            let mark = db::timeline(&self.db, self.plan_id, 0)?.last().map_or(0, |e| e.id);
            let t = self.one_turn(step, session.as_deref(), &prompt, &model, forward)?;
            if t.session_id.is_some() {
                session = t.session_id.clone();
            }
            let sid = session.clone().unwrap_or_default();
            db::attempt_set_session(&self.db, attempt.id, &sid)?;
            let total = t.last.as_ref().map_or(spent, |e| e.cost_usd);
            let cost = (total - spent).max(0.0);
            spent = spent.max(total);

            if t.outcome == TurnOutcome::Stopped && self.stop_asked() {
                db::attempt_finish(&self.db, attempt.id, "stopped", checks_before, "", cost)?;
                db::step_set_status(&self.db, step.id, Status::Open)?;
                self.line(Some(step.id), "step_stopped", &format!("step {}: the owner stopped the run", step.number), json!({}))?;
                return Ok(Worked::Stopped);
            }
            if t.outcome == TurnOutcome::Error {
                db::attempt_finish(&self.db, attempt.id, "error", checks_before, "", cost)?;
                let why = if t.note.is_empty() { "the agent's session failed".to_string() } else { format!("the agent's session failed: {}", t.note) };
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
            let open_blocker = db::blockers_open(&self.db, self.plan_id)?.into_iter().find(|b| b.step_id == Some(step.id));
            if blocked || (!ready && open_blocker.is_some()) {
                db::attempt_finish(&self.db, attempt.id, "blocked", checks_before, "", cost)?;
                let why = match &open_blocker {
                    Some(b) => format!("blocked ({}): {}", b.kind, b.need),
                    None => "blocked".to_string(),
                };
                self.set_aside(step, &why)?;
                return Ok(Worked::SetAside);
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
            let v = self.verify(step, &return_point)?;
            let checks_after = db::checks(&self.db, self.plan_id, Some(step.id))?
                .iter()
                .filter(|c| c.last_ok == Some(true))
                .count() as i64;
            let fingerprint = if v.ok {
                String::new()
            } else {
                crate::files::fingerprint(v.failures.join("\n").as_bytes())
            };
            db::attempt_finish(
                &self.db,
                attempt.id,
                if v.ok { "done" } else { "not_yet" },
                checks_after,
                &fingerprint,
                cost,
            )?;
            if v.ok {
                self.mark_done(step, &v.evidence)?;
                return Ok(Worked::Done);
            }
            // Not moving: a follow-up that changed nothing and failed the same way (the loop guard of step 15 will
            // take this over).
            if last_failures.as_ref() == Some(&v.failures) && turn_changes.is_empty() {
                self.set_aside(
                    step,
                    &format!("the fix round changed nothing and the same check still fails ({})", v.stage.unwrap_or("check")),
                )?;
                return Ok(Worked::SetAside);
            }
            self.line(
                Some(step.id),
                "sent_back",
                &format!("step {}: {} failed, back to the same session", step.number, v.stage.unwrap_or("a check")),
                json!({"session_id": sid, "failures": v.failures}),
            )?;
            prompt = fix_prompt(step, &v);
            last_failures = Some(v.failures);
        }
    }

    /// One agent turn with the runner tools attached and the session under the v2 gate.
    fn one_turn(
        &mut self,
        step: &Step,
        session: Option<&str>,
        prompt: &str,
        model: &str,
        forward: &mut dyn FnMut(&AgentEvent),
    ) -> Res<crate::plan::turn::Turn> {
        let mut setup = self.cfg.setup.clone();
        let entry = tools::server_entry(
            &self.cfg.exe,
            &self.cfg.root,
            &self.cfg.db_file,
            &self.cfg.run_id,
            step.id,
            session.unwrap_or(crate::agent::SESSION_ARG),
        );
        setup.mcp_servers.retain(|(n, _)| n != tools::SERVER_NAME);
        setup.mcp_servers.push((tools::SERVER_NAME.to_string(), entry));
        let plan_path = self.cfg.root.join(&self.plan_file);
        let gate = grants::Gate::for_step(&self.db, self.plan_id, Some(step.id), &self.cfg.root, &plan_path)?;
        let mut gated: Option<String> = None;
        if let Some(id) = session {
            grants::gate_session(id, gate.clone(), None);
            gated = Some(id.to_string());
        }
        let title = format!("Step {}: {}", step.number, step.title);
        let mut watch = StepWatch::default();
        let t = {
            let mut outer = |e: &AgentEvent| {
                if let AgentEvent::Session { session } = e
                    && gated.is_none()
                {
                    grants::gate_session(&session.id, gate.clone(), None);
                    gated = Some(session.id.clone());
                }
                forward(e);
            };
            turn(self.env, self.controls, &mut watch, &setup, session, prompt, model, &self.cfg.mode, &title, &mut outer)
        };
        if let Some(id) = &gated {
            for (what, d) in grants::session_take_refused(id) {
                self.line(Some(step.id), "gate_refused", &format!("{what}: {}", d.message()), json!({}))?;
            }
            grants::ungate_session(id);
        }
        Ok(t)
    }

    /// Stages a-d, stopping at the first that fails.
    pub fn verify(&mut self, step: &Step, return_point: &str) -> Res<Verdict> {
        let mut v = Verdict::default();
        let (mut env, mut page) = self.check_env();
        env.page = page.as_deref_mut().map(|p| p as &mut dyn PageReader);
        let r = self.stages(step, return_point, &mut env, &mut v);
        drop(env);
        self.page = page;
        r?;
        v.ok = v.stage.is_none();
        let reason = if v.ok {
            format!("step {}: every stage passed", step.number)
        } else {
            format!("step {}: {} failed", step.number, v.stage.unwrap_or("a check"))
        };
        self.line(
            Some(step.id),
            if v.ok { "verified" } else { "not_yet" },
            &reason,
            json!({"stage": v.stage, "failures": v.failures, "evidence": v.evidence}),
        )?;
        Ok(v)
    }

    fn stages(&self, step: &Step, return_point: &str, env: &mut Env<'_>, v: &mut Verdict) -> Res<()> {
        let run_id = self.cfg.run_id.as_str();
        // a. The step's own checks.
        let (ok, results) = checks::run_all(&self.db, self.plan_id, Some(step.id), Some(run_id), env)?;
        for (c, o) in &results {
            if o.ok == Some(false) {
                v.failures.push(format!("{}:\n{}", outcome_words(c, o), checks::tail(&o.output, OUTPUT_IN_FAILURE)));
            } else {
                v.evidence.push(outcome_words(c, o));
            }
        }
        if !ok {
            v.stage = Some("checks");
            return Ok(());
        }

        let changes = match self.changes_since(return_point) {
            Ok((c, _)) => c,
            Err(e) => {
                v.stage = Some("red_proof");
                v.failures.push(format!("could not read what the step changed: {e}"));
                return Ok(());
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
        let proof = redproof::prove_step(&self.db, self.plan_id, run_id, step.id, env, return_point, &changes, &command)?;
        if !proof.passes(tests_required) {
            v.stage = Some("red_proof");
            v.failures.push(if proof.status == "no_tests" {
                "red proof: code changed but no test was added or changed, and this step's checks name tests; add \
                 a test that fails without the change"
                    .to_string()
            } else {
                format!("red proof ({}): {}", proof.status, proof.reason)
            });
            return Ok(());
        }
        v.evidence.push(format!("red proof: {} ({})", proof.status, proof.reason));

        // c. The secret scan (a secret fails at once), then the static checks.
        let secrets = static_scan::scan_step(&self.db, self.plan_id, run_id, step.id, &changes, env)?;
        if !secrets.is_empty() {
            v.stage = Some("secrets");
            for s in &secrets {
                v.failures.push(format!(
                    "secret in the diff: {}:{} ({}); take it out and use the project's secrets instead",
                    s.file, s.line, s.kind
                ));
            }
            return Ok(());
        }
        v.evidence.push("secret scan: nothing found".into());
        let st = static_scan::check_static(&self.db, self.plan_id, run_id, step.id, env)?;
        if !st.ok {
            v.stage = Some("static");
            v.failures.extend(baseline::failures(&st).into_iter().map(|f| format!("static check: {f}")));
            return Ok(());
        }
        v.evidence.push(st.notes.first().cloned().unwrap_or_else(|| "static checks: nothing new".into()));

        // d. The whole project against the clean start.
        let whole = baseline::check_step(&self.db, self.plan_id, run_id, step.id, env)?;
        if !whole.ok {
            v.stage = Some("whole_project");
            v.failures.extend(baseline::failures(&whole));
            return Ok(());
        }
        let known = if whole.known.is_empty() { String::new() } else { format!(" ({} known from the clean start)", whole.known.len()) };
        v.evidence.push(format!("whole project: nothing new broken{known}"));
        Ok(())
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
