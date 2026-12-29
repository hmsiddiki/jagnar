//! Lanes plan step 8: the run with several agents at a time. Scripted agents (the fake world) work in a temp folder,
//! each step in its own lane; real time only where two lanes must meet.

use super::lanerun::{LANE_CLASH_EVENT, LANE_STARTED_EVENT, LANES_EVENT, named_lane};
use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::v2::db::{NewStep, Status};
use crate::plan::v2::tools::RunTools;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const RUN: &str = "lanes-run-1";

struct World {
    /// The lane gate (`lanes::GATE`) is the master's one cap on agents across all runs: lane runs of tests that ran
    /// at the same time took each other's seats and left steps unworked, so these tests take turns.
    _turn: Turn,
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    env: FakeEnv,
}

/// This test's turn at the lane gate; a second world in the same test shares it.
struct Turn(#[allow(dead_code)] Option<std::sync::MutexGuard<'static, ()>>);

thread_local! {
    static WORLDS_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Drop for Turn {
    fn drop(&mut self) {
        WORLDS_HERE.with(|n| n.set(n.get() - 1));
    }
}

fn turn() -> Turn {
    static TURN: Mutex<()> = Mutex::new(());
    let first = WORLDS_HERE.with(|n| {
        n.set(n.get() + 1);
        n.get() == 1
    });
    Turn(first.then(|| TURN.lock().unwrap_or_else(|e| e.into_inner())))
}

fn world() -> World {
    let turn = turn();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    // Session gates are kept process-wide by session id: each world's sessions get ids of their own, so tests that
    // run at the same time never share (or give back) another test's gate and file locks.
    static WORLDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let env = FakeEnv::new();
    *env.session_prefix.lock().unwrap() =
        format!("lanes{}-s", WORLDS.fetch_add(1, Ordering::SeqCst));
    World {
        _turn: turn,
        _dir: dir,
        root,
        db,
        plan,
        env,
    }
}

/// A step whose check is "`file` contains `want`".
fn add_step(w: &World, number: &str, needs: &[&str], file: &str, want: &str) -> Step {
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: format!("Test step {number}"),
            goal: format!("write {file}"),
            needs: needs.iter().map(|n| n.to_string()).collect(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "file",
        &json!({"path": file, "contains": want}),
    )
    .unwrap();
    s
}

/// The step a step session works on, from its title ("Step 2: ...").
fn step_of(db: &Db, plan: i64, call: &AgentCall) -> Option<Step> {
    let n = call
        .title?
        .strip_prefix("Step ")?
        .split(':')
        .next()?
        .to_string();
    db::steps(db, plan)
        .unwrap()
        .into_iter()
        .find(|s| s.number == n)
}

fn ready(db: &Db, root: &Path, step: &Step, call: &AgentCall) {
    RunTools::new(db.clone(), root, RUN, step.id, call.session_id)
        .unwrap()
        .run_tool(
            "step_ready",
            &json!({"summary": "wrote the file", "claims": [{"claim": "file written", "proof": "check"}]}),
        )
        .unwrap();
}

/// The agent: `f` works a step's turn; read-only questions (`plan` mode) go to `plan`, judges get the stand-in.
fn agent(
    w: &World,
    f: impl Fn(&Step, &AgentCall, &Path) + Send + Sync + 'static,
    plan_q: impl Fn() + Send + Sync + 'static,
) {
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            plan_q();
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        if let Some(step) = step_of(&db, plan, call) {
            f(&step, call, &root);
        }
        AgentReply::default()
    });
}

fn run_with(w: &World, tune: impl FnOnce(&mut RunConfig)) -> RunReport {
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "test-model",
    );
    tune(&mut cfg);
    run_plan(
        &w.db,
        w.plan,
        cfg,
        &w.env,
        &Controls::default(),
        &mut |_| {},
    )
    .unwrap()
}

fn events(w: &World, name: &str) -> Vec<db::Event> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

/// Waits (real time, at most 10 s) until `cond` holds; answers whether it did.
fn until(cond: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !cond() {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn two_independent_steps_run_together_each_in_its_own_lane() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "1.txt", "done");
    let s2 = add_step(&w, "2", &[], "2.txt", "done");
    let arrived = Arc::new(Mutex::new(Vec::<String>::new()));
    let met = Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
    // The lane order as the plan index shows it while the steps are open (a done step leaves the section).
    let shown = Arc::new(Mutex::new(String::new()));
    let (a, m, db, sh, plan) = (
        arrived.clone(),
        met.clone(),
        w.db.clone(),
        shown.clone(),
        w.plan,
    );
    agent(
        &w,
        move |step, call, root| {
            if call.turn == 1 {
                if step.number == "1" {
                    *sh.lock().unwrap() =
                        crate::plan::v2::index::get(&db, plan, "lanes", "").unwrap();
                }
                a.lock().unwrap().push(step.number.clone());
                // Each first turn waits for the other lane's first turn: only lanes side by side both get here.
                let both = until(|| a.lock().unwrap().len() == 2);
                m.lock().unwrap().push((step.number.clone(), both));
            }
            std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
            ready(&db, root, step, call);
        },
        || {},
    );
    let report = run_with(&w, |c| c.lanes = 2);

    assert_eq!(report.status, "finished", "{report:?}");
    let met = met.lock().unwrap().clone();
    assert_eq!(met.len(), 2, "{met:?}");
    assert!(met.iter().all(|(_, both)| *both), "{met:?}");
    for s in [&s1, &s2] {
        assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
    }
    let mut lanes: Vec<i64> = events(&w, LANE_STARTED_EVENT)
        .iter()
        .map(|e| e.data["lane"].as_i64().unwrap())
        .collect();
    lanes.sort();
    assert_eq!(lanes, vec![1, 2]);
    assert_eq!(events(&w, LANES_EVENT).len(), 1);
    // The judge's lane order is in the plan index: both may run beside any other step.
    let order = shown.lock().unwrap().clone();
    assert!(
        order.contains("- step 1: may run beside any other open step"),
        "{order}"
    );
    // Each step's own file is in its index entry (the other lane's may be too: both wrote at the same time
    // without the lock, so either can have written it).
    let ix = crate::plan::v2::index::load(&w.db, w.plan)
        .unwrap()
        .unwrap();
    assert!(ix.learned[&s1.id].contains(&"1.txt".to_string()));
    assert!(ix.learned[&s2.id].contains(&"2.txt".to_string()));
    let mut done = report.done.clone();
    done.sort();
    assert_eq!(done, vec!["1", "2"]);
}

#[test]
fn a_step_with_needs_waits_for_the_step_it_needs() {
    let w = world();
    add_step(&w, "1", &[], "1.txt", "done");
    let s2 = add_step(&w, "2", &["1"], "2.txt", "done");
    let shown = Arc::new(Mutex::new(String::new()));
    let (db, sh, plan) = (w.db.clone(), shown.clone(), w.plan);
    agent(
        &w,
        move |step, call, root| {
            if step.number == "1" && call.turn == 1 {
                *sh.lock().unwrap() = crate::plan::v2::index::get(&db, plan, "lanes", "2").unwrap();
            }
            std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
            ready(&db, root, step, call);
        },
        || {},
    );
    let report = run_with(&w, |c| c.lanes = 2);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(report.done, vec!["1", "2"]);
    let line = db::timeline_of_run(&w.db, RUN).unwrap();
    let pos = |ev: &str, step: i64| {
        line.iter()
            .position(|e| e.event == ev && e.step_id == Some(step))
            .unwrap()
    };
    let s1 = db::steps(&w.db, w.plan).unwrap()[0].id;
    assert!(pos(LANE_STARTED_EVENT, s2.id) > pos("step_done", s1));
    assert_eq!(events(&w, "step_skipped").len(), 1);
    let order = shown.lock().unwrap().clone();
    assert!(
        order.contains("- step 2: not beside step 1 (needs step 1)"),
        "{order}"
    );
}

#[test]
fn a_file_two_lanes_write_is_held_by_the_lock_and_the_clash_is_on_the_timeline() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "shared.txt", "one");
    let s2 = add_step(&w, "2", &[], "shared.txt", "two");
    // The plan index does not know they share the file (nothing names it in the text the index reads), so the
    // judge lets them run together and the lock is the safety net.
    let taken = Arc::new(AtomicBool::new(false));
    let trying = Arc::new(AtomicBool::new(false));
    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let (t, tr, o, db) = (taken.clone(), trying.clone(), order.clone(), w.db.clone());
    agent(
        &w,
        move |step, call, root| {
            // The first turn of a session is not under the gate yet in the fake world (it hears the session after
            // the turn); each step does its work in its second turn, in the same session.
            if call.turn == 1 {
                return;
            }
            let file = root.join("shared.txt");
            let write = json!({"file_path": file.to_string_lossy()});
            if step.number == "1" {
                let d = grants::session_decide(call.session_id, "Write", &write).unwrap();
                assert!(d.allowed(), "{d:?}");
                t.store(true, Ordering::SeqCst);
                assert!(until(|| tr.load(Ordering::SeqCst)));
                std::thread::sleep(Duration::from_millis(700));
                std::fs::write(&file, "one\n").unwrap();
                o.lock().unwrap().push("1 wrote");
            } else {
                assert!(until(|| t.load(Ordering::SeqCst)));
                tr.store(true, Ordering::SeqCst);
                let d = grants::session_decide(call.session_id, "Write", &write).unwrap();
                assert!(d.allowed(), "{d:?}");
                o.lock().unwrap().push("2 got the file");
                let had = std::fs::read_to_string(&file).unwrap_or_default();
                std::fs::write(&file, format!("{had}two\n")).unwrap();
            }
            ready(&db, root, step, call);
        },
        || {},
    );
    let report = run_with(&w, |c| c.lanes = 2);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(*order.lock().unwrap(), vec!["1 wrote", "2 got the file"]);
    assert_eq!(
        std::fs::read_to_string(w.root.join("shared.txt")).unwrap(),
        "one\ntwo\n"
    );
    let clash = events(&w, LANE_CLASH_EVENT);
    assert_eq!(clash.len(), 1, "{clash:?}");
    assert_eq!(clash[0].step_id, Some(s2.id));
    assert_eq!(clash[0].data["other_step"], json!(s1.id));
    assert_eq!(clash[0].data["by_lock"], json!(true));
    assert!(
        clash[0].reason.contains("shared.txt"),
        "{}",
        clash[0].reason
    );
    assert!(
        crate::plan::v2::locks::held(&w.db, RUN).unwrap().is_empty(),
        "every file is given back"
    );
}

#[test]
fn a_file_a_command_wrote_beside_another_lane_is_a_clash_found_at_the_turn_end() {
    let w = world();
    let s1 = add_step(&w, "1", &[], "shared.txt", "one");
    let s2 = add_step(&w, "2", &[], "shared.txt", "two");
    let first = Arc::new(AtomicBool::new(false));
    let second = Arc::new(AtomicBool::new(false));
    let (f1, f2, db) = (first.clone(), second.clone(), w.db.clone());
    let (q1, q2) = (first.clone(), second.clone());
    agent(
        &w,
        move |step, call, root| {
            let file = root.join("shared.txt");
            if step.number == "1" {
                // Written as a command would: no lock.
                std::fs::write(&file, "one\n").unwrap();
                f1.store(true, Ordering::SeqCst);
                ready(&db, root, step, call);
            } else if call.turn == 1 {
                // Its first turn only waits until step 1's turn is over.
                assert!(until(|| f1.load(Ordering::SeqCst)));
                std::thread::sleep(Duration::from_millis(300));
            } else {
                let had = std::fs::read_to_string(&file).unwrap_or_default();
                std::fs::write(&file, format!("{had}two\n")).unwrap();
                f2.store(true, Ordering::SeqCst);
                ready(&db, root, step, call);
            }
        },
        // Step 1's claims are read (a read-only question) while step 2 writes: step 1 is still at work, between
        // turns.
        move || {
            if q1.load(Ordering::SeqCst) && !q2.load(Ordering::SeqCst) {
                assert!(until(|| q2.load(Ordering::SeqCst)));
                std::thread::sleep(Duration::from_millis(500));
            }
        },
    );
    let report = run_with(&w, |c| c.lanes = 2);

    assert_eq!(report.status, "finished", "{report:?}");
    let clash = events(&w, LANE_CLASH_EVENT);
    assert_eq!(clash.len(), 1, "{clash:?}");
    assert_eq!(clash[0].step_id, Some(s2.id));
    assert_eq!(clash[0].data["other_step"], json!(s1.id));
    assert_eq!(clash[0].data["by_lock"], json!(false));
    assert!(
        clash[0].reason.contains("takes no lock"),
        "{}",
        clash[0].reason
    );
}

#[test]
fn three_lanes_keep_to_the_range_and_stop_at_the_budget() {
    let w = world();
    let steps: Vec<Step> = (1..=5)
        .map(|n| add_step(&w, &n.to_string(), &[], &format!("{n}.txt"), "done"))
        .collect();
    let (db, root, plan) = (w.db.clone(), w.root.clone(), w.plan);
    let arrived = Arc::new(Mutex::new(0usize));
    let a = arrived.clone();
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let Some(step) = step_of(&db, plan, call) else {
            return AgentReply::default();
        };
        if call.turn == 1 {
            // The three lanes start before any of them costs anything.
            *a.lock().unwrap() += 1;
            assert!(until(|| *a.lock().unwrap() >= 3));
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(&db, &root, &step, call);
        AgentReply {
            cost: Some(1.5),
            ..Default::default()
        }
    });
    let report = run_with(&w, |c| {
        c.lanes = 3;
        c.ranges = vec![(1, 4)];
        c.budget_usd = 1.0;
    });

    assert_eq!(report.status, "stopped", "{report:?}");
    assert_eq!(report.budget_reached, Some(1.0));
    assert!(
        report.message.contains("budget of $1.00"),
        "{}",
        report.message
    );
    let started: Vec<i64> = events(&w, LANE_STARTED_EVENT)
        .iter()
        .map(|e| e.step_id.unwrap())
        .collect();
    assert_eq!(started.len(), 3, "{started:?}");
    for s in &steps[..3] {
        assert!(started.contains(&s.id));
        assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Done);
    }
    let budget = events(&w, "budget_reached");
    assert_eq!(budget.len(), 1);
    let told = w
        .env
        .inbox_by_key(&crate::plan::v2::run::budget_key(w.plan))
        .unwrap()
        .expect("the owner hears it");
    assert_eq!(told.kind_of, "problem");
    assert_eq!(budget[0].step_id, Some(steps[3].id));
    for s in &steps[3..] {
        assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    }
}

/// The timeline of a run with its lines' events and reasons, with run ids and snapshot ids left out.
fn shape(w: &World) -> Vec<(String, String)> {
    db::timeline_of_run(&w.db, RUN)
        .unwrap()
        .into_iter()
        .map(|e| (e.event, e.reason))
        .collect()
}

#[test]
fn one_lane_runs_exactly_as_before() {
    let plan_world = || {
        let w = world();
        add_step(&w, "1", &[], "1.txt", "done");
        add_step(&w, "2", &["3"], "2.txt", "done");
        add_step(&w, "3", &[], "3.txt", "done");
        let db = w.db.clone();
        agent(
            &w,
            move |step, call, root| {
                std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
                ready(&db, root, step, call);
            },
            || {},
        );
        w
    };
    let a = plan_world();
    let ra = run_with(&a, |_| {});
    let b = plan_world();
    let rb = run_with(&b, |c| c.lanes = 1);

    assert_eq!(ra.done, vec!["1", "3", "2"]);
    assert_eq!(rb.done, ra.done);
    assert_eq!(shape(&b), shape(&a));
    assert!(
        shape(&b).iter().all(|(e, _)| !e.starts_with("lane")),
        "no lane lines with one lane"
    );
    assert!(
        !crate::plan::v2::index::get(&b.db, b.plan, "lanes", "")
            .unwrap()
            .contains("- step"),
        "no lane order with one lane"
    );
}

#[test]
fn owner_words_go_to_the_lane_they_name() {
    let lanes = vec![Some("4".to_string()), None, Some("6a".to_string())];
    assert_eq!(
        named_lane("lane 1: use the old api", &lanes),
        Some((0, "use the old api".into()))
    );
    assert_eq!(
        named_lane("Step 6a, keep the tests short", &lanes),
        Some((2, "keep the tests short".into()))
    );
    // A lane with no step at work, or a step not at work, is no name: the words go to the judge.
    assert_eq!(named_lane("lane 2: hello", &lanes), None);
    assert_eq!(named_lane("step 5: hello", &lanes), None);
    assert_eq!(named_lane("please go on", &lanes), None);
}

#[test]
fn owner_words_in_a_lane_run_reach_the_named_lane_and_the_rest_the_judge() {
    let w = world();
    add_step(&w, "1", &[], "1.txt", "done");
    add_step(&w, "2", &[], "2.txt", "done");
    let controls = Arc::new(Controls::default());
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let (h, c, db, root, plan) = (
        heard.clone(),
        controls.clone(),
        w.db.clone(),
        w.root.clone(),
        w.plan,
    );
    let said = Arc::new(AtomicBool::new(false));
    w.env.set_agent(move |call| {
        if call.prompt.contains("name the file two") {
            h.lock().unwrap().push(format!("{:?}", call.title));
        }
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let Some(step) = step_of(&db, plan, call) else {
            return AgentReply::default();
        };
        // Step 2's lane is at work: the owner types in the run chat, and the run sends the named words to lane 2
        // while its turn still runs (the turn's watch reads them, as with a real agent).
        if step.number == "2" && !said.swap(true, Ordering::SeqCst) {
            c.owner_message("lane 2: name the file two");
            c.owner_message("keep it short");
            assert!(until(|| {
                !db::timeline_of_run(&db, RUN)
                    .unwrap()
                    .iter()
                    .all(|e| e.event != super::lanerun::LANE_WORDS_EVENT)
            }));
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(&db, &root, &step, call);
        AgentReply {
            ticks: 3,
            result: Some("Done.".into()),
            ..Default::default()
        }
    });
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "test-model",
    );
    cfg.lanes = 2;
    let report = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();

    assert_eq!(report.status, "finished", "{report:?}");
    let words = events(&w, super::lanerun::LANE_WORDS_EVENT);
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(words[0].data["lane"], json!(2));
    // The named words reached only lane 2's step (never step 1's agent).
    let heard = heard.lock().unwrap().clone();
    assert!(heard.iter().all(|t| !t.contains("Step 1")), "{heard:?}");
    // The words that named no lane went to the plan judge at once; the named ones are lane 2's (its step's turn
    // reads them, or its own verdict does once the turn has ended), never step 1's.
    let s2 = db::steps(&w.db, w.plan).unwrap()[1].id;
    let log = runjudge::log(&w.db, w.plan).unwrap();
    let owner = |words: &str| {
        log.iter()
            .filter(|e| e.kind == "owner" && e.text.contains(words))
            .map(|e| e.step_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(owner("keep it short").len(), 1, "{log:?}");
    assert!(
        owner("name the file two").iter().all(|s| *s == Some(s2)),
        "{log:?}"
    );
}

#[test]
fn a_step_keeps_only_its_own_files_and_clashes_are_told_apart() {
    use super::lanerun::{LaneCtx, LaneShared};
    let sh = LaneShared::default();
    let (a, b) = (LaneCtx { n: 1, step: 10 }, LaneCtx { n: 2, step: 20 });
    let none = BTreeSet::new();
    let set = |p: &[&str]| {
        p.iter()
            .map(|s| s.to_string())
            .collect::<BTreeSet<String>>()
    };
    let ch = |p: &[(&str, u64)]| {
        p.iter()
            .map(|(s, h)| (s.to_string(), *h))
            .collect::<Vec<_>>()
    };
    // Lane 1 writes a.rs with an edit tool (the lock) while lane 2 is in a turn and writes b.rs by a command.
    sh.turn_begin(1);
    sh.turn_begin(2);
    assert!(
        sh.turn_end(
            a,
            &ch(&[("a.rs", 5), ("b.rs", 7)]),
            &set(&["a.rs"]),
            &none,
            ""
        )
        .is_empty()
    );
    assert!(
        sh.turn_end(b, &ch(&[("a.rs", 5), ("b.rs", 7)]), &none, &none, "")
            .is_empty()
    );
    // D3: a.rs went through lane 1's lock, so it is only step 10's; b.rs was written while both were in a turn.
    assert_eq!(sh.own(10), set(&["a.rs", "b.rs"]));
    assert_eq!(sh.own(20), set(&["b.rs"]));
    // A file another lane holds at the lock is never this lane's.
    sh.turn_begin(2);
    assert!(
        sh.turn_end(b, &ch(&[("c.rs", 1)]), &none, &set(&["c.rs"]), "")
            .is_empty()
    );
    assert!(!sh.own(20).contains("c.rs"));
    // Lane 2 alone changes a.rs again (no other lane in a turn): a clash with step 10, found at the turn end.
    sh.turn_begin(2);
    let c = sh.turn_end(b, &ch(&[("a.rs", 6)]), &none, &none, "");
    assert_eq!(c.len(), 1);
    assert_eq!(
        (c[0].other_step, c[0].other_lane, c[0].by_lock),
        (10, 1, false)
    );
    // Once step 10 is done, its files changed again are no clash.
    sh.step_done(10);
    sh.turn_begin(2);
    assert!(
        sh.turn_end(b, &ch(&[("a.rs", 8)]), &set(&["a.rs"]), &none, "")
            .is_empty()
    );
    // A whole-project check waits for the lanes' turns (D2).
    sh.turn_begin(1);
    let ran = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| sh.check(|| ran.store(true, Ordering::SeqCst)));
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !ran.load(Ordering::SeqCst),
            "the check waits for lane 1's turn"
        );
        sh.turn_end(a, &[], &none, &none, "");
    });
    assert!(ran.load(Ordering::SeqCst));
}

/// Seen 2026-12-16 on the Windows PC: step 1 copied a plugin by a command while three other lanes were in a turn; all
/// four steps kept the plugin's files and the secret scan failed each on lines only step 1 wrote. A file several
/// lanes keep belongs to the lane whose own tool calls named it (or the deepest folder holding it).
#[test]
fn a_file_one_lanes_command_named_is_only_that_steps() {
    use super::lanerun::{LaneCtx, LaneShared};
    let none = BTreeSet::new();
    let set = |p: &[&str]| {
        p.iter()
            .map(|s| s.to_string())
            .collect::<BTreeSet<String>>()
    };
    let plugin = "content/plugins/qp-auth/inc/oauth-providers.php";
    let copy = r#"{"command":"cp -r E:\\src\\qp-auth E:\\www\\dirova\\content\\plugins\\qp-auth"}"#;
    let look = r#"{"command":"ls content/plugins && php -l themes/dirova/functions.php"}"#;
    for copier_first in [true, false] {
        let sh = LaneShared::default();
        let (a, b, c) = (
            LaneCtx { n: 1, step: 1 },
            LaneCtx { n: 2, step: 2 },
            LaneCtx { n: 3, step: 15 },
        );
        sh.turn_begin(1);
        sh.turn_begin(2);
        sh.turn_begin(3);
        let both = vec![
            (plugin.to_string(), 9),
            ("themes/dirova/functions.php".to_string(), 4),
        ];
        if copier_first {
            sh.turn_end(a, &both, &none, &none, copy);
            sh.turn_end(
                b,
                &both,
                &set(&["themes/dirova/functions.php"]),
                &none,
                look,
            );
        } else {
            sh.turn_end(
                b,
                &both,
                &set(&["themes/dirova/functions.php"]),
                &none,
                look,
            );
            sh.turn_end(a, &both, &none, &none, copy);
        }
        // Lane 3 named nothing of it: it keeps nothing of it either.
        sh.turn_end(
            c,
            &[(plugin.to_string(), 9), ("x.php".to_string(), 1)],
            &none,
            &none,
            "{}",
        );
        assert_eq!(sh.own(1), set(&[plugin]), "copier first: {copier_first}");
        assert_eq!(
            sh.own(2),
            set(&["themes/dirova/functions.php"]),
            "copier first: {copier_first}"
        );
        assert_eq!(sh.own(15), set(&["x.php"]), "copier first: {copier_first}");
    }
    // Nobody named it: every lane that was in a turn keeps it (as before).
    let sh = LaneShared::default();
    let (a, b) = (LaneCtx { n: 1, step: 1 }, LaneCtx { n: 2, step: 2 });
    sh.turn_begin(1);
    sh.turn_begin(2);
    sh.turn_end(a, &[("gen.txt".to_string(), 3)], &none, &none, "{}");
    sh.turn_end(b, &[("gen.txt".to_string(), 3)], &none, &none, "{}");
    assert_eq!(sh.own(1), set(&["gen.txt"]));
    assert_eq!(sh.own(2), set(&["gen.txt"]));
}

/// A step that read a file another lane then changes is told so once per change (to read it again); a step that never
/// named the file, the step that changed it and a step already done are not.
#[test]
fn a_step_that_read_a_file_another_lane_changed_is_told_once() {
    use super::lanerun::{LaneCtx, LaneShared, Note, lane_note_text, named_calls};
    let sh = LaneShared::default();
    let a = LaneCtx { n: 1, step: 10 };
    let none = BTreeSet::new();
    let read = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"C:\\proj\\src\\app.js"}}]}}"#;
    let calls = named_calls(read);
    assert!(calls.contains("app.js"), "{calls}");
    sh.heard(20, &calls);
    sh.heard(30, &named_calls(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"ls src"}}]}}"#,
    ));
    sh.turn_begin(1);
    sh.turn_end(a, &[("src/app.js".to_string(), 5)], &none, &none, "");
    assert_eq!(
        sh.take_notes(),
        vec![Note {
            step: 20,
            path: "src/app.js".into(),
            by_step: 10
        }],
        "only the step that named the file itself"
    );
    // The same content again: no second note; a new change: one more.
    sh.turn_begin(1);
    sh.turn_end(a, &[("src/app.js".to_string(), 5)], &none, &none, "");
    assert!(sh.take_notes().is_empty());
    sh.turn_begin(1);
    sh.turn_end(a, &[("src/app.js".to_string(), 6)], &none, &none, "");
    assert_eq!(sh.take_notes().len(), 1);
    // A step that left its lane hears nothing more.
    sh.step_done(20);
    sh.turn_begin(1);
    sh.turn_end(a, &[("src/app.js".to_string(), 7)], &none, &none, "");
    assert!(sh.take_notes().is_empty());
    let text = lane_note_text("4", "src/app.js");
    assert!(
        text.contains("step 4") && text.contains("src/app.js") && text.contains("Read it again")
    );
}

/// PLAN-JUDGE-CHAT step 2: words that name no lane go to the judge, which passes them on to the lane running the step
/// they are about; that lane's live session gets them while its turn runs, and the timeline has "Told step 2: ..."
/// and, after the agent's reply, "Step 2: ...".
#[test]
fn the_judge_passes_the_owners_words_to_the_lane_running_that_step() {
    let w = world();
    add_step(&w, "1", &[], "1.txt", "done");
    add_step(&w, "2", &[], "2.txt", "done");
    let controls = Arc::new(Controls::default());
    let (c, db, root, plan) = (controls.clone(), w.db.clone(), w.root.clone(), w.plan);
    let said = Arc::new(AtomicBool::new(false));
    let session2 = Arc::new(Mutex::new(String::new()));
    let s2 = session2.clone();
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            let result = call.prompt.contains("QUESTION (owner_chat)").then(|| {
                assert!(call.prompt.contains("Steps at work now"), "{}", call.prompt);
                json!({"verdict": "decided", "answer": "short names in step 2", "overturns": [],
                       "pass_on": "", "tell": [{"step": "2", "words": "keep the file name short"}], "which": ""})
                .to_string()
            });
            return AgentReply {
                cost: Some(0.0),
                result,
                ..Default::default()
            };
        }
        let Some(step) = step_of(&db, plan, call) else {
            return AgentReply::default();
        };
        if step.number == "2" && !said.swap(true, Ordering::SeqCst) {
            *s2.lock().unwrap() = call.session_id.to_string();
            c.owner_message("the second file should have a short name");
            assert!(until(|| {
                db::timeline_of_run(&db, RUN)
                    .unwrap()
                    .iter()
                    .any(|e| e.event == runjudge::TOLD_STEP_EVENT)
            }));
        }
        std::fs::write(root.join(format!("{}.txt", step.number)), "done\n").unwrap();
        ready(&db, &root, &step, call);
        AgentReply {
            ticks: 3,
            result: Some("Renamed nothing; the name 2.txt is short.".into()),
            ..Default::default()
        }
    });
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        RUN,
        "test-model",
    );
    cfg.lanes = 2;
    let report = run_plan(&w.db, w.plan, cfg, &w.env, &controls, &mut |_| {}).unwrap();

    assert_eq!(report.status, "finished", "{report:?}");
    let s2 = db::steps(&w.db, w.plan).unwrap()[1].id;
    let told = events(&w, runjudge::TOLD_STEP_EVENT);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].reason, "Told step 2: keep the file name short");
    assert_eq!(told[0].step_id, Some(s2));
    // Step 2's own live session got the words as a message while it worked; no other session did.
    let session = session2.lock().unwrap().clone();
    let sent: Vec<_> = w
        .env
        .sent()
        .into_iter()
        .filter(|(_, t)| t.contains("keep the file name short"))
        .collect();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, session);
    let did = events(&w, runjudge::STEP_DID_EVENT);
    assert_eq!(did.len(), 1, "{did:?}");
    assert_eq!(
        did[0].reason,
        "Step 2: Renamed nothing; the name 2.txt is short."
    );
}

/// PLAN-JUDGE-CHAT step 5: words for a step's agent sent to the run's own controls (the judge tab, a saved rule)
/// reach every lane at work, none at rest; with no lane at work they are not kept.
#[test]
fn words_told_to_the_run_reach_the_lanes_at_work() {
    use super::lanerun::told_to_lanes;
    use crate::plan::turn::Controls;
    let w = world();
    let s = db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: "1".into(),
            title: "A".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let run = Controls::default();
    let ctl = [Controls::default(), Controls::default()];
    run.tell_agent("(Jagnar: the owner's words for step 1: use EUR)");
    told_to_lanes(&run, &ctl, &[None, Some(s.clone())]);
    assert!(ctl[0].take_told().is_empty());
    assert_eq!(
        ctl[1].take_told(),
        vec!["(Jagnar: the owner's words for step 1: use EUR)".to_string()]
    );
    assert_eq!(run.told_waiting(), 0);
    run.tell_agent("later");
    told_to_lanes(&run, &ctl, &[None, None]);
    assert_eq!((run.told_waiting(), ctl[1].told_waiting()), (0, 0));
}
