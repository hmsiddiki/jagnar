//! Lanes plan step 5: a split step's pieces run in fresh small sessions of their own, then the step's own session goes
//! on with their reports, combines and is checked as before. Scripted agents and the fake clock, in a temp folder.

use super::*;
use crate::plan::runner::fake::{AgentCall, AgentReply, FakeEnv};
use crate::plan::v2::db::{NewStep, Status};
use crate::plan::v2::pieces;
use crate::plan::v2::tools::RunTools;
use std::sync::{Arc, Mutex};

const RUN: &str = "run-pieces-1";

struct W {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
    step: i64,
    env: FakeEnv,
}

fn w() -> W {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::write(root.join("README.txt"), "A test project.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Test plan").unwrap().id;
    let s = db::step_add(
        &db,
        plan,
        &NewStep {
            number: "1".into(),
            title: "Big test step".into(),
            goal: "write a.txt, b.txt and c.txt, then 1.txt".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db::check_add(
        &db,
        plan,
        Some(s.id),
        "file",
        &json!({"path": "1.txt", "contains": "done"}),
    )
    .unwrap();
    W {
        _dir: dir,
        root,
        db,
        plan,
        step: s.id,
        env: FakeEnv::new(),
    }
}

/// The piece a session is for, read from its title ("Step 1 · piece 2/3: ..."); None for the step's own session.
fn piece_of(call: &AgentCall) -> Option<i64> {
    let t = call.title?;
    let rest = t.split(" · piece ").nth(1)?;
    rest.split('/').next()?.parse().ok()
}

/// What one turn of a session did: the session, its piece (None: the step's own), its model and its prompt.
type Seen = Arc<Mutex<Vec<(String, Option<i64>, String, String)>>>;

/// The agents: `step` for the step's own session, `piece` for a piece's (given its number); read-only turns answer
/// nothing. `cost` is what each turn of a piece costs.
fn script(
    w: &W,
    seen: &Seen,
    piece_cost: f64,
    step: impl Fn(&AgentCall, &Path, &RunTools) + Send + Sync + 'static,
    piece: impl Fn(i64, &AgentCall, &Path, &RunTools) -> bool + Send + Sync + 'static,
) {
    let (db, root, sid, seen) = (w.db.clone(), w.root.clone(), w.step, seen.clone());
    w.env.set_agent(move |call| {
        if call.mode == "plan" {
            return AgentReply {
                cost: Some(0.0),
                ..Default::default()
            };
        }
        let n = piece_of(call);
        seen.lock().unwrap().push((
            call.session_id.to_string(),
            n,
            call.model.to_string(),
            call.prompt.to_string(),
        ));
        let t = RunTools::new(db.clone(), &root, RUN, sid, call.session_id).unwrap();
        match n {
            Some(n) => {
                let t = t.for_piece(n);
                if !piece(n, call, &root, &t) {
                    return AgentReply {
                        cost: Some(piece_cost),
                        result: Some("Gave up.".into()),
                        ..Default::default()
                    };
                }
                AgentReply {
                    cost: Some(piece_cost),
                    ..Default::default()
                }
            }
            None => {
                step(call, &root, &t);
                AgentReply::default()
            }
        }
    });
}

/// Three pieces: piece 1 needs piece 3, piece 2 suggests a small model.
fn split(t: &RunTools) {
    let a = t
        .run_tool(
            "pieces_plan",
            &json!({"pieces": [
                {"number": 1, "title": "Write a", "files": ["a.txt"], "needs": [3]},
                {"number": 2, "title": "Write b", "files": ["b.txt"], "model": "small-model"},
                {"number": 3, "title": "Write c", "files": ["c.txt"]},
            ]}),
        )
        .unwrap();
    assert!(a.contains("End your turn now"), "{a}");
}

fn ready(t: &RunTools) {
    t.run_tool(
        "step_ready",
        &json!({"summary": "combined", "claims": [{"claim": "1.txt says done", "proof": "check"}]}),
    )
    .unwrap();
}

/// A piece writes its file and reports it.
fn do_piece(n: i64, _: &AgentCall, root: &Path, t: &RunTools) -> bool {
    let name = ["a", "b", "c"][(n - 1) as usize];
    std::fs::write(root.join(format!("{name}.txt")), "piece\n").unwrap();
    t.run_tool(
        "piece_done",
        &json!({"changed": format!("{name}.txt written"), "interfaces": "none", "left": "nothing"}),
    )
    .unwrap();
    true
}

/// The step's agent: splits on its first turn; when the reports come, combines and calls step_ready.
fn step_agent(call: &AgentCall, root: &Path, t: &RunTools) {
    if call.prompt.contains("Their reports:") {
        std::fs::write(root.join("1.txt"), "done\n").unwrap();
        ready(t);
    } else {
        split(t);
    }
}

fn run_with(w: &W, id: &str, controls: &Controls, budget: f64) -> RunReport {
    let mut cfg = RunConfig::new(
        &w.root,
        &w.root.join("jagnar.db"),
        Path::new("/bin/jagnar"),
        id,
        "step-model",
    );
    cfg.budget_usd = budget;
    run_plan(&w.db, w.plan, cfg, &w.env, controls, &mut |_| {}).unwrap()
}

fn events(w: &W, name: &str) -> Vec<db::Event> {
    db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == name)
        .collect()
}

fn pieces_ran(seen: &Seen) -> Vec<i64> {
    seen.lock().unwrap().iter().filter_map(|s| s.1).collect()
}

fn state_of(w: &W, n: i64) -> String {
    pieces::of_step(&w.db, w.step)
        .unwrap()
        .into_iter()
        .find(|p| p.number == n)
        .unwrap()
        .state
}

#[test]
fn a_three_piece_step_runs_each_piece_in_its_own_session_then_its_own_session_combines_and_it_is_done()
 {
    let w = w();
    let seen: Seen = Arc::default();
    script(&w, &seen, 0.05, step_agent, do_piece);
    let report = run_with(&w, RUN, &Controls::default(), 0.0);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(report.done, vec!["1"]);
    let turns = seen.lock().unwrap().clone();
    // The step's session, three piece sessions (needs first: 2, then 3, then 1, which needs 3), the step's session.
    assert_eq!(pieces_ran(&seen), vec![2, 3, 1], "{turns:?}");
    assert_eq!(turns.len(), 5);
    assert_eq!(turns[0].1, None);
    assert_eq!(turns[4].1, None);
    assert_eq!(turns[4].0, turns[0].0, "the step's own session is resumed");
    let piece_sessions: Vec<&String> = turns[1..4].iter().map(|t| &t.0).collect();
    for s in &piece_sessions {
        assert_ne!(*s, &turns[0].0, "each piece has a fresh session");
    }
    assert_eq!(
        piece_sessions
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    // The piece's model: its suggestion, else the step's.
    assert_eq!(turns[1].2, "small-model");
    assert_eq!(turns[2].2, "step-model");
    // The brief is the piece's entry and the index pointer, not the step's packet or the size rule.
    let brief = &turns[3].3;
    assert!(brief.contains("piece 1 of 3: Write a"), "{brief}");
    assert!(brief.contains("Files of this piece: a.txt"), "{brief}");
    assert!(
        brief.contains("piece 3: Write c: Changed: c.txt written"),
        "{brief}"
    );
    assert!(brief.contains("index_get"), "{brief}");
    assert!(brief.contains("piece_done"), "{brief}");
    assert!(!brief.contains(&pieces::size_rule()), "{brief}");
    // The step's session goes on with every report.
    let back = &turns[4].3;
    for name in ["a", "b", "c"] {
        assert!(
            back.contains(&format!("Changed: {name}.txt written")),
            "{back}"
        );
    }
    for n in 1..=3 {
        assert_eq!(state_of(&w, n), pieces::DONE);
    }
    assert_eq!(events(&w, pieces::STARTED_EVENT).len(), 3);
    assert_eq!(events(&w, pieces::DONE_EVENT).len(), 3);
    assert!(events(&w, pieces::FAILED_EVENT).is_empty());
    // The pieces' turns are the step's attempts, marked with their piece, and their cost counts in the run.
    let a = db::attempts(&w.db, w.step).unwrap();
    let marked: Vec<(i64, String)> = a.iter().map(|a| (a.piece, a.outcome.clone())).collect();
    assert_eq!(
        marked,
        vec![
            (0, "pieces".into()),
            (2, "piece_done".into()),
            (3, "piece_done".into()),
            (1, "piece_done".into()),
            (0, "done".into()),
        ]
    );
    assert!(
        a.iter()
            .filter(|a| a.piece > 0)
            .all(|a| (a.cost - 0.05).abs() < 1e-9)
    );
    assert!(
        a.iter()
            .filter(|a| a.piece > 0)
            .all(|a| a.usage.input_tokens == 1000)
    );
    assert!(report.cost_usd >= 0.15, "{report:?}");
    // The step's own tries are counted without the pieces'.
    assert_eq!(db::own_attempts(&w.db, w.step).unwrap()[1].try_no, 2);
    // Each piece session is closed when its piece ends.
    let stopped = w.env.stopped();
    for s in piece_sessions {
        assert!(stopped.contains(s), "{stopped:?}");
    }
    // The index's piece reports hold them.
    let ix = crate::plan::v2::index::get(&w.db, w.plan, "pieces", "1").unwrap();
    assert!(
        ix.contains("step 1, piece 2: Write b [done] Changed: b.txt written"),
        "{ix}"
    );
}

#[test]
fn a_failed_piece_goes_back_to_the_step_agent_which_runs_it_again() {
    let w = w();
    let seen: Seen = Arc::default();
    let tries = Arc::new(Mutex::new(0u32));
    let t2 = tries.clone();
    script(
        &w,
        &seen,
        0.01,
        |call, root, t| {
            if call.prompt.contains("Their reports:") {
                std::fs::write(root.join("1.txt"), "done\n").unwrap();
                ready(t);
            } else if call
                .prompt
                .contains("failed: its session ended without piece_done")
            {
                // The step's agent decides to run the failed piece again.
                let a = t
                    .run_tool(
                        "pieces_plan",
                        &json!({"pieces": [
                            {"number": 1, "title": "Write a", "files": ["a.txt"], "needs": [3]},
                            {"number": 2, "title": "Write b again", "files": ["b.txt"]},
                            {"number": 3, "title": "Write c", "files": ["c.txt"]},
                        ]}),
                    )
                    .unwrap();
                assert!(!a.contains("had started"), "{a}");
            } else {
                split(t);
            }
        },
        move |n, call, root, t| {
            if n == 2 {
                let mut k = t2.lock().unwrap();
                *k += 1;
                if *k == 1 {
                    return false; // ends without its report
                }
            }
            do_piece(n, call, root, t)
        },
    );
    let report = run_with(&w, RUN, &Controls::default(), 0.0);

    assert_eq!(report.status, "finished", "{report:?}");
    assert_eq!(*tries.lock().unwrap(), 2);
    // Piece 2 failed and went back; the step's agent wrote it again; it ran, then 3 and 1.
    assert_eq!(pieces_ran(&seen), vec![2, 2, 3, 1]);
    let failed = events(&w, pieces::FAILED_EVENT);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].data["piece"], 2);
    let turns = seen.lock().unwrap().clone();
    let told = &turns[2];
    assert_eq!(told.1, None);
    assert_eq!(told.0, turns[0].0, "back to the step's own session");
    assert!(
        told.3.contains("Piece 2 of step 1 (Write b) failed"),
        "{}",
        told.3
    );
    assert!(told.3.contains("pieces_plan"), "{}", told.3);
    assert_eq!(state_of(&w, 2), pieces::DONE);
    let p2 = pieces::of_step(&w.db, w.step).unwrap();
    assert_eq!(p2[1].title, "Write b again");
}

#[test]
fn the_budget_is_checked_before_each_piece_and_stops_the_run_between_pieces() {
    let w = w();
    let seen: Seen = Arc::default();
    script(&w, &seen, 1.0, step_agent, do_piece);
    let report = run_with(&w, RUN, &Controls::default(), 1.5);

    assert_eq!(report.status, "stopped", "{report:?}");
    assert_eq!(report.budget_reached, Some(1.5));
    assert!(
        report.message.contains("before piece 1 of step 1"),
        "{}",
        report.message
    );
    assert_eq!(pieces_ran(&seen), vec![2, 3]);
    assert_eq!(state_of(&w, 1), pieces::PLANNED);
    assert_eq!(db::step_get(&w.db, w.step).unwrap().status, Status::Open);
    assert_eq!(events(&w, "budget_reached").len(), 1);
    let told = w
        .env
        .inbox_by_key(&crate::plan::v2::run::budget_key(w.plan))
        .unwrap()
        .expect("the owner hears it");
    assert_eq!(told.kind_of, "problem");
    assert!(
        told.text.contains("before piece 1 of step 1"),
        "{}",
        told.text
    );
}

#[test]
fn a_stop_during_a_piece_leaves_it_unfinished_and_the_next_run_goes_on_from_it_in_the_steps_own_session()
 {
    let w = w();
    let seen: Seen = Arc::default();
    let controls = Arc::new(Controls::default());
    let cc = controls.clone();
    let stopped_once = Arc::new(Mutex::new(false));
    let so = stopped_once.clone();
    script(&w, &seen, 0.01, step_agent, move |n, call, root, t| {
        if n == 3 && !*so.lock().unwrap() {
            *so.lock().unwrap() = true;
            cc.stop();
            return true;
        }
        do_piece(n, call, root, t)
    });
    let first = run_with(&w, RUN, &controls, 0.0);
    assert_eq!(first.status, "stopped", "{first:?}");
    assert_eq!(first.message, "Stopped by you.");
    assert_eq!(state_of(&w, 2), pieces::DONE);
    assert_eq!(state_of(&w, 3), pieces::RUNNING, "cut, not failed");
    assert_eq!(state_of(&w, 1), pieces::PLANNED);
    assert!(
        events(&w, NOTE_EVENT).is_empty(),
        "the idle step session is asked for no note"
    );
    let step_session = seen.lock().unwrap()[0].0.clone();

    let second = run_with(&w, "run-pieces-2", &Controls::default(), 0.0);
    assert_eq!(second.status, "finished", "{second:?}");
    // Piece 2 ran once; 3 ran again (a fresh session told it was cut), then 1; then the step's own session.
    assert_eq!(pieces_ran(&seen), vec![2, 3, 3, 1]);
    let turns = seen.lock().unwrap().clone();
    let again = turns.iter().filter(|t| t.1 == Some(3)).nth(1).unwrap();
    assert!(
        again.3.contains("cut off by a Stop or a Pause"),
        "{}",
        again.3
    );
    let last = turns.last().unwrap();
    assert_eq!(last.1, None);
    assert_eq!(last.0, step_session, "the step's own session goes on");
    assert!(
        last.3.contains("was stopped while its pieces ran"),
        "{}",
        last.3
    );
    assert!(last.3.contains("Their reports:"), "{}", last.3);
    for n in 1..=3 {
        assert_eq!(state_of(&w, n), pieces::DONE);
    }
}

#[test]
fn a_piece_session_has_only_its_own_tools() {
    let w = w();
    let t = RunTools::new(w.db.clone(), &w.root, RUN, w.step, "s1")
        .unwrap()
        .for_piece(1);
    let e = t
        .run_tool("step_ready", &json!({"summary": "x"}))
        .unwrap_err();
    assert!(e.contains("not for a piece's session"), "{e}");
    let e = t
        .run_tool("piece_done", &json!({"changed": "x"}))
        .unwrap_err();
    assert!(e.contains("not one of this step's pieces"), "{e}");
    let names: Vec<String> = crate::plan::v2::tools::piece_definitions()
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"piece_done".to_string()));
    assert!(!names.contains(&"step_ready".to_string()));
    assert!(!names.contains(&"pieces_plan".to_string()));
    // The step's own session has no piece_done.
    let own = RunTools::new(w.db.clone(), &w.root, RUN, w.step, "s1").unwrap();
    assert!(
        own.run_tool("piece_done", &json!({"changed": "x"}))
            .is_err()
    );
    let entry = crate::plan::v2::tools::piece_entry(
        Path::new("/bin/jagnar"),
        &w.root,
        Path::new("/d/jagnar.db"),
        RUN,
        w.step,
        2,
    );
    let args = entry["args"].as_array().unwrap();
    assert_eq!(args[args.len() - 2], "--piece");
    assert_eq!(args[args.len() - 1], "2");
}
