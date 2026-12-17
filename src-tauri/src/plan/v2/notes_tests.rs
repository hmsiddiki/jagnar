use super::*;
use crate::plan::v2::db::{self, NewStep, Status};
use serde_json::json;

fn step(number: &str, section: &str) -> NewStep {
    NewStep {
        number: number.into(),
        title: format!("Step title {number}"),
        section: section.into(),
        goal: format!("goal of {number}"),
        ..Default::default()
    }
}

fn plan(n: usize) -> (Db, i64, Vec<db::Step>) {
    let db = Db::open_in_memory().unwrap();
    let p = db::plan_open(&db, "proj", "docs/PLAN.md", "Plan").unwrap();
    let steps = (1..=n)
        .map(|i| {
            let section = if i <= 30 { "Wave 1" } else { "Wave 2" };
            db::step_add(&db, p.id, &step(&i.to_string(), section)).unwrap()
        })
        .collect();
    (db, p.id, steps)
}

#[test]
fn a_run_writes_the_index_a_part_a_steps_two_files_and_the_changelog() {
    let (db, plan_id, steps) = plan(3);
    let s = &steps[0];
    db::run_start(&db, plan_id, "run1").unwrap();
    let a = db::attempt_start(&db, s.id, "run1", "claude-sonnet-5-5", "sess1", "", 0).unwrap();
    db::attempt_finish(&db, a.id, "done", 4, "", 0.31).unwrap();
    db::handover_add(
        &db,
        s.id,
        "sess1",
        &json!({"next_action": "Add the cart test", "traps": ["the cache keeps old prices"]}),
    )
    .unwrap();
    db::timeline_add(
        &db,
        plan_id,
        Some("run1"),
        Some(s.id),
        "owner",
        "owner_answer",
        "Use the live keys later",
        &json!({}),
    )
    .unwrap();
    db::timeline_add(
        &db,
        plan_id,
        Some("run1"),
        Some(s.id),
        "runner",
        "step_done",
        "step 1 done",
        &json!({}),
    )
    .unwrap();
    db::step_set_done_note(&db, s.id, "Checked by the runner: 4 checks pass.").unwrap();
    db::step_set_status(&db, s.id, Status::Done).unwrap();

    let root = tempfile::tempdir().unwrap();
    let written = write(&db, plan_id, root.path(), "docs/PLAN.md").unwrap();
    assert!(written >= 9, "{written}");
    let base = root.path().join(".jagnar/plan-logs/docs_PLAN");
    for f in [
        "INDEX.md",
        "index-part1.md",
        "steps/1.index.md",
        "steps/1.details.md",
        "CHANGELOG.md",
        "changelog-part1.md",
    ] {
        assert!(base.join(f).is_file(), "{f}");
    }
    let index = std::fs::read_to_string(base.join("INDEX.md")).unwrap();
    assert!(
        index.contains("- Wave 1: [part 1](index-part1.md)"),
        "{index}"
    );
    let part = std::fs::read_to_string(base.join("index-part1.md")).unwrap();
    assert!(
        part.contains("- [x] **1. Step title 1** (done) Checked by the runner: 4 checks pass."),
        "{part}"
    );
    assert!(part.contains("- [ ] **2. Step title 2** (open)"), "{part}");
    let si = std::fs::read_to_string(base.join("steps/1.index.md")).unwrap();
    assert!(
        si.contains("next: Add the cart test [more](1.details.md#handover)"),
        "{si}"
    );
    assert!(
        si.contains("Owner answers: Use the live keys later"),
        "{si}"
    );
    assert!(si.lines().count() <= 20, "{si}");
    let log = std::fs::read_to_string(base.join("changelog-part1.md")).unwrap();
    assert!(
        log.contains("step 1 owner_answer: Use the live keys later (owner)"),
        "{log}"
    );

    // The notes tool reads one section whole, or the step's index.
    let h = read(root.path(), "docs/PLAN.md", "step 1 handover").unwrap();
    assert!(h.contains("**Next action**\n\nAdd the cart test"), "{h}");
    assert!(h.contains("- the cache keeps old prices"), "{h}");
    assert!(!h.contains("Timeline"), "only the one section: {h}");
    let t = read(root.path(), "docs/PLAN.md", "step 1 tries").unwrap();
    assert!(
        t.contains("try 1 on claude-sonnet-5-5: done (checks 0 -> 4)"),
        "{t}"
    );
    assert_eq!(read(root.path(), "docs/PLAN.md", "").unwrap(), index);
    assert!(read(root.path(), "docs/PLAN.md", "step 1 nothing").is_err());

    // Nothing changed: nothing is written again.
    assert_eq!(write(&db, plan_id, root.path(), "docs/PLAN.md").unwrap(), 0);
}

#[test]
fn a_plan_of_45_steps_gets_two_index_parts_and_sections_point_at_theirs() {
    let (db, plan_id, _) = plan(45);
    let files = render(&db, plan_id).unwrap();
    let get = |n: &str| files.iter().find(|(p, _)| p == n).map(|(_, t)| t.clone());
    let p1 = get("index-part1.md").unwrap();
    let p2 = get("index-part2.md").unwrap();
    assert_eq!(p1.lines().filter(|l| l.starts_with("- ")).count(), 40);
    assert_eq!(p2.lines().filter(|l| l.starts_with("- ")).count(), 5);
    assert!(get("index-part3.md").is_none());
    let index = get("INDEX.md").unwrap();
    assert!(
        index.contains("- Wave 1: [part 1](index-part1.md)\n"),
        "{index}"
    );
    assert!(
        index.contains("- Wave 2: [part 1](index-part1.md), [part 2](index-part2.md)\n"),
        "{index}"
    );
}

#[test]
fn the_notes_folder_is_not_part_of_a_steps_diff() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.txt"), "one\n").unwrap();
    let before = crate::snapshots::take(root.path(), &[]).unwrap();
    let (db, plan_id, _) = plan(2);
    write(&db, plan_id, root.path(), "PLAN.md").unwrap();
    std::fs::write(root.path().join("a.txt"), "two\n").unwrap();
    let c = crate::snapshots::changes(root.path(), &before.id, &[], false, &|_| false).unwrap();
    let paths: Vec<&str> = c.changes.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, vec!["a.txt"]);
}

/// dirova 2026-12-17: the agent asked "step 12a all" and got 13.5k characters at once. A big step answers with its
/// index and the size of each section; a big section with its newest lines; "whole" gives all of it.
#[test]
fn a_big_steps_notes_answer_with_the_index_and_section_sizes_and_whole_on_ask() {
    let root = tempfile::tempdir().unwrap();
    let steps = root.path().join(dir("PLAN.md")).join("steps");
    std::fs::create_dir_all(&steps).unwrap();
    let timeline: Vec<String> = (0..400)
        .map(|i| format!("- 05:{i:03} line {i} of the step's timeline"))
        .collect();
    let details = format!(
        "# Step 12a\n\n<a id=\"outcome\"></a>\n## Outcome\nStatus: working.\n\n<a id=\"timeline\"></a>\n## Timeline\n{}\n",
        timeline.join("\n")
    );
    std::fs::write(steps.join("12a.details.md"), &details).unwrap();
    std::fs::write(
        steps.join("12a.index.md"),
        "# Step 12a: Delivery\n- Outcome: working [more](12a.details.md#outcome)\n",
    )
    .unwrap();

    let all = read(root.path(), "PLAN.md", "step 12a all").unwrap();
    assert!(all.len() < 1_000, "{all}");
    assert!(
        all.contains("# Step 12a: Delivery")
            && all.contains("\"step 12a timeline\": about")
            && all.contains("\"step 12a whole\""),
        "{all}"
    );
    assert_eq!(
        read(root.path(), "PLAN.md", "step 12a whole").unwrap(),
        details
    );
    assert_eq!(
        read(root.path(), "PLAN.md", "step 12a outcome").unwrap(),
        "## Outcome\nStatus: working."
    );

    let t = read(root.path(), "PLAN.md", "step 12a timeline").unwrap();
    assert!(t.chars().count() <= ANSWER_LIMIT + 200, "{}", t.len());
    assert!(
        t.contains("line 399 of")
            && !t.contains("line 0 of")
            && t.contains("\"step 12a timeline whole\""),
        "{t}"
    );
    let whole = read(root.path(), "PLAN.md", "step 12a timeline whole").unwrap();
    assert!(whole.contains("line 0 of") && whole.contains("line 399 of"));
    // A small step's "all" is the whole details file.
    std::fs::write(
        steps.join("3.details.md"),
        "# Step 3\n<a id=\"outcome\"></a>\n## Outcome\ndone\n",
    )
    .unwrap();
    assert!(
        read(root.path(), "PLAN.md", "step 3 all")
            .unwrap()
            .contains("## Outcome\ndone")
    );
}
