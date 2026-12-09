//! The case packet (step 43): every part a judge needs, the owner's answers marked final, caps kept.

use super::*;
use crate::plan::v2::import;
use serde_json::json;

const PLAN: &str = "# Fruit plan\n\nGoal: small files the owner's answers fill.\n\n## Work\n\n\
- [ ] **1. Two files**\n  - Write `a.txt` holding one.\n  - Validate: file `a.txt` contains \"one\"\n\n\
- [ ] **2. The owner's fruit**\n  - Write `fruit.txt` holding the owner's fruit.\n  - Validate: file `fruit.txt` exists\n\n\
- [ ] **3. The fruit again**\n  - Write `fruit-upper.txt`.\n";

struct World {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    db: Db,
    plan: i64,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.sh"), "echo hi\n").unwrap();
    std::fs::write(root.join("AGENTS.md"), "Never log secrets.\n").unwrap();
    let db = Db::open_in_memory().unwrap();
    let plan = import::import_v1(&db, "p1", "PLAN.md", PLAN, None)
        .unwrap()
        .id;
    World {
        _dir: dir,
        root,
        db,
        plan,
    }
}

fn step(w: &World, n: &str) -> Step {
    db::steps(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .find(|s| s.number == n)
        .unwrap()
}

fn event(w: &World, s: &Step, actor: &str, name: &str, reason: &str) {
    db::timeline_add(
        &w.db,
        w.plan,
        Some("run-1"),
        Some(s.id),
        actor,
        name,
        reason,
        &json!({}),
    )
    .unwrap();
}

#[test]
fn the_case_holds_the_brief_the_plan_the_step_the_facts_the_history_the_rules_and_the_files() {
    let w = world();
    let two = step(&w, "2");
    db::step_set_status(&w.db, step(&w, "1").id, db::Status::Done).unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        Some(two.id),
        "promise",
        "The owner's answer: mango",
        "2",
    )
    .unwrap();
    db::fact_add(&w.db, w.plan, None, "promise", "Wire the button", "3").unwrap();
    db::fact_add(&w.db, w.plan, None, "decision", "files are plain text", "").unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        None,
        "secret-ref",
        "API_KEY in the store",
        "",
    )
    .unwrap();
    event(&w, &two, "runner", "step_started", "step 2 started");
    event(
        &w,
        &two,
        "runner",
        "blocker_asked",
        "Which fruit do you pick?",
    );
    event(
        &w,
        &two,
        "owner",
        "blocker_resolved",
        "owner answered mango",
    );
    event(&w, &two, "runner", "gate_read", "`ls` read by a model");
    event(
        &w,
        &two,
        "runner",
        "sent_back",
        "quality failed: a guessed fruit",
    );
    event(
        &w,
        &step(&w, "1"),
        "runner",
        "sent_back",
        "another step's history",
    );

    let p = packet(&w.db, &two, Some(&w.root), &TurnSetup::default()).unwrap();
    let in_order = [
        "THE CASE",
        "Goal: small files the owner's answers fill.",
        "The plan's steps:",
        "1 Two files [done]",
        "2 The owner's fruit [open]  <- this step",
        "3 The fruit again [open]",
        "This step:",
        "- Write `fruit.txt` holding the owner's fruit.",
        "Check ",
        "Facts:",
        "FINAL, the owner's own words for this step (never ask again): The owner's answer: mango",
        "decision: files are plain text",
        "What happened in this step so far",
        "step_started (runner): step 2 started",
        "blocker_asked (runner): Which fruit do you pick?",
        "blocker_resolved (owner): owner answered mango",
        "sent_back (runner): quality failed: a guessed fruit",
        "Never log secrets.",
        "The project's files:",
        "a.txt",
        "src/main.sh",
        "END OF THE CASE",
    ];
    let mut at = 0;
    for part in in_order {
        let i = p[at..]
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} missing or out of order in:\n{p}"));
        at += i + part.len();
    }
    for out in [
        "Wire the button",
        "API_KEY",
        "gate_read",
        "another step's history",
    ] {
        assert!(!p.contains(out), "{out:?} should be left out:\n{p}");
    }
}

#[test]
fn the_history_and_the_file_map_are_capped() {
    let w = world();
    let one = step(&w, "1");
    for i in 0..(HISTORY_LINES + 5) {
        event(&w, &one, "runner", "sent_back", &format!("round {i}"));
    }
    for i in 0..(MAP_FILES + 3) {
        std::fs::write(w.root.join(format!("f{i:04}.txt")), "x").unwrap();
    }
    let p = packet(&w.db, &one, Some(&w.root), &TurnSetup::default()).unwrap();
    assert!(p.contains("(5 earlier lines left out)"), "{p}");
    assert!(
        !p.contains("round 4\n") && p.contains("round 5\n"),
        "the newest are kept"
    );
    let map = file_map(&w.root);
    assert_eq!(map.len(), MAP_FILES + 1);
    assert!(map.last().unwrap().ends_with("more files)"), "{map:?}");
}

#[test]
fn a_question_with_the_case_puts_the_case_first_then_the_look_first_rule() {
    let q = with_case("THE CASE\nEND OF THE CASE\n", "Review it.");
    assert!(q.starts_with("THE CASE"));
    let look = q.find("read-only").unwrap();
    assert!(look < q.find("Review it.").unwrap());
    assert!(q.contains("final"));
    assert_eq!(with_case("", "Review it."), "Review it.");
}
