//! The plan index: built from the project and the steps, updated when a step ends, a step's slice, the file it is
//! written to and `index_get`.

use super::*;
use crate::plan::v2::db::NewStep;
use crate::plan::v2::tools::RunTools;
use serde_json::json;

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Db,
    plan: i64,
}

fn world(db: Db) -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (path, text) in [
        (
            "src/lib.rs",
            "pub struct Counter {\n    n: usize,\n}\nimpl Counter {\n    pub fn add(&mut self) {}\n}\npub fn count(text: &str) -> usize {\n    0\n}\n#[cfg(test)]\nmod tests {\n    fn helper() {}\n}\n",
        ),
        ("src/main.rs", "fn main() {}\n"),
        ("src/cli/args.rs", "pub fn parse() {}\n"),
        ("tests/count.rs", "fn counts_words() {}\n"),
        ("web/app.js", "export function start() {}\n"),
    ] {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Word count")
        .unwrap()
        .id;
    World {
        _dir: dir,
        root,
        db,
        plan,
    }
}

fn step(w: &World, number: &str, details: &[&str], needs: &[&str]) -> Step {
    db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: format!("Step {number}"),
            details: details.iter().map(|d| d.to_string()).collect(),
            needs: needs.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn a_steps_text_names_its_files() {
    let s = Step {
        id: 1,
        plan_id: 1,
        number: "1".into(),
        title: "Counting (see lib.rs)".into(),
        section: String::new(),
        note: String::new(),
        status: Status::Open,
        goal: "Count words, e.g. in README.md; version 0.1.90".into(),
        requirements: vec!["`src/new/mod.rs` holds the parser.".into()],
        design: String::new(),
        details: vec!["Files: `./src/lib.rs`, plan::v2::index, https://example.com/a.html".into()],
        model: String::new(),
        needs: vec![],
        parent_id: None,
        ord: 0,
        done_note: String::new(),
        archived: false,
    };
    let known = ["src/lib.rs", "src/main.rs", "README.md"];
    assert_eq!(
        declared_paths(&s, &known),
        ["src/lib.rs", "README.md", "src/new/mod.rs"]
    );
    // A bare name that matches no file is not taken for one.
    assert_eq!(declared_paths(&s, &[]), ["src/new/mod.rs", "src/lib.rs"]);
}

#[test]
fn built_from_the_project_and_cut_to_the_folders_the_steps_touch() {
    let w = world(Db::open_in_memory().unwrap());
    let s1 = step(&w, "1", &["Files: `src/lib.rs`, `tests/count.rs`"], &[]);
    let ix = build(&w.db, w.plan, &w.root).unwrap();
    assert_eq!(
        ix.declared.get(&s1.id).unwrap(),
        &vec!["src/lib.rs".to_string(), "tests/count.rs".to_string()]
    );
    let paths: Vec<&str> = ix.code_map.iter().map(|m| m.path.as_str()).collect();
    // src/ and tests/ only: not src/cli/ nor web/.
    assert_eq!(paths, ["src/lib.rs", "src/main.rs", "tests/count.rs"]);
    let lib = &ix.code_map[0];
    // Top-level symbols with their lines; methods, impl lines and the test module are left out.
    assert_eq!(lib.symbols, ["struct Counter:1", "fn count:7"]);
    // A test file is listed without its symbols.
    assert!(ix.code_map[2].symbols.is_empty());
    // Kept in the database.
    assert_eq!(load(&w.db, w.plan).unwrap().unwrap(), ix);
}

#[test]
fn a_plan_whose_steps_name_no_files_maps_a_small_project_whole() {
    let w = world(Db::open_in_memory().unwrap());
    step(&w, "1", &["Make it faster"], &[]);
    let ix = build(&w.db, w.plan, &w.root).unwrap();
    assert_eq!(ix.code_map.len(), 5);
}

#[test]
fn a_step_end_learns_its_files_and_the_interfaces_it_added() {
    let w = world(Db::open_in_memory().unwrap());
    let s1 = step(&w, "1", &["Files: `src/lib.rs`"], &[]);
    let s2 = step(&w, "2", &["Uses step 1"], &["1"]);
    build(&w.db, w.plan, &w.root).unwrap();

    // Step 1 changed lib.rs (added `words` and a method) and added src/cli/out.rs; it is done.
    let before = std::fs::read_to_string(w.root.join("src/lib.rs")).unwrap();
    std::fs::write(
        w.root.join("src/lib.rs"),
        format!(
            "pub fn words(text: &str) -> Vec<&str> {{\n    vec![]\n}}\n{}",
            before.replace(
                "    pub fn add(&mut self) {}\n",
                "    pub fn add(&mut self) {}\n    pub fn reset(&mut self) {}\n"
            )
        ),
    )
    .unwrap();
    std::fs::write(
        w.root.join("src/cli/out.rs"),
        "pub enum Format {\n    Plain,\n}\n",
    )
    .unwrap();
    std::fs::write(
        w.root.join("tests/count.rs"),
        "fn counts_words() {}\nfn more() {}\n",
    )
    .unwrap();
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    let touched = vec![
        Touched {
            path: "src/lib.rs".into(),
            kind: "changed".into(),
            before: Some(before),
        },
        Touched {
            path: "src/cli/out.rs".into(),
            kind: "added".into(),
            before: None,
        },
        Touched {
            path: "tests/count.rs".into(),
            kind: "changed".into(),
            before: Some("fn counts_words() {}\n".into()),
        },
    ];
    let ix = step_ended(&w.db, w.plan, s1.id, &w.root, &touched).unwrap();
    assert_eq!(
        ix.learned.get(&s1.id).unwrap(),
        &vec![
            "src/cli/out.rs".to_string(),
            "src/lib.rs".to_string(),
            "tests/count.rs".to_string()
        ]
    );
    let got: Vec<(String, String, usize)> = ix
        .interfaces
        .iter()
        .map(|i| (i.name.clone(), i.path.clone(), i.line))
        .collect();
    assert_eq!(
        got,
        [
            ("words".to_string(), "src/lib.rs".to_string(), 1),
            ("Counter::reset".to_string(), "src/lib.rs".to_string(), 9),
            ("Format".to_string(), "src/cli/out.rs".to_string(), 1),
        ]
    );
    // The folder it learned joins the code map.
    assert!(ix.code_map.iter().any(|m| m.path == "src/cli/out.rs"));
    assert!(ix.code_map.iter().any(|m| m.path == "src/cli/args.rs"));

    // A step that is not done learns its files but adds no interfaces.
    std::fs::write(
        w.root.join("web/app.js"),
        "export function start() {}\nexport function stop() {}\n",
    )
    .unwrap();
    let ix = step_ended(
        &w.db,
        w.plan,
        s2.id,
        &w.root,
        &[Touched {
            path: "web/app.js".into(),
            kind: "changed".into(),
            before: Some("export function start() {}\n".into()),
        }],
    )
    .unwrap();
    assert_eq!(
        ix.learned.get(&s2.id).unwrap(),
        &vec!["web/app.js".to_string()]
    );
    assert_eq!(ix.interfaces.len(), 3);

    // A later change moves an interface's line and removes another: the next build follows.
    let now = std::fs::read_to_string(w.root.join("src/lib.rs")).unwrap();
    std::fs::write(
        w.root.join("src/lib.rs"),
        format!(
            "// top\n{}",
            now.replace("    pub fn reset(&mut self) {}\n", "")
        ),
    )
    .unwrap();
    let ix = build(&w.db, w.plan, &w.root).unwrap();
    let got: Vec<(String, usize)> = ix
        .interfaces
        .iter()
        .map(|i| (i.name.clone(), i.line))
        .collect();
    assert_eq!(got, [("words".to_string(), 2), ("Format".to_string(), 1)]);
}

#[test]
fn a_changed_file_whose_old_text_was_not_kept_adds_no_interfaces() {
    let w = world(Db::open_in_memory().unwrap());
    let s1 = step(&w, "1", &[], &[]);
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    let ix = step_ended(
        &w.db,
        w.plan,
        s1.id,
        &w.root,
        &[Touched {
            path: "src/lib.rs".into(),
            kind: "changed".into(),
            before: None,
        }],
    )
    .unwrap();
    assert!(ix.interfaces.is_empty());
    assert_eq!(
        ix.learned.get(&s1.id).unwrap(),
        &vec!["src/lib.rs".to_string()]
    );
}

/// Step 1 done (added `words`, in src/lib.rs, and `Format`, in src/cli/out.rs); step 2 needs it and names main.rs.
fn two_steps(w: &World) -> (Step, Step) {
    let s1 = step(w, "1", &["Files: `src/lib.rs`"], &[]);
    let s2 = step(w, "2", &["Files: `src/main.rs`"], &["1"]);
    build(&w.db, w.plan, &w.root).unwrap();
    std::fs::write(
        w.root.join("src/cli/out.rs"),
        "pub enum Format {\n    Plain,\n}\n",
    )
    .unwrap();
    let before = std::fs::read_to_string(w.root.join("src/lib.rs")).unwrap();
    std::fs::write(
        w.root.join("src/lib.rs"),
        before.replace("#[cfg(test)]", "pub fn words() {}\n#[cfg(test)]"),
    )
    .unwrap();
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    step_ended(
        &w.db,
        w.plan,
        s1.id,
        &w.root,
        &[
            Touched {
                path: "src/lib.rs".into(),
                kind: "changed".into(),
                before: Some(before),
            },
            Touched {
                path: "src/cli/out.rs".into(),
                kind: "added".into(),
                before: None,
            },
        ],
    )
    .unwrap();
    (s1, s2)
}

#[test]
fn a_steps_slice_holds_its_files_and_what_the_steps_it_needs_added() {
    let w = world(Db::open_in_memory().unwrap());
    let (s1, s2) = two_steps(&w);
    let lines = slice(&w.db, &db::step_get(&w.db, s2.id).unwrap()).unwrap();
    assert_eq!(
        lines,
        [
            "- src/main.rs: fn main:1",
            "- fn words src/lib.rs:10 (step 1)",
            "- enum Format src/cli/out.rs:1 (step 1)",
        ]
    );
    // Step 1's own slice: its files; nothing it needs.
    let lines = slice(&w.db, &db::step_get(&w.db, s1.id).unwrap()).unwrap();
    assert!(
        lines[0].starts_with("- src/cli/out.rs: enum Format:1"),
        "{lines:?}"
    );
    assert!(lines.iter().all(|l| !l.contains("(step")), "{lines:?}");
    // A plan with no index has no slice.
    let other = db::plan_open(&w.db, "p1", "OTHER.md", "Other").unwrap().id;
    let s = db::step_add(
        &w.db,
        other,
        &NewStep {
            number: "1".into(),
            title: "x".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(slice(&w.db, &s).unwrap().is_empty());
}

#[test]
fn index_get_gives_one_section_filtered_by_step_or_path() {
    let w = world(Db::open_in_memory().unwrap());
    let (s1, s2) = two_steps(&w);
    db::fact_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "decision",
        "decided for you: words split on spaces, because the brief says plain text",
        "",
    )
    .unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        Some(s2.id),
        "promise",
        "The owner's answer: print a table",
        "2",
    )
    .unwrap();
    db::fact_add(
        &w.db,
        w.plan,
        Some(s2.id),
        "finding",
        "cargo test runs in 2 s",
        "",
    )
    .unwrap();

    let steps = get(&w.db, w.plan, "steps", "").unwrap();
    assert_eq!(
        steps,
        "## Steps\n- 1. Step 1 [done] files: src/lib.rs, src/cli/out.rs\n- 2. Step 2 [open] files: src/main.rs"
    );
    assert_eq!(
        get(&w.db, w.plan, "steps", "cli/").unwrap(),
        "## Steps (cli/)\n- 1. Step 1 [done] files: src/lib.rs, src/cli/out.rs"
    );
    let map = get(&w.db, w.plan, "code_map", "2").unwrap();
    assert_eq!(map, "## Code map (2)\n- src/main.rs: fn main:1");
    let map = get(&w.db, w.plan, "code_map", "cli").unwrap();
    assert!(
        map.contains("src/cli/args.rs: fn parse:1") && !map.contains("src/lib.rs"),
        "{map}"
    );
    assert_eq!(
        get(&w.db, w.plan, "interfaces", "out.rs").unwrap(),
        "## Interfaces (out.rs)\n- enum Format src/cli/out.rs:1 (step 1)"
    );
    let d = get(&w.db, w.plan, "decisions", "").unwrap();
    assert!(
        d.contains("- step 1, the step: decided for you: words split on spaces"),
        "{d}"
    );
    assert!(
        d.contains("- step 2, the owner: The owner's answer: print a table"),
        "{d}"
    );
    assert!(
        !d.contains("cargo test runs"),
        "findings are not decisions: {d}"
    );
    assert_eq!(
        get(&w.db, w.plan, "decisions", "2").unwrap(),
        "## Decisions (2)\n- step 2, the owner: The owner's answer: print a table"
    );
    assert_eq!(
        get(&w.db, w.plan, "pieces", "").unwrap(),
        "## Piece reports\n(nothing here yet)"
    );
    let e = get(&w.db, w.plan, "everything", "").unwrap_err();
    assert!(
        e.contains("code_map, steps, decisions, interfaces, step_pieces, pieces"),
        "{e}"
    );
}

#[test]
fn the_judges_decisions_are_in_the_index_and_in_their_steps_packet() {
    let w = world(Db::open_in_memory().unwrap());
    let (_, s2) = two_steps(&w);
    w.db.conn()
        .execute(
            "INSERT INTO v2_judge_log (plan_id, at, run_id, step_id, kind, text, verdict, data, by, cost)
             VALUES (?1, 1, 'r1', ?2, 'question', 'agent_question: table or list', 'decided', ?3, 'judge', 0)",
            rusqlite::params![
                w.plan,
                s2.id,
                json!({"asked": "agent_question", "answer": "a table", "about": "table or list"}).to_string()
            ],
        )
        .unwrap();
    let d = get(&w.db, w.plan, "decisions", "2").unwrap();
    assert_eq!(
        d,
        "## Decisions (2)\n- step 2, the judge: table or list -> a table"
    );
    let p = crate::plan::v2::handover::packet(&w.db, s2.id).unwrap();
    assert!(
        p.contains("- the judge decided: table or list -> a table"),
        "{p}"
    );
}

#[test]
fn the_index_file_is_written_read_only_next_to_the_database_and_rewritten() {
    let data = tempfile::tempdir().unwrap();
    let w = world(Db::open(&data.path().join("jagnar.db")).unwrap());
    let (s1, _) = two_steps(&w);
    let file = data
        .path()
        .canonicalize()
        .unwrap()
        .join("plans")
        .join(format!("plan-{}", w.plan))
        .join("index.md");
    // Both sides canonical: on Windows the temp folder may come as a short (8.3) name and canonicalize adds \\?\.
    assert_eq!(
        file_path(&w.db, w.plan).unwrap().canonicalize().unwrap(),
        file
    );
    let text = std::fs::read_to_string(&file).unwrap();
    for part in [
        "# Plan index: Word count",
        "## Code map\n",
        "- src/main.rs: fn main:1",
        "## Steps\n- 1. Step 1 [done]",
        "## Decisions\n(nothing here yet)",
        "## Interfaces\n- fn words src/lib.rs:10 (step 1)",
        "## Piece reports\n(nothing here yet)",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(std::fs::metadata(&file).unwrap().permissions().readonly());
    // The next update rewrites it.
    db::fact_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "decision",
        "decided for you: plain output, because simple",
        "",
    )
    .unwrap();
    build(&w.db, w.plan, &w.root).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("- step 1, the step: decided for you: plain output"),
        "{text}"
    );
    assert!(std::fs::metadata(&file).unwrap().permissions().readonly());
    // A database in memory writes no file.
    assert!(file_path(&Db::open_in_memory().unwrap(), 1).is_none());
}

#[test]
fn the_index_get_tool_answers_a_step_session() {
    let w = world(Db::open_in_memory().unwrap());
    let (_, s2) = two_steps(&w);
    let tools = RunTools::new(w.db.clone(), &w.root, "run1", s2.id, "sess1").unwrap();
    let got = tools
        .run_tool(
            "index_get",
            &json!({"section": "interfaces", "filter": "1"}),
        )
        .unwrap();
    assert_eq!(
        got,
        "## Interfaces (1)\n- fn words src/lib.rs:10 (step 1)\n- enum Format src/cli/out.rs:1 (step 1)"
    );
    let e = tools.run_tool("index_get", &json!({})).unwrap_err();
    assert!(e.starts_with("No section"), "{e}");
    let defs = crate::plan::v2::tools::definitions();
    let def = defs
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "index_get")
        .unwrap();
    assert_eq!(def["inputSchema"]["required"], json!(["section"]));
}
