//! Runner v2 from a plan run start: the Markdown plan imported once, the run on the v1 handle (status, Stop, Pause,
//! agent events) and a copy-first run's copy left for the owner's choice. A scripted agent (the v1 fake world) works
//! in a temp folder and reports through the real runner tools.

use super::*;
use crate::plan::live::RunStart;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::v2::db::Step;
use crate::plan::v2::report::{self, Forge, PullRequest};
use crate::plan::v2::screen;
use crate::plan::v2::tools::RunTools;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(crate) const PLAN: &str = "# Test plan\n\n- [ ] **1. Write one**\n  - Done when: file `1.txt` exists\n- [ ] **2. Write two**\n  - Done when: file `2.txt` exists\n  - Needs: 1\n";

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    env: Arc<FakeEnv>,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    world_in(dir, root)
}

fn world_in(dir: tempfile::TempDir, root: PathBuf) -> World {
    let env = FakeEnv::new();
    env.put("PLAN.md", PLAN);
    World {
        _dir: dir,
        root,
        db: Db::open_in_memory().unwrap(),
        env: Arc::new(env),
    }
}

pub(crate) fn setup() -> RunSetup {
    RunStart {
        project_name: "Test project".into(),
        file: "PLAN.md".into(),
        provider: "claude-code".into(),
        default_model: "test-model".into(),
        ..Default::default()
    }
    .setup()
}

fn place(w: &World) -> Place {
    Place {
        root: w.root.clone(),
        db_file: w.root.join("jagnar.db"),
        exe: PathBuf::from("/bin/jagnar"),
        ..Default::default()
    }
}

/// The agent writes `<step>.txt` and calls step_ready; `at_work` runs first (the owner acting during the turn).
pub(crate) fn agent(
    db: &Db,
    root: &Path,
    env: &FakeEnv,
    at_work: impl Fn(&Step) + Send + Sync + 'static,
) {
    let (db, root) = (db.clone(), root.to_path_buf());
    env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply { cost: Some(0.0), ..Default::default() };
        }
        let plan = db::plan_find(&db, "p1", "PLAN.md").unwrap().expect("the plan is imported");
        let step = db::steps(&db, plan.id).unwrap().into_iter().find(|s| s.status == Status::Working).expect("a step at work");
        at_work(&step);
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        let run_id = screen::newest_run(&db, plan.id).unwrap().expect("a run").id;
        RunTools::new(db.clone(), &root, &run_id, step.id, call.session_id)
            .unwrap()
            .run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}))
            .unwrap();
        AgentReply::default()
    });
}

fn imported_lines(db: &Db) -> usize {
    let plan = db::plan_find(db, "p1", "PLAN.md").unwrap().unwrap();
    db::timeline(db, plan.id, 0)
        .unwrap()
        .iter()
        .filter(|e| e.event == IMPORTED_EVENT)
        .count()
}

#[test]
fn a_markdown_plan_is_imported_once_and_runs_to_the_end_on_the_run_handle() {
    let w = world();
    agent(&w.db, &w.root, &w.env, |_| {});
    let sh = Shared::default();
    let seen: Arc<Mutex<Vec<RunStatus>>> = Arc::default();
    let sessions: Arc<Mutex<usize>> = Arc::default();
    let (s1, s2) = (seen.clone(), sessions.clone());
    sh.listen(
        Some(Arc::new(move |r: &PlanRun| {
            s1.lock().unwrap().push(r.status)
        })),
        Some(Arc::new(move |e: &AgentEvent| {
            if matches!(e, AgentEvent::Session { .. }) {
                *s2.lock().unwrap() += 1;
            }
        })),
    );
    let run = run_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w)).unwrap();

    assert_eq!(run.status, RunStatus::Done, "{}", run.message);
    assert_eq!(
        run.steps
            .iter()
            .map(|s| (s.number.clone().unwrap(), s.status))
            .collect::<Vec<_>>(),
        vec![
            ("1".to_string(), RunStepStatus::Done),
            ("2".to_string(), RunStepStatus::Done)
        ]
    );
    assert!(run.ended_at.is_some());
    // The window saw it running first, then how it ended; the handle shows the end.
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.first(), Some(&RunStatus::Running));
    assert_eq!(seen.last(), Some(&RunStatus::Done));
    assert_eq!(sh.run().unwrap().status, RunStatus::Done);
    assert!(
        *sessions.lock().unwrap() > 0,
        "the step sessions' events go to the run's forward path"
    );
    // Kept as a run record (the phone and a restarted window read it), under the v2 run's id.
    let rec = w
        .env
        .runs()
        .into_iter()
        .find(|r| r.id == run.id)
        .expect("a run record");
    assert_eq!(rec.status, "done");
    let plan = db::plan_find(&w.db, "p1", "PLAN.md").unwrap().unwrap();
    assert_eq!(
        screen::newest_run(&w.db, plan.id).unwrap().unwrap().id,
        run.id
    );
    assert_eq!(imported_lines(&w.db), 1);

    // A second start takes the v2 plan as it is: no second import, even when the Markdown file says otherwise now.
    w.env
        .put("PLAN.md", "# Test plan\n\n- [ ] **9. Something else**\n");
    let again = run_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w)).unwrap();
    assert_eq!(again.status, RunStatus::Done);
    assert!(again.steps.is_empty(), "every step was done already");
    assert_eq!(imported_lines(&w.db), 1);
    assert_eq!(db::steps(&w.db, plan.id).unwrap().len(), 2);
}

#[test]
fn stop_on_the_run_handle_stops_a_v2_run() {
    let w = world();
    let sh = Arc::new(Shared::default());
    let h = sh.clone();
    agent(&w.db, &w.root, &w.env, move |_| h.stop());
    let run = run_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w)).unwrap();

    assert_eq!(run.status, RunStatus::Stopped, "{}", run.message);
    assert!(
        run.steps.iter().any(|s| s.status != RunStepStatus::Done),
        "{:?}",
        run.steps
    );
    assert_eq!(sh.run().unwrap().status, RunStatus::Stopped);
}

#[test]
fn pause_on_the_run_handle_pauses_a_v2_run() {
    let w = world();
    let sh = Arc::new(Shared::default());
    let h = sh.clone();
    agent(&w.db, &w.root, &w.env, move |s| {
        if s.number == "1" {
            h.pause();
        }
    });
    let run = run_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w)).unwrap();

    assert_eq!(run.status, RunStatus::Paused, "{}", run.message);
    assert!(run.message.contains("Resume"), "{}", run.message);
    assert_ne!(run.steps[1].status, RunStepStatus::Done);
}

#[test]
fn an_agent_that_is_not_here_stops_the_start_before_anything_is_imported() {
    let w = world();
    *w.env.missing_agent.lock().unwrap() = Some("Claude Code is not installed here.".into());
    let e = run_v2(
        &w.db,
        w.env.as_ref(),
        &Shared::default(),
        setup(),
        place(&w),
    )
    .unwrap_err();
    assert!(e.contains("not installed"), "{e}");
    assert!(db::plan_find(&w.db, "p1", "PLAN.md").unwrap().is_none());
}

struct NoForge;
impl Forge for NoForge {
    fn github(&self, _root: &Path) -> Result<String, String> {
        Err("this test project has no GitHub remote".into())
    }
    fn open_pr(&self, _root: &Path, _pr: &PullRequest) -> Result<String, String> {
        Err("no PR in tests".into())
    }
}

#[test]
fn a_copy_first_v2_run_leaves_the_copy_for_the_owners_choice_in_the_report() {
    let holder = tempfile::tempdir().unwrap();
    let real = holder.path().canonicalize().unwrap().join("shop");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("README.txt"), "A test project.\n").unwrap();
    let copy_id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &copy_id, &[]).unwrap();
    let w = world_in(holder, PathBuf::from(&st.copy));
    agent(&w.db, &w.root, &w.env, |_| {});
    let mut p = place(&w);
    p.copy_id = Some(copy_id.clone());
    p.real_root = Some(real.clone());
    let run = run_v2(&w.db, w.env.as_ref(), &Shared::default(), setup(), p).unwrap();

    assert_eq!(run.status, RunStatus::Done, "{}", run.message);
    assert_eq!(
        run.options.copy_id.as_deref(),
        Some(copy_id.as_str()),
        "the next start goes on in this copy"
    );
    // Every step is done, and still nothing reached the project: the copy waits for the owner's choice.
    assert!(w.root.join("1.txt").exists() && w.root.join("2.txt").exists());
    assert!(!real.join("1.txt").exists());
    assert_eq!(crate::copy_first::load(&copy_id).unwrap().status, "working");
    let key = format!("copy:{copy_id}");
    let item = w
        .env
        .inbox()
        .into_iter()
        .find(|i| i.key.as_deref() == Some(key.as_str()))
        .expect("an Inbox item");
    assert!(item.text.contains("not applied by itself"), "{}", item.text);

    // The end report offers the choice; applying it puts the work into the project.
    let plan = db::plan_find(&w.db, "p1", "PLAN.md").unwrap().unwrap();
    let r = report::report(&w.db, plan.id, Some(&run.id), &real, &NoForge)
        .unwrap()
        .unwrap();
    assert!(
        r.end.choices.iter().any(|c| c.id == "apply"),
        "{:?}",
        r.end.choices
    );
    report::choose(&w.db, plan.id, &run.id, "apply", &real, &NoForge).unwrap();
    assert!(real.join("1.txt").exists() && real.join("2.txt").exists());
}

#[test]
fn the_run_settings_come_from_the_start_and_the_end_reads_as_a_run_status() {
    let mut s = setup();
    s.options.model = Some("chosen-model".into());
    s.options.mode = "acceptEdits".into();
    s.options.handover_limit = Some(90_000.0);
    let p = Place {
        root: PathBuf::from("/copy"),
        real_root: Some(PathBuf::from("/real")),
        copy_id: Some("c1".into()),
        vars: vec![("API_TOKEN".into(), "x".into())],
        ..Default::default()
    };
    let cfg = config(&s, &p, "r1", "# Plan\n");
    assert_eq!(
        (cfg.model.as_str(), cfg.mode.as_str(), cfg.run_id.as_str()),
        ("chosen-model", "acceptEdits", "r1")
    );
    assert!(cfg.setup.ruled, "the step sessions are under the run rules");
    assert_eq!(cfg.setup.provider, "claude-code");
    assert_eq!(cfg.copy_id.as_deref(), Some("c1"));
    assert_eq!(cfg.real_root, Some(PathBuf::from("/real")));
    assert_eq!(cfg.root, PathBuf::from("/copy"));
    assert_eq!(cfg.handover_limit, 90_000);
    assert_eq!(cfg.vars.len(), 1);
    s.options.model = None;
    assert_eq!(config(&s, &p, "r1", "").model, "test-model");
    // OWNER 2026-12-17: reviews and helpers default to Sonnet on Claude Code; the owner's pick wins.
    assert!(cfg.review_model.contains("sonnet"), "{}", cfg.review_model);
    assert!(
        cfg.handover_model.contains("sonnet"),
        "{}",
        cfg.handover_model
    );
    s.options.helper_model = Some("claude-haiku-5-5".into());
    s.options.review_model = Some("claude-opus-5-5".into());
    let picked = config(&s, &p, "r1", "");
    assert_eq!(
        (picked.handover_model.as_str(), picked.review_model.as_str()),
        ("claude-haiku-5-5", "claude-opus-5-5")
    );

    let end = |status: &str| {
        status_of(&RunReport {
            status: status.into(),
            ..Default::default()
        })
    };
    assert_eq!(end("finished"), RunStatus::Done);
    assert_eq!(end("waiting"), RunStatus::NeedsYou);
    assert_eq!(end("stopped"), RunStatus::Stopped);
    assert_eq!(end("paused"), RunStatus::Paused);
}

// --- step 29c: the blocker's chat on the run handle ------------------------------------------------------------------

#[test]
fn do_it_here_runs_one_attempt_on_the_run_handle_and_the_runners_check_resolves_the_blocker() {
    let w = world();
    // The run: step 1 raises a blocker the first time it is at work; later the step is done in its chat.
    let (db, root) = (w.db.clone(), w.root.clone());
    let blocked = Arc::new(Mutex::new(false));
    let b2 = blocked.clone();
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply { cost: Some(0.0), ..Default::default() };
        }
        let plan = db::plan_find(&db, "p1", "PLAN.md").unwrap().unwrap();
        let step = db::steps(&db, plan.id).unwrap().into_iter().find(|s| s.status == Status::Working).expect("a step at work");
        let run_id = screen::newest_run(&db, plan.id).unwrap().unwrap().id;
        let t = RunTools::new(db.clone(), &root, &run_id, step.id, call.session_id).unwrap();
        let mut once = b2.lock().unwrap();
        if step.number == "1" && !*once {
            *once = true;
            t.run_tool("step_blocked", &json!({"kind": "owner_action", "need": "turn on the test switch", "tried": "the switch is outside the project", "steps": ["open the test panel", "click the switch"]}))
                .unwrap();
            return AgentReply { result: Some("Blocked.".into()), ..Default::default() };
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        t.run_tool("step_ready", &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}))
            .unwrap();
        AgentReply::default()
    });
    let sh = Shared::default();
    let first = run_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w)).unwrap();
    assert_eq!(first.status, RunStatus::NeedsYou, "{}", first.message);
    let plan = db::plan_find(&w.db, "p1", "PLAN.md").unwrap().unwrap();
    let b = db::blockers_open(&w.db, plan.id)
        .unwrap()
        .pop()
        .expect("an open blocker");
    assert_eq!(b.run_id.as_deref(), Some(first.id.as_str()));

    let seen: Arc<Mutex<Vec<RunStatus>>> = Arc::default();
    let s1 = seen.clone();
    sh.listen(
        Some(Arc::new(move |r: &PlanRun| {
            s1.lock().unwrap().push(r.status)
        })),
        None,
    );
    let ask = ChatAsk::DoHere {
        words: "the switch is on now".into(),
        screen: false,
    };
    let chat = chat_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w), b.id, ask).unwrap();

    assert_eq!(chat.status, RunStatus::Done, "{}", chat.message);
    assert_eq!(chat.steps.len(), 1, "the chat's record lists its one step");
    assert!(
        seen.lock().unwrap().contains(&RunStatus::Running),
        "the window saw it at work"
    );
    assert_eq!(db::blocker_get(&w.db, b.id).unwrap().status, "resolved");
    let step = db::steps(&w.db, plan.id)
        .unwrap()
        .into_iter()
        .find(|s| s.number == "1")
        .unwrap();
    assert_eq!(step.status, Status::Done);
    // The chat's lines are in the blocker's run, not a run of their own.
    let lines = db::timeline(&w.db, plan.id, 0).unwrap();
    let said = lines
        .iter()
        .find(|e| e.event == super::super::chat::OWNER_EVENT)
        .expect("the owner's words are kept");
    assert_eq!(said.run_id.as_deref(), Some(first.id.as_str()));
    assert_eq!(
        screen::newest_run(&w.db, plan.id).unwrap().unwrap().id,
        first.id
    );
    assert!(
        w.env
            .runs()
            .iter()
            .any(|r| r.id == chat.id && r.status == "done"),
        "kept as a run record"
    );
}

#[test]
fn the_chat_of_a_closed_blocker_does_not_start() {
    let w = world();
    agent(&w.db, &w.root, &w.env, |_| {});
    let sh = Shared::default();
    run_v2(&w.db, w.env.as_ref(), &sh, setup(), place(&w)).unwrap();
    let err = chat_v2(
        &w.db,
        w.env.as_ref(),
        &sh,
        setup(),
        place(&w),
        999,
        ChatAsk::Say("hello".into()),
    )
    .unwrap_err();
    assert!(err.contains("999"), "{err}");
}

#[test]
fn the_steps_chosen_in_the_window_reach_the_v2_run() {
    let plan = "# Plan\n\n## A\n\n- [ ] **1. One**\n  - x\n- [ ] **2. Two**\n  - x\n- [ ] **3. Three**\n  - x\n";
    let line_of = |n: &str| {
        plan.lines()
            .position(|l| l.contains(&format!("**{n}.")))
            .unwrap()
    };
    let p = Place::default();
    let mut s = setup();
    s.options.ranges = Some("1-2".into());
    let cfg = config(&s, &p, "r1", plan);
    assert_eq!(
        (cfg.ranges.clone(), cfg.only_step.clone()),
        (vec![(1, 2)], None)
    );

    s.options.ranges = None;
    s.options.only_one = true;
    s.options.from_line = line_of("2");
    assert_eq!(config(&s, &p, "r1", plan).only_step.as_deref(), Some("2"));
    s.options.from_line = 1;
    assert_eq!(
        config(&s, &p, "r1", plan).only_step.as_deref(),
        Some(""),
        "no step there: nothing runs"
    );

    s.options.only_one = false;
    s.options.from_line = line_of("2");
    assert_eq!(
        config(&s, &p, "r1", plan).ranges,
        vec![(2, u64::MAX)],
        "from the start line's step on"
    );
    s.options.from_line = 0;
    assert!(config(&s, &p, "r1", plan).ranges.is_empty());
    s.options.budget_usd = 2.0;
    assert_eq!(
        config(&s, &p, "r1", plan).budget_usd,
        2.0,
        "the run's budget reaches runner v2 (F3)"
    );
    assert_eq!(
        config(&s, &p, "r1", plan).lanes,
        1,
        "no setting: one agent at a time"
    );
    s.options.lanes = 3;
    assert_eq!(config(&s, &p, "r1", plan).lanes, 3);
    s.options.lanes = 0;
    assert_eq!(config(&s, &p, "r1", plan).lanes, 1, "never below one");
}
