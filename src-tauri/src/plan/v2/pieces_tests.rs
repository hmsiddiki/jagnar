//! A step's pieces: saved and read back, checked (needs, loops, files, modes), written again over the unstarted ones,
//! through the step tools, and shown in the plan's index with the size rule.

use super::*;
use crate::plan::v2::db::{NewStep, Step};
use crate::plan::v2::tools::RunTools;
use serde_json::json;

struct World {
    db: Db,
    plan: i64,
}

fn world(db: Db) -> World {
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Shop").unwrap().id;
    World { db, plan }
}

fn step(w: &World, number: &str) -> Step {
    db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: format!("Step {number}"),
            ..Default::default()
        },
    )
    .unwrap()
}

fn piece(number: i64, files: &[&str], needs: &[i64], mode: &str, model: &str) -> NewPiece {
    NewPiece {
        number,
        title: format!("Part {number}"),
        files: files.iter().map(|f| f.to_string()).collect(),
        needs: needs.to_vec(),
        mode: mode.into(),
        model: model.into(),
    }
}

fn three() -> Vec<NewPiece> {
    vec![
        piece(1, &["src/db.rs"], &[], "together", "mid"),
        piece(2, &["web/form.js", "web/form.css"], &[], "together", ""),
        piece(3, &["README.md"], &[1, 2], "in order", "small"),
    ]
}

#[test]
fn pieces_are_saved_and_read_back() {
    let w = world(Db::open_in_memory().unwrap());
    let s = step(&w, "4");
    let other = step(&w, "5");
    let got = write(&w.db, w.plan, s.id, &three()).unwrap();
    assert!(got.kept_started.is_empty());
    let back = of_step(&w.db, s.id).unwrap();
    assert_eq!(back, got.pieces);
    assert_eq!(back.len(), 3);
    assert_eq!(back[1].files, vec!["web/form.js", "web/form.css"]);
    assert_eq!(back[2].needs, vec![1, 2]);
    assert_eq!(back[2].mode, "in_order");
    assert_eq!(back[2].model, "small");
    assert_eq!(back[1].model, "");
    assert!(
        back.iter()
            .all(|p| p.state == PLANNED && p.report.is_empty())
    );
    assert!(
        back.iter()
            .all(|p| p.plan_id == w.plan && p.step_id == s.id)
    );
    assert!(of_step(&w.db, other.id).unwrap().is_empty());

    set_state(&w.db, s.id, 2, "done", "form added").unwrap();
    let by_plan = of_plan(&w.db, w.plan).unwrap();
    assert_eq!(by_plan.len(), 1);
    let p2 = &by_plan[&s.id][1];
    assert_eq!(
        (p2.state.as_str(), p2.report.as_str()),
        ("done", "form added")
    );
}

#[test]
fn needs_must_name_other_pieces_of_the_list() {
    let e = validate(&[piece(1, &["a.rs"], &[2], "", "")], &[]).unwrap_err();
    assert_eq!(e, "Piece 1 needs piece 2, which is not in the list.");
    let e = validate(&[piece(1, &["a.rs"], &[1], "", "")], &[]).unwrap_err();
    assert_eq!(e, "Piece 1 needs itself.");
    validate(
        &[
            piece(1, &["a.rs"], &[], "", ""),
            piece(2, &["b.rs"], &[1], "", ""),
        ],
        &[],
    )
    .unwrap();
}

#[test]
fn a_loop_through_the_needs_is_refused() {
    let e = validate(
        &[
            piece(1, &["a.rs"], &[3], "", ""),
            piece(2, &["b.rs"], &[1], "", ""),
            piece(3, &["c.rs"], &[2], "", ""),
            piece(4, &["d.rs"], &[], "", ""),
        ],
        &[],
    )
    .unwrap_err();
    assert!(
        e.starts_with("The needs go round in a loop: piece 1 -> piece 3 -> piece 2 -> piece 1."),
        "{e}"
    );
    // Nothing of a refused list is kept.
    let w = world(Db::open_in_memory().unwrap());
    let s = step(&w, "4");
    let bad = vec![
        piece(1, &["a.rs"], &[2], "", ""),
        piece(2, &["b.rs"], &[1], "", ""),
    ];
    assert!(write(&w.db, w.plan, s.id, &bad).is_err());
    assert!(of_step(&w.db, s.id).unwrap().is_empty());
}

#[test]
fn numbers_titles_files_and_modes_are_checked() {
    let cases = [
        (
            vec![
                piece(1, &["a.rs"], &[], "", ""),
                piece(1, &["b.rs"], &[], "", ""),
            ],
            "Piece 1 is named twice.",
        ),
        (
            vec![piece(0, &["a.rs"], &[], "", "")],
            "Piece numbers start at 1 (got 0).",
        ),
        (
            vec![piece(1, &[], &[], "", "")],
            "Piece 1 names no file: give the files it works on.",
        ),
        (
            vec![piece(1, &["  "], &[], "", "")],
            "Piece 1 names no file: give the files it works on.",
        ),
        (
            vec![piece(1, &["a.rs"], &[], "sometimes", "")],
            "Piece 1 has mode \"sometimes\"; the modes are together, in_order, alone.",
        ),
    ];
    for (list, want) in cases {
        assert_eq!(validate(&list, &[]).unwrap_err(), want);
    }
    let mut untitled = piece(1, &["a.rs"], &[], "", "");
    untitled.title = " ".into();
    assert_eq!(
        validate(&[untitled], &[]).unwrap_err(),
        "Piece 1 has no title."
    );
    assert_eq!(mode_of("In-Order").as_deref(), Some("in_order"));
    assert_eq!(mode_of("").as_deref(), Some("in_order"));
    assert_eq!(mode_of("alone").as_deref(), Some("alone"));
}

#[test]
fn writing_again_replaces_only_the_unstarted_pieces() {
    let w = world(Db::open_in_memory().unwrap());
    let s = step(&w, "4");
    write(&w.db, w.plan, s.id, &three()).unwrap();
    set_state(&w.db, s.id, 1, "running", "").unwrap();
    let again = vec![
        piece(1, &["src/other.rs"], &[], "alone", "strong"),
        piece(4, &["src/api.rs"], &[1], "", "mid"),
    ];
    let got = write(&w.db, w.plan, s.id, &again).unwrap();
    assert_eq!(got.kept_started, vec![1]);
    let nums: Vec<i64> = got.pieces.iter().map(|p| p.number).collect();
    assert_eq!(nums, vec![1, 4]);
    // The started piece is kept as it was.
    assert_eq!(got.pieces[0].files, vec!["src/db.rs"]);
    assert_eq!(got.pieces[0].state, "running");
    assert_eq!(got.pieces[1].needs, vec![1]);
    // A need on a started piece counts; a need on a replaced one does not.
    let e = write(&w.db, w.plan, s.id, &[piece(5, &["x.rs"], &[2], "", "")]).unwrap_err();
    assert_eq!(e, "Piece 5 needs piece 2, which is not in the list.");
    // An empty list keeps the step whole: the unstarted pieces go, the started one stays.
    let got = write(&w.db, w.plan, s.id, &[]).unwrap();
    assert_eq!(got.pieces.len(), 1);
    assert_eq!(got.pieces[0].number, 1);
}

#[test]
fn the_pieces_plan_tool_works_through_the_step_tools() {
    let w = world(Db::open_in_memory().unwrap());
    let s = step(&w, "4");
    let dir = tempfile::tempdir().unwrap();
    let tools = RunTools::new(w.db.clone(), dir.path(), "run1", s.id, "sess1").unwrap();
    let got = tools
        .run_tool(
            "pieces_plan",
            &json!({"pieces": [
                {"number": 1, "title": "Table", "files": ["src/db.rs"], "mode": "together", "model": "mid"},
                {"number": 2, "title": "Form", "files": "web/form.js, web/form.css", "mode": "together"},
                {"number": "3", "title": "Docs", "files": ["README.md"], "needs": [1, "2"], "model": "small"},
            ]}),
        )
        .unwrap();
    assert!(got.starts_with("3 pieces kept."), "{got}");
    assert!(
        got.contains("- step 4, piece 3: Docs [planned, in_order, suggested model small] files: README.md; needs piece 1, 2"),
        "{got}"
    );
    assert!(
        got.contains(
            "- step 4, piece 2: Form [planned, together] files: web/form.js, web/form.css"
        ),
        "{got}"
    );
    assert_eq!(of_step(&w.db, s.id).unwrap().len(), 3);
    let ev = db::timeline(&w.db, w.plan, 0)
        .unwrap()
        .into_iter()
        .find(|e| e.event == PLANNED_EVENT)
        .unwrap();
    assert_eq!(ev.step_id, Some(s.id));
    assert_eq!(ev.data["pieces"], json!([1, 2, 3]));

    // A loop is refused and the kept pieces stay.
    let e = tools
        .run_tool(
            "pieces_plan",
            &json!({"pieces": [
                {"number": 1, "title": "A", "files": ["a.rs"], "needs": [2]},
                {"number": 2, "title": "B", "files": ["b.rs"], "needs": [1]},
            ]}),
        )
        .unwrap_err();
    assert!(e.contains("loop"), "{e}");
    assert_eq!(of_step(&w.db, s.id).unwrap().len(), 3);
    let e = tools.run_tool("pieces_plan", &json!({})).unwrap_err();
    assert!(e.starts_with("Give the pieces"), "{e}");

    // One piece or none: the step stays whole.
    let one = tools
        .run_tool(
            "pieces_plan",
            &json!({"pieces": [{"number": 1, "title": "All", "files": ["src/db.rs"]}]}),
        )
        .unwrap();
    assert!(one.starts_with("One piece: the step stays whole"), "{one}");
    let none = tools
        .run_tool("pieces_plan", &json!({"pieces": []}))
        .unwrap();
    assert!(
        none.starts_with("No pieces: the step stays whole"),
        "{none}"
    );
    assert!(of_step(&w.db, s.id).unwrap().is_empty());

    let defs = crate::plan::v2::tools::definitions();
    let def = defs
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "pieces_plan")
        .unwrap();
    assert_eq!(def["inputSchema"]["required"], json!(["pieces"]));
    let about = def["description"].as_str().unwrap();
    assert!(about.contains(&size_rule()), "{about}");
}

#[test]
fn the_size_rule_keeps_a_small_step_whole_and_names_the_start_cost() {
    let r = size_rule();
    assert!(r.contains("only when it is big"), "{r}");
    assert!(r.contains("about 22k tokens"), "{r}");
    assert!(r.contains("a small step stays whole"), "{r}");
    assert!(MODEL_RULE.contains("small one for docs") && MODEL_RULE.contains("suggestion only"));
}

#[test]
fn the_index_shows_the_size_rule_and_each_steps_pieces() {
    let data = tempfile::tempdir().unwrap();
    let w = world(Db::open(&data.path().join("jagnar.db")).unwrap());
    let s4 = step(&w, "4");
    let s5 = step(&w, "5");
    let rule = format!("Size rule: {} {}", size_rule(), MODEL_RULE);
    // No pieces yet: the section still carries the rule for the judge.
    assert_eq!(
        crate::plan::v2::index::get(&w.db, w.plan, "step_pieces", "").unwrap(),
        format!("## Step pieces\n{rule}")
    );
    write(&w.db, w.plan, s4.id, &three()).unwrap();
    write(
        &w.db,
        w.plan,
        s5.id,
        &[piece(1, &["src/one.rs"], &[], "", "")],
    )
    .unwrap();
    let all = crate::plan::v2::index::get(&w.db, w.plan, "step_pieces", "").unwrap();
    assert!(
        all.contains(
            "- step 4, piece 1: Part 1 [planned, together, suggested model mid] files: src/db.rs"
        ),
        "{all}"
    );
    assert!(all.contains("- step 5, piece 1: Part 1"), "{all}");
    let only5 = crate::plan::v2::index::get(&w.db, w.plan, "step_pieces", "5").unwrap();
    assert_eq!(
        only5,
        format!(
            "## Step pieces (5)\n{rule}\n- step 5, piece 1: Part 1 [planned, in_order] files: src/one.rs"
        )
    );
    let by_path = crate::plan::v2::index::get(&w.db, w.plan, "step_pieces", "web/").unwrap();
    assert!(
        by_path.contains("piece 2") && !by_path.contains("piece 3"),
        "{by_path}"
    );
    // The steps section counts the pieces of a split step; a one-piece step is whole.
    let steps = crate::plan::v2::index::get(&w.db, w.plan, "steps", "").unwrap();
    assert!(steps.contains("- 4. Step 4 [open] pieces: 3"), "{steps}");
    assert!(
        steps.contains("- 5. Step 5 [open]\n") || steps.ends_with("- 5. Step 5 [open]"),
        "{steps}"
    );

    // The tool writes the index file again, with the pieces in it.
    let dir = tempfile::tempdir().unwrap();
    let tools = RunTools::new(w.db.clone(), dir.path(), "run1", s4.id, "sess1").unwrap();
    tools
        .run_tool(
            "pieces_plan",
            &json!({"pieces": [
                {"number": 1, "title": "Api", "files": ["src/api.rs"]},
                {"number": 2, "title": "Page", "files": ["web/page.js"], "needs": [1]},
            ]}),
        )
        .unwrap();
    let file = crate::plan::v2::index::file_path(&w.db, w.plan).unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    assert!(
        text.contains(&format!("## Step pieces\n{rule}\n")),
        "{text}"
    );
    assert!(
        text.contains(
            "- step 4, piece 2: Page [planned, in_order] files: web/page.js; needs piece 1"
        ),
        "{text}"
    );
    assert!(
        text.contains("## Piece reports\n(nothing here yet)"),
        "{text}"
    );
}
