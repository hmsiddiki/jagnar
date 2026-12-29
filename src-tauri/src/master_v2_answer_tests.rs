//! PLAN-RUNNER-V2 29b: runner v2's cards answered through the master. No model runs here: the answers that need one
//! (the owner's own words) are covered in blockers_tests.rs and change_tests.rs; here the master's command reaches
//! the same functions, keeps to its project and keeps the Inbox in step.

use super::super::{Master, Streams};
use crate::inbox::{self, BLOCKER_KEY_PREFIX, CHANGE_KEY_PREFIX};
use crate::plan::v2::{blockers, change, db as v2db, import};
use crate::sink::Sink;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

const PLAN: &str = "## Work\n\n- [ ] **1. Make the page**\n  - Write page.txt.\n\n- [ ] **2. Make the form**\n  - Write form.txt.\n";

struct World {
    _data: tempfile::TempDir,
    _project: tempfile::TempDir,
    m: Arc<Master>,
    pid: String,
    plan: i64,
}

fn world() -> World {
    let data = tempfile::tempdir().unwrap();
    let m = Master::open(data.path()).unwrap().shared();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("PLAN.md"), PLAN).unwrap();
    let p = crate::projects::add(&m.db, &project.path().to_string_lossy()).unwrap();
    let plan = import::import_v1(&m.db, &p.id, "PLAN.md", PLAN, None).unwrap();
    World {
        _data: data,
        _project: project,
        m,
        pid: p.id,
        plan: plan.id,
    }
}

fn call(w: &World, cmd: &str, args: Value) -> Result<Value, String> {
    let streams: Streams = &|_: &str| Sink::new(|_: Value| true);
    w.m.dispatch(cmd, &args, streams, &Mutex::new(HashSet::new()))
}

fn step(w: &World, n: &str) -> v2db::Step {
    v2db::steps(&w.m.db, w.plan)
        .unwrap()
        .into_iter()
        .find(|s| s.number == n)
        .unwrap()
}

/// A grant blocker on step 1, with its Inbox item.
fn grant_blocker(w: &World) -> v2db::Blocker {
    let r = blockers::Raise {
        kind: "grant".into(),
        need: "write outside the project".into(),
        tried: "the gate refused it".into(),
        detail: json!({"target": "/tmp/out", "action": "write"}),
        by: "agent".into(),
    };
    let b = blockers::raise(&w.m.db, &step(w, "1"), Some("run-1"), &r).unwrap();
    assert!(
        blockers::sync(&w.m.db, &w.m.db, w.plan, Some("run-1"))
            .unwrap()
            .is_empty()
    );
    b
}

fn item(w: &World, key: &str) -> Option<inbox::InboxItem> {
    inbox::list(&w.m.db)
        .unwrap()
        .into_iter()
        .find(|i| i.key.as_deref() == Some(key) && i.status == "open")
}

#[test]
fn a_blocker_answer_picked_through_the_master_becomes_its_card_and_the_confirm_applies_it() {
    let w = world();
    let b = grant_blocker(&w);
    let key = format!("{BLOCKER_KEY_PREFIX}{}", b.id);
    assert!(item(&w, &key).is_some(), "the blocker has its Inbox item");

    // "grant for the plan" (the second offered answer): its card, nothing applied yet.
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "choose", "index": 1}),
    )
    .unwrap();
    assert_eq!(r["kind"], "card", "{r}");
    assert!(r["text"].as_str().unwrap().ends_with("Confirm?"));
    assert_eq!(v2db::blocker_get(&w.m.db, b.id).unwrap().status, "open");
    let shown = item(&w, &key).expect("the item stays, with the card");
    assert!(shown.text.contains("Confirm?"), "{}", shown.text);

    // Confirmed: applied, the blocker resolved and its item gone.
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "confirm"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "resolved", "{r}");
    assert_eq!(v2db::blocker_get(&w.m.db, b.id).unwrap().status, "resolved");
    assert!(item(&w, &key).is_none());
    // Answered once: a second confirm is refused, nothing more happens.
    assert!(
        call(
            &w,
            "plan_run_v2_answer",
            json!({"projectId": w.pid, "blockerId": b.id, "act": "confirm"})
        )
        .is_err()
    );
}

#[test]
fn an_answer_that_needs_words_asks_for_them_and_an_empty_secret_is_asked_again() {
    let w = world();
    let r = blockers::Raise {
        kind: "stuck".into(),
        need: "the page will not build".into(),
        tried: "three attempts".into(),
        detail: json!({}),
        by: "runner".into(),
    };
    let b = blockers::raise(&w.m.db, &step(&w, "1"), Some("run-1"), &r).unwrap();
    let offered = blockers::answers("stuck", &json!({}));
    let note = offered
        .iter()
        .position(|(_, words)| words.contains("note"))
        .expect("stuck offers a note");
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "choose", "index": note}),
    )
    .unwrap();
    assert_eq!(r["kind"], "ask", "{r}");
    assert_eq!(
        v2db::blocker_get(&w.m.db, b.id).unwrap().pending,
        Value::Null,
        "nothing waits for a confirm"
    );

    let r = blockers::Raise {
        kind: "secret".into(),
        need: "the shop's API key".into(),
        tried: "none in the project".into(),
        detail: json!({"name": "SHOP_API_KEY"}),
        by: "agent".into(),
    };
    let s = blockers::raise(&w.m.db, &step(&w, "2"), Some("run-1"), &r).unwrap();
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": s.id, "act": "secret", "value": ""}),
    )
    .unwrap();
    assert_eq!(r["kind"], "ask", "{r}");
    assert_eq!(v2db::blocker_get(&w.m.db, s.id).unwrap().status, "open");
}

#[test]
fn a_plan_change_is_confirmed_or_left_through_the_master() {
    let w = world();
    let drop = |n: &str| {
        let c = change::propose_edits(
            &w.m.db,
            w.plan,
            Some("run-1"),
            "doctor",
            "not needed",
            vec![change::Edit::DropStep { step: n.into() }],
        )
        .unwrap();
        assert!(
            change::sync(&w.m.db, &w.m.db, w.plan, Some("run-1"))
                .unwrap()
                .is_empty()
        );
        c
    };
    let left = drop("2");
    let key = format!("{CHANGE_KEY_PREFIX}{}", left.id);
    assert!(item(&w, &key).is_some());
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "changeId": left.id, "act": "leave"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "left", "{r}");
    assert_eq!(change::get(&w.m.db, left.id).unwrap().status, "declined");
    assert!(item(&w, &key).is_none());
    assert_ne!(step(&w, "2").status, v2db::Status::Dropped);

    let applied = drop("2");
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "changeId": applied.id, "act": "confirm"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "applied", "{r}");
    assert_eq!(change::get(&w.m.db, applied.id).unwrap().status, "applied");
    assert!(item(&w, &format!("{CHANGE_KEY_PREFIX}{}", applied.id)).is_none());
}

#[test]
fn a_plain_inbox_answer_on_a_v2_card_is_refused_and_leaves_it_open() {
    let w = world();
    let b = grant_blocker(&w);
    let key = format!("{BLOCKER_KEY_PREFIX}{}", b.id);
    let it = item(&w, &key).unwrap();
    for args in [
        json!({"id": it.id, "answer": {"choice": "yes"}}),
        json!({"key": key, "answer": {"choice": "yes"}}),
    ] {
        let err = call(&w, "inbox_answer", args).unwrap_err();
        assert!(err.contains("plan run's card"), "{err}");
    }
    assert!(item(&w, &key).is_some(), "still open");
    assert_eq!(v2db::blocker_get(&w.m.db, b.id).unwrap().status, "open");
}

#[test]
fn a_card_of_another_project_is_not_answered_here() {
    let w = world();
    let b = grant_blocker(&w);
    let other = tempfile::tempdir().unwrap();
    let o = crate::projects::add(&w.m.db, &other.path().to_string_lossy()).unwrap();
    let err = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": o.id, "blockerId": b.id, "act": "choose", "index": 0}),
    )
    .unwrap_err();
    assert!(err.contains("not in this project"), "{err}");
    assert_eq!(
        v2db::blocker_get(&w.m.db, b.id).unwrap().pending,
        Value::Null
    );
}

/// STABLE-FLOWS 0.1.86 (Mac): the owner's own words in an Inbox item went to the step's chat, which settled the fruit
/// question and reopened the step, but the run that had ended waiting never started again (only a plain answer did).
/// After the chat, the run goes on once the chat lets go of the project's run handle.
#[test]
fn after_a_chat_settles_its_blocker_the_run_goes_on_once_the_chat_lets_go() {
    let w = world();
    let kept = w.m.dir.join("run-starts");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(
        kept.join(format!("{}.json", w.pid)),
        json!({"file": "PLAN.md", "resume": {"step": "2"}}).to_string(),
    )
    .unwrap();
    // The chat still holds the run handle: going on waits.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    w.m.runs
        .start_run(&w.pid, w.m.watchers.clone(), move |_| {
            let _ = rx.recv();
            Err("chat ended".into())
        })
        .unwrap();
    let h =
        w.m.v2_go_on_after_chat(w.pid.clone(), "PLAN.md".into())
            .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(!h.is_finished(), "never starts beside the chat");
    tx.send(()).unwrap();
    let out = h.join().unwrap().expect("tried once the chat let go");
    // It tried the plan's kept start (here with no agent set up, so it says it could not and how to go on).
    assert!(out.get("goesOn").is_some(), "{out}");
    if out["goesOn"] == false {
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .contains("start it again from the plan"),
            "{out}"
        );
    }
}

/// STABLE-FLOWS step 42 (Mac): the fruit answer came after the run wrote `run_ended` but while it still ran its retro
/// and proposals; the run handle was busy, so nothing went on ("the run picks it up itself") and the run never did:
/// step 4 stayed open and step 5 never ran. An answer while a run is going looks again once the run lets go.
#[test]
fn an_answer_while_the_run_is_ending_goes_on_once_the_run_lets_go_if_its_step_is_still_open() {
    let w = world();
    let kept = w.m.dir.join("run-starts");
    std::fs::create_dir_all(&kept).unwrap();
    // Jagnar's own agent, which every machine has: with Claude Code the start is refused where `claude` is not
    // installed (CI), the step stays open and the run never goes on.
    std::fs::write(
        kept.join(format!("{}.json", w.pid)),
        json!({"file": "PLAN.md", "provider": "jagnar", "resume": {"step": "2"}}).to_string(),
    )
    .unwrap();
    let b = grant_blocker(&w);
    // The ending run still holds the project's run handle.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    w.m.runs
        .start_run(&w.pid, w.m.watchers.clone(), move |_| {
            let _ = rx.recv();
            Err("run ended".into())
        })
        .unwrap();
    call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "choose", "index": 0}),
    )
    .unwrap();
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "confirm"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "resolved", "{r}");
    assert_eq!(r["goesOn"], "when the run lets go", "{r}");
    assert_eq!(
        step(&w, "1").status,
        v2db::Status::Open,
        "reopened, not taken up yet"
    );
    tx.send(()).unwrap();
    // Once the ending run lets go, the run starts again and takes the step up (here with no agent set up, so the step
    // is set aside again at once).
    let mut waited = 0;
    while step(&w, "1").status == v2db::Status::Open || w.m.runs.busy(&w.pid) {
        assert!(waited < 1500, "the run never went on");
        std::thread::sleep(std::time::Duration::from_millis(20));
        waited += 1;
    }

    // The waiting itself (in a fresh world, so that waiter's own try is out of the way): the step still open once the
    // handle is free, the run is tried from the kept start.
    let w = world();
    std::fs::create_dir_all(w.m.dir.join("run-starts")).unwrap();
    std::fs::write(
        w.m.dir.join("run-starts").join(format!("{}.json", w.pid)),
        json!({"file": "PLAN.md", "resume": {"step": "2"}}).to_string(),
    )
    .unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    w.m.runs
        .start_run(&w.pid, w.m.watchers.clone(), move |_| {
            let _ = rx.recv();
            Err("run ended".into())
        })
        .unwrap();
    let one = step(&w, "1").id;
    let h =
        w.m.v2_go_on_when_free(w.pid.clone(), "PLAN.md".into(), Some(Some(one)))
            .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!h.is_finished(), "never starts beside the ending run");
    tx.send(()).unwrap();
    let out = h.join().unwrap().expect("its step was still open: tried");
    assert!(out.get("goesOn").is_some(), "{out}");
    while w.m.runs.busy(&w.pid) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // A step the run took up itself needs nothing more.
    v2db::step_set_status(&w.m.db, one, v2db::Status::Done).unwrap();
    let h =
        w.m.v2_go_on_when_free(w.pid.clone(), "PLAN.md".into(), Some(Some(one)))
            .unwrap();
    assert!(
        h.join().unwrap().is_none(),
        "its step was done: nothing tried"
    );
    // A plan change with no step: any open step of the plan goes on (step 2 here; the run tried above set it aside).
    v2db::step_set_status(&w.m.db, step(&w, "2").id, v2db::Status::Open).unwrap();
    let h =
        w.m.v2_go_on_when_free(w.pid.clone(), "PLAN.md".into(), Some(None))
            .unwrap();
    assert!(h.join().unwrap().is_some(), "step 2 is open: tried");
}

// --- step 29c: the blocker's chat through the master (its work is covered in plan/v2/start_tests.rs) -----------------

#[test]
fn the_chat_keeps_to_its_project_and_never_works_beside_a_run() {
    let w = world();
    let b = grant_blocker(&w);
    let other = tempfile::tempdir().unwrap();
    let o = crate::projects::add(&w.m.db, &other.path().to_string_lossy()).unwrap();
    let err = call(
        &w,
        "plan_run_v2_chat",
        json!({"projectId": o.id, "blockerId": b.id, "words": "hello"}),
    )
    .unwrap_err();
    assert!(err.contains("not in this project"), "{err}");

    // No plan was ever started on this computer: the chat does not know which agent to use.
    let err = call(
        &w,
        "plan_run_v2_chat",
        json!({"projectId": w.pid, "blockerId": b.id, "doHere": true}),
    )
    .unwrap_err();
    assert!(err.contains("has not run a plan yet"), "{err}");

    // A run is going on in the project: "do it here" waits for it.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    w.m.runs
        .start_run(&w.pid, w.m.watchers.clone(), move |_| {
            let _ = rx.recv();
            Err("ended".into())
        })
        .unwrap();
    let err = call(
        &w,
        "plan_run_v2_chat",
        json!({"projectId": w.pid, "blockerId": b.id, "doHere": true}),
    )
    .unwrap_err();
    assert!(err.contains("once it ends"), "{err}");
    tx.send(()).unwrap();
    assert_eq!(v2db::blocker_get(&w.m.db, b.id).unwrap().status, "open");
}

/// Found before the Mac live proof (step 31): with runner v2 on, a Markdown plan was imported only when its run started,
/// so the window's start form (shown only for a v2 plan) never showed before the first run and that run went without
/// one. Asking for the start form now imports the plan; with the setting off, nothing is imported.
#[test]
fn with_runner_v2_on_the_start_form_imports_a_new_markdown_plan_so_the_form_shows_before_the_first_run()
 {
    let w = world();
    std::fs::write(w._project.path().join("NEW-PLAN.md"), PLAN).unwrap();
    let args = json!({"projectId": w.pid, "file": "NEW-PLAN.md"});
    let mut off_setting = serde_json::Map::new();
    off_setting.insert(crate::plan::v2::run::SETTING.into(), json!(false));
    crate::settings::set_many(&w.m.db, &off_setting).unwrap();
    let off = call(&w, "plan_run_start_form", args.clone()).unwrap();
    assert_eq!(
        off["plan"], false,
        "runner v2 off: the plan stays a v1 plan"
    );
    assert!(
        v2db::plan_find(&w.m.db, &w.pid, "NEW-PLAN.md")
            .unwrap()
            .is_none()
    );

    let mut on = serde_json::Map::new();
    on.insert(crate::plan::v2::run::SETTING.into(), json!(true));
    crate::settings::set_many(&w.m.db, &on).unwrap();
    let r = call(&w, "plan_run_start_form", args.clone()).unwrap();
    assert_eq!(r["plan"], true, "{r}");
    let plan = v2db::plan_find(&w.m.db, &w.pid, "NEW-PLAN.md")
        .unwrap()
        .unwrap();
    assert_eq!(v2db::steps(&w.m.db, plan.id).unwrap().len(), 2);
    // Asked again, it is the same plan, not a second import.
    call(&w, "plan_run_start_form", args.clone()).unwrap();
    assert_eq!(
        v2db::plan_find(&w.m.db, &w.pid, "NEW-PLAN.md")
            .unwrap()
            .unwrap()
            .id,
        plan.id
    );
    // Switched off again (the v1 runner, kept one release since step 33): the imported plan is no v2 plan to the
    // window either, so it offers v1's check and not a form the v1 run would not read.
    crate::settings::set_many(&w.m.db, &off_setting).unwrap();
    let back = call(&w, "plan_run_start_form", args.clone()).unwrap();
    assert_eq!(back["plan"], false, "{back}");
    crate::settings::set_many(&w.m.db, &on).unwrap();

    // A file that is not there is no plan, and no error.
    let none = call(
        &w,
        "plan_run_start_form",
        json!({"projectId": w.pid, "file": "GONE.md"}),
    )
    .unwrap();
    assert_eq!(none["plan"], false);
}

#[test]
fn a_settled_blocker_of_a_run_that_ended_waiting_goes_on_with_the_plans_kept_start() {
    // Found in the Windows live proof (step 32): the run ended waiting with only the blocked step left; the owner's
    // confirm reopened it, but nothing started the run again, so the card's "and run step 12 again" never happened.
    let w = world();
    assert!(
        w.m.v2_go_on(&w.pid, "PLAN.md").is_none(),
        "no kept start: nothing to go on with"
    );
    let kept = w.m.dir.join("run-starts");
    std::fs::create_dir_all(&kept).unwrap();
    let file = kept.join(format!("{}.json", w.pid));
    std::fs::write(
        &file,
        json!({"file": "OTHER-PLAN.md", "resume": {"step": "3"}}).to_string(),
    )
    .unwrap();
    assert!(
        w.m.v2_go_on(&w.pid, "PLAN.md").is_none(),
        "the kept start is another plan's"
    );
    std::fs::write(
        &file,
        json!({"file": "docs/PLAN.md", "resume": {"step": "3"}, "options": {"budgetUsd": 2}})
            .to_string(),
    )
    .unwrap();
    let start =
        w.m.v2_go_on(&w.pid, "docs\\PLAN.md")
            .expect("this plan's kept start, whatever the slashes");
    assert_eq!(start["resume"], Value::Null, "from its first open step");
    assert_eq!(
        start["options"]["budgetUsd"], 2,
        "with the window's settings"
    );

    // A confirm without a kept start settles the blocker and says nothing about going on.
    std::fs::remove_file(&file).unwrap();
    let b = grant_blocker(&w);
    call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "choose", "index": 0}),
    )
    .unwrap();
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "confirm"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "resolved", "{r}");
    assert!(r.get("goesOn").is_none(), "{r}");
}

/// Zorin 2026-12-10 (b9-py-dates, F20): run 1 worked on a copy and ended with step 1 set aside on a decision. The
/// owner's answer wrote the plan's view to the real project's PLAN.md (and kept that text's hash as the view's), so
/// the run that went on in the copy found the copy's PLAN.md "changed outside Jagnar". While a copy holds the plan's
/// unfinished work, the view an answer writes is the copy's, and the real project is not touched.
#[test]
fn a_decision_answered_after_a_copy_run_is_written_to_the_copys_plan_not_the_projects() {
    use crate::plan::v2::view;
    let data = tempfile::tempdir().unwrap();
    let m = Master::open(data.path()).unwrap().shared();
    let holder = tempfile::tempdir().unwrap();
    let real = holder.path().canonicalize().unwrap().join("dates");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("PLAN.md"), PLAN).unwrap();
    let p = crate::projects::add(&m.db, &real.to_string_lossy()).unwrap();
    let plan = import::import_v1(&m.db, &p.id, "PLAN.md", PLAN, None).unwrap();
    view::write(&m.db, plan.id, &real.join("PLAN.md"), None).unwrap();
    let real_before = std::fs::read_to_string(real.join("PLAN.md")).unwrap();

    // Run 1 worked on a copy, kept with the step set aside; its views went to the copy's plan file.
    let copy_id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &copy_id, &[]).unwrap();
    let copy = std::path::PathBuf::from(&st.copy);
    crate::runs::save(
        &m.db,
        &p.id,
        "run-1",
        "PLAN.md",
        "done",
        &json!({"options": {"copyFirst": true, "copyId": copy_id}}).to_string(),
    )
    .unwrap();
    view::write(&m.db, plan.id, &copy.join("PLAN.md"), Some("run-1")).unwrap();

    let w = World {
        _data: data,
        _project: holder,
        m,
        pid: p.id,
        plan: plan.id,
    };
    let b = blockers::raise(
        &w.m.db,
        &step(&w, "1"),
        Some("run-1"),
        &blockers::Raise {
            kind: "decision".into(),
            need: "which date format the report uses".into(),
            tried: "the brief".into(),
            detail: json!({"options": ["ISO dates", "local dates"]}),
            by: "judge".into(),
        },
    )
    .unwrap();
    call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "choose", "index": 0}),
    )
    .unwrap();
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "blockerId": b.id, "act": "confirm"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "resolved", "{r}");

    // The answer is in the copy's view; the real project's plan file is as it was.
    let copy_view = std::fs::read_to_string(copy.join("PLAN.md")).unwrap();
    assert!(copy_view.contains("ISO dates"), "{copy_view}");
    assert_eq!(
        std::fs::read_to_string(real.join("PLAN.md")).unwrap(),
        real_before
    );
    // The run goes on in the copy: its view write finds nothing changed outside Jagnar.
    view::write(&w.m.db, w.plan, &copy.join("PLAN.md"), Some("run-2")).unwrap();
    let outside: Vec<_> = v2db::timeline(&w.m.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.event == "outside_edit")
        .collect();
    assert!(outside.is_empty(), "{outside:?}");
    let _ = crate::copy_first::throw_away(&copy_id);
}

/// A step's "waits for you" alert, as the run adds it (run.rs `wait_for_owner`).
fn owner_alert(w: &World, n: &str) -> String {
    use crate::plan::v2::ownerstep;
    let s = step(w, n);
    v2db::step_set_status(&w.m.db, s.id, v2db::Status::Waiting).unwrap();
    let key = ownerstep::alert_key(w.plan, s.id);
    inbox::add(
        &w.m.db,
        &inbox::NewItem {
            kind_of: "answer".into(),
            kind: "run".into(),
            title: format!("project: step {n} waits for you"),
            text: "Step is yours to do.".into(),
            key: Some(key.clone()),
            open: None,
            form: Some(ownerstep::alert_form()),
            source: None,
        },
    )
    .unwrap();
    key
}

#[test]
fn i_did_it_on_a_step_alert_marks_the_step_done_and_takes_the_alert_away() {
    let w = world();
    let key = owner_alert(&w, "1");
    let it = item(&w, &key).unwrap();
    let r = call(
        &w,
        "inbox_answer",
        json!({"id": it.id, "answer": {"choice": "done"}, "by": "phone"}),
    )
    .unwrap();
    assert_eq!(r["status"], "answered", "{r}");
    assert_eq!(step(&w, "1").status, v2db::Status::Done);
    assert!(item(&w, &key).is_none(), "the alert went");
    let root = crate::projects::get(&w.m.db, &w.pid).unwrap().path;
    let file = std::fs::read_to_string(std::path::Path::new(&root).join("PLAN.md")).unwrap();
    assert!(file.contains("- [x] **1. Make the page**"), "{file}");
}

#[test]
fn let_the_run_do_it_on_a_step_alert_opens_the_step_again() {
    let w = world();
    let key = owner_alert(&w, "1");
    let r = call(
        &w,
        "inbox_answer",
        json!({"key": key, "answer": {"choice": "again"}}),
    )
    .unwrap();
    assert_eq!(r["status"], "answered", "{r}");
    assert_eq!(step(&w, "1").status, v2db::Status::Open);
    assert!(item(&w, &key).is_none());
}

#[test]
fn the_plan_view_button_on_a_waiting_step_takes_its_alert_away_too() {
    let w = world();
    let key = owner_alert(&w, "2");
    call(
        &w,
        "plan_run_v2_step",
        json!({"projectId": w.pid, "file": "PLAN.md", "number": "2", "act": "done"}),
    )
    .unwrap();
    assert_eq!(step(&w, "2").status, v2db::Status::Done);
    assert!(item(&w, &key).is_none());
}

#[test]
fn words_in_a_session_that_is_no_plan_session_stay_a_plain_chat() {
    let w = world();
    v2db::attempt_start(
        &w.m.db,
        step(&w, "1").id,
        "run-1",
        "sonnet",
        "sess-1",
        "",
        0,
    )
    .unwrap();
    // An unknown session, a session of another project and empty words are not routed to the plan's chat.
    for args in [
        json!({"projectId": w.pid, "sessionId": "sess-none", "text": "add a step 4"}),
        json!({"projectId": w.pid, "sessionId": "", "text": "add a step 4"}),
        json!({"projectId": w.pid, "sessionId": "sess-1", "text": "  "}),
    ] {
        let r = call(&w, "plan_run_session_say", args).unwrap();
        assert_eq!(r["routed"], false, "{r}");
    }
    // A plan that is gone: its session is plain again.
    w.m.db
        .conn()
        .execute("DELETE FROM v2_plans WHERE id = ?1", [w.plan])
        .unwrap();
    let r = call(
        &w,
        "plan_run_session_say",
        json!({"projectId": w.pid, "sessionId": "sess-1", "text": "add a step 4"}),
    )
    .unwrap();
    assert_eq!(r["routed"], false, "{r}");
}

/// F54: a change applied after a run (a card of the plan's chat, no run of its own) that adds a step runs it.
fn keep_start(w: &World) {
    let kept = w.m.dir.join("run-starts");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(
        kept.join(format!("{}.json", w.pid)),
        json!({"file": "PLAN.md", "resume": {"step": "2"}}).to_string(),
    )
    .unwrap();
}

fn last_run(w: &World, status: &str) {
    v2db::run_start(&w.m.db, w.plan, "run-1").unwrap();
    v2db::run_end(&w.m.db, "run-1", status).unwrap();
    for n in ["1", "2"] {
        v2db::step_set_status(&w.m.db, step(w, n).id, v2db::Status::Done).unwrap();
    }
}

fn confirm_new_step(w: &World) -> Value {
    let c = change::propose_edits(
        &w.m.db,
        w.plan,
        None,
        "owner",
        "one more step",
        vec![change::Edit::AddStep {
            number: "3".into(),
            title: "Make the report".into(),
            goal: "report.txt exists".into(),
            requirements: vec![],
            needs: vec![],
            after: String::new(),
            checks: vec![change::NewCheck {
                kind: "file".into(),
                spec: json!({"path": "report.txt"}),
            }],
            model: String::new(),
        }],
    )
    .unwrap();
    call(
        w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "changeId": c.id, "act": "confirm"}),
    )
    .unwrap()
}

#[test]
fn a_step_added_after_a_finished_run_starts_a_run_with_the_plans_kept_start() {
    let w = world();
    last_run(&w, "finished");
    keep_start(&w);
    let r = confirm_new_step(&w);
    assert_eq!(r["kind"], "applied", "{r}");
    // It tried the kept start (here with no agent set up, so it says it could not and how to go on).
    assert!(r.get("goesOn").is_some(), "{r}");
    let text = r["text"].as_str().unwrap();
    if r["goesOn"] == true {
        assert!(text.contains("The run goes on with step 3."), "{r}");
    } else {
        assert!(text.contains("start it again from the plan"), "{r}");
    }
}

#[test]
fn a_step_added_after_a_run_with_no_kept_start_or_a_stopped_run_is_said_not_run() {
    // No kept start: the plan has new open steps to start.
    let w = world();
    last_run(&w, "finished");
    let r = confirm_new_step(&w);
    assert!(r.get("goesOn").is_none(), "{r}");
    assert!(
        r["text"].as_str().unwrap().contains("new open steps (3)"),
        "{r}"
    );
    assert_eq!(step(&w, "3").status, v2db::Status::Open);

    // A run that stopped short is never started again by a change: the owner's "continue" does that.
    let w = world();
    last_run(&w, "stopped");
    keep_start(&w);
    let r = confirm_new_step(&w);
    assert!(r.get("goesOn").is_none(), "{r}");
    assert!(
        r["text"].as_str().unwrap().contains("new open steps (3)"),
        "{r}"
    );

    // A change that adds or reopens no step (a drop) says nothing about a run.
    let w = world();
    last_run(&w, "finished");
    keep_start(&w);
    let c = change::propose_edits(
        &w.m.db,
        w.plan,
        None,
        "owner",
        "not needed",
        vec![change::Edit::DropStep { step: "2".into() }],
    )
    .unwrap();
    let r = call(
        &w,
        "plan_run_v2_answer",
        json!({"projectId": w.pid, "changeId": c.id, "act": "confirm"}),
    )
    .unwrap();
    assert!(r.get("goesOn").is_none(), "{r}");
    assert!(!r["text"].as_str().unwrap().contains("open steps"), "{r}");
}

#[test]
fn a_stopped_step_chat_with_a_plain_session_stays_plain() {
    let w = world();
    let r = call(
        &w,
        "plan_run_session_say",
        json!({"projectId": w.pid, "sessionId": "sess-none", "text": "why did it stop?", "stopped": true}),
    )
    .unwrap();
    assert_eq!(r["routed"], false, "{r}");
}

/// F58: a run started while the start form was proposed but not signed ends at once saying it goes on alone once
/// signed; signing the form then starts that run with the plan's kept start (it waited for Resume before).
fn run_waited_for_form(w: &World) {
    use crate::plan::v2::startform;
    let known = startform::Known {
        root: std::path::PathBuf::from(&crate::projects::get(&w.m.db, &w.pid).unwrap().path),
        secrets: vec![],
        memory: vec![],
    };
    startform::take(
        &w.m.db,
        w.plan,
        &known,
        r#"{"grants": [], "logins": [], "secrets": [], "checks": []}"#,
    )
    .unwrap();
    assert!(startform::waits(&w.m.db, w.plan).unwrap().is_some());
}

fn sign_form(w: &World) -> Value {
    call(
        w,
        "plan_run_start_form_sign",
        json!({"projectId": w.pid, "file": "PLAN.md", "answers": []}),
    )
    .unwrap()
}

#[test]
fn signing_the_form_a_run_waited_for_starts_that_run() {
    let w = world();
    run_waited_for_form(&w);
    v2db::timeline_add(
        &w.m.db,
        w.plan,
        None,
        None,
        "runner",
        crate::plan::v2::startform::WAITS_EVENT,
        "The start form is not signed yet",
        &json!({}),
    )
    .unwrap();
    keep_start(&w);
    let r = sign_form(&w);
    assert_eq!(r["status"], "signed", "{r}");
    // It tried the kept start (here with no agent set up, so it says it could not and how to go on).
    assert!(r.get("goesOn").is_some(), "{r}");
}

#[test]
fn signing_a_form_no_run_waited_for_starts_nothing() {
    // Signed before any start: the owner presses Start.
    let w = world();
    run_waited_for_form(&w);
    keep_start(&w);
    let r = sign_form(&w);
    assert!(r.get("goesOn").is_none(), "{r}");

    // A run started after the wait (it went on already): signing again later starts nothing new.
    let w = world();
    run_waited_for_form(&w);
    for event in [crate::plan::v2::startform::WAITS_EVENT, "run_started"] {
        v2db::timeline_add(
            &w.m.db,
            w.plan,
            Some("run-2"),
            None,
            "runner",
            event,
            "",
            &json!({}),
        )
        .unwrap();
    }
    keep_start(&w);
    let r = sign_form(&w);
    assert!(r.get("goesOn").is_none(), "{r}");
}

/// PLAN-JUDGE-CHAT step 5: the judge tab's commands name the plan by id or file, keep to their project, and the
/// timeline gives judge-level lines only.
#[test]
fn the_judge_tab_commands_keep_to_their_plan_and_give_judge_level_lines() {
    let w = world();
    let s1 = step(&w, "1");
    for (event, reason) in [
        ("step_started", "step 1 started"),
        ("agent_tool", "Edit page.txt"),
        ("step_done", "step 1 done"),
    ] {
        v2db::timeline_add(
            &w.m.db,
            w.plan,
            Some("run-1"),
            Some(s1.id),
            "runner",
            event,
            reason,
            &json!({}),
        )
        .unwrap();
    }
    let by_id = call(
        &w,
        "plan_judge_timeline",
        json!({"projectId": w.pid, "planId": w.plan, "after": 0}),
    )
    .unwrap();
    let by_file = call(
        &w,
        "plan_judge_timeline",
        json!({"projectId": w.pid, "file": "PLAN.md"}),
    )
    .unwrap();
    assert_eq!(by_id, by_file);
    let kinds: Vec<&str> = by_id["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["step_started", "step_done"]);
    assert_eq!(by_id["lines"][0]["step"], "1");
    assert!(by_id["lastId"].as_i64().unwrap() > 0);
    // Another project's plan, and empty words, are refused before any model is asked.
    let e = call(
        &w,
        "plan_judge_timeline",
        json!({"projectId": "other", "planId": w.plan}),
    )
    .unwrap_err();
    assert!(e.contains("not in this project"), "{e}");
    let e = call(
        &w,
        "plan_judge_say",
        json!({"projectId": w.pid, "planId": w.plan, "words": "  "}),
    )
    .unwrap_err();
    assert!(e.contains("Say something"), "{e}");
}
