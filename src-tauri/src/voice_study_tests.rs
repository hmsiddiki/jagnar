use super::*;
use crate::plan::v2::db::{NewGrant, decision_revoke, grant_remember, plan_open};

/// A test project: a README, a plan, a source file, a note and a decision; no index yet.
fn setup() -> (Db, tempfile::TempDir, String) {
    let db = Db::open_in_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("src")).unwrap();
    std::fs::create_dir_all(p.join("docs")).unwrap();
    std::fs::write(p.join("README.md"), "# Test app\nA small test editor.\n").unwrap();
    std::fs::write(
        p.join("docs/PLAN-TEST.md"),
        "# Test plan\n\n- [x] **1. Start**\n- [ ] **2. Window**\n- [ ] **3. Saving**\n",
    )
    .unwrap();
    std::fs::write(p.join("src/a.rs"), "fn alpha() {}\n").unwrap();
    std::fs::write(p.join("src/b.rs"), "fn beta() {}\n").unwrap();
    let id = crate::projects::add(&db, &p.display().to_string())
        .unwrap()
        .id;
    crate::memory::keep_owner_fact(&db, &id, "Deploy", "Deploys go to the test server.").unwrap();
    let plan = plan_open(&db, &id, "docs/PLAN-TEST.md", "Test plan").unwrap();
    grant_remember(
        &db,
        plan.id,
        &NewGrant {
            step_id: None,
            target_kind: "path",
            target: "/var/www",
            action: "deploy",
            granted_by: "owner",
            why: "",
        },
        "project",
        false,
        "yes deploy there",
    )
    .unwrap();
    (db, dir, id)
}

fn keep(db: &Db, id: &str, s: &Study) {
    save(
        db,
        id,
        "A small test editor; window and saving are open.",
        &s.sources,
    )
    .unwrap();
}

#[test]
fn a_project_without_an_index_gets_one_and_a_fresh_study() {
    let (db, dir, id) = setup();
    assert!(!crate::project_index::exists(&db, dir.path()));
    let s = study(&db, &id).unwrap();
    assert!(crate::project_index::exists(&db, dir.path()));
    // Built even with "Project index for chats" off, which stays off.
    assert!(!crate::project_index::enabled(&db));
    assert_eq!((s.state, s.built), ("new", true));
    assert!(
        s.material.contains("3 files") || s.material.contains("files;"),
        "{}",
        s.material
    );
    assert!(s.material.contains("A small test editor"));
    assert!(
        s.material
            .contains("1 steps done, 2 open. Open: 2. Window; 3. Saving"),
        "{}",
        s.material
    );
    assert!(s.material.contains("Deploys go to the test server"));
    assert!(s.material.contains("you allowed deploy path /var/www"));
    let kinds: HashSet<&str> = s.sources.iter().map(|x| x.kind.as_str()).collect();
    assert_eq!(kinds, HashSet::from(["readme", "plan", "note", "decision"]));
    // Studied again: the index is there now.
    assert!(!study(&db, &id).unwrap().built);
}

#[test]
fn an_unchanged_project_answers_from_the_kept_summary() {
    let (db, _dir, id) = setup();
    let s = study(&db, &id).unwrap();
    keep(&db, &id, &s);
    let again = study(&db, &id).unwrap();
    assert_eq!(again.state, "same");
    assert_eq!(
        again.summary,
        "A small test editor; window and saving are open."
    );
    assert!(again.material.is_empty() && again.sources.is_empty());
    assert!(again.made_at > 0);
}

#[test]
fn a_changed_file_is_studied_alone() {
    let (db, dir, id) = setup();
    keep(&db, &id, &study(&db, &id).unwrap());
    std::fs::write(
        dir.path().join("src/a.rs"),
        "fn alpha() {}\nfn gamma() {}\n",
    )
    .unwrap();
    let s = study(&db, &id).unwrap();
    assert_eq!(s.state, "changed");
    assert_eq!(s.changed, vec!["file src/a.rs".to_string()]);
    assert!(s.material.starts_with("Changed since the summary:"));
    assert!(s.material.contains("src/a.rs"));
    assert!(!s.material.contains("A small test editor"));
    assert!(!s.material.contains("Deploys go"));
    assert!(!s.material.contains("Test plan"));
    // Kept with the new stamp: the next mention is unchanged.
    keep(&db, &id, &s);
    assert_eq!(study(&db, &id).unwrap().state, "same");
}

#[test]
fn a_changed_note_is_studied_alone() {
    let (db, _dir, id) = setup();
    keep(&db, &id, &study(&db, &id).unwrap());
    // Edited in the same second: the words' fingerprint still shows it.
    crate::memory::keep_owner_fact(&db, &id, "Deploy", "Deploys go to the live server now.")
        .unwrap();
    let s = study(&db, &id).unwrap();
    assert_eq!(s.state, "changed");
    assert_eq!(s.changed, vec!["note Deploy".to_string()]);
    assert!(s.material.contains("live server now"));
    assert!(!s.material.contains("A small test editor") && !s.material.contains("Test plan"));
}

#[test]
fn a_changed_plan_is_studied_alone() {
    let (db, dir, id) = setup();
    keep(&db, &id, &study(&db, &id).unwrap());
    std::fs::write(
        dir.path().join("docs/PLAN-TEST.md"),
        "# Test plan\n\n- [x] **1. Start**\n- [x] **2. Window**\n- [ ] **3. Saving**\n",
    )
    .unwrap();
    let s = study(&db, &id).unwrap();
    assert_eq!(s.state, "changed");
    // The plan is also a changed file of the index.
    assert!(
        s.changed.contains(&"plan PLAN-TEST.md".to_string()),
        "{:?}",
        s.changed
    );
    assert!(s.material.contains("2 steps done, 1 open. Open: 3. Saving"));
    assert!(!s.material.contains("Deploys go") && !s.material.contains("A small test editor"));
}

#[test]
fn a_gone_source_counts_as_changed() {
    let (db, dir, id) = setup();
    keep(&db, &id, &study(&db, &id).unwrap());
    std::fs::write(dir.path().join("src/b.rs"), "fn beta() {}\nfn delta() {}\n").unwrap();
    let s = study(&db, &id).unwrap();
    keep(&db, &id, &s);
    assert!(s.sources.iter().any(|x| x.id == "src/b.rs"));
    std::fs::remove_file(dir.path().join("src/b.rs")).unwrap();
    let s = study(&db, &id).unwrap();
    assert_eq!(s.state, "changed");
    assert_eq!(s.gone, vec!["file src/b.rs".to_string()]);
    assert!(s.material.contains("No longer there: file src/b.rs."));
    assert!(!s.sources.iter().any(|x| x.id == "src/b.rs"));
    // A decision taken back is gone too.
    keep(&db, &id, &s);
    let d = crate::plan::v2::db::decisions_of_project(&db, &id).unwrap();
    decision_revoke(&db, &id, d[0].id, "no more").unwrap();
    let s = study(&db, &id).unwrap();
    assert_eq!((s.state, s.gone.len()), ("changed", 1));
    assert!(s.gone[0].starts_with("decision deploy"));
}

#[test]
fn a_kept_source_pushed_out_by_newer_ones_is_not_a_change() {
    let (db, _dir, id) = setup();
    keep(&db, &id, &study(&db, &id).unwrap());
    // NOTES newer notes push the first one out of what is shown; it is still there unchanged.
    for i in 0..NOTES {
        crate::memory::keep_owner_fact(&db, &id, &format!("Fact {i}"), "Something.").unwrap();
    }
    db.conn()
        .execute(
            "UPDATE memory SET updated_at = updated_at + 10 WHERE title LIKE 'Fact%'",
            [],
        )
        .unwrap();
    let s = study(&db, &id).unwrap();
    assert_eq!(s.state, "changed");
    assert_eq!(s.changed.len(), NOTES);
    assert!(s.gone.is_empty());
    assert!(!s.material.contains("Deploys go"));
}

#[test]
fn the_caps_hold() {
    let (db, dir, id) = setup();
    let p = dir.path();
    std::fs::write(p.join("README.md"), "word ".repeat(5000)).unwrap();
    for i in 0..10 {
        let steps: String = (0..80)
            .map(|n| format!("- [ ] **{n}. A long open step {i}**\n"))
            .collect();
        std::fs::write(
            p.join(format!("docs/PLAN-{i}.md")),
            format!("# Plan {i}\n{steps}"),
        )
        .unwrap();
    }
    for i in 0..30 {
        crate::memory::keep_owner_fact(&db, &id, &format!("Fact {i}"), &"long words ".repeat(100))
            .unwrap();
    }
    crate::project_index::update(&db, p, &id).unwrap();
    for i in 0..40 {
        std::fs::write(p.join(format!("src/f{i}.rs")), format!("fn f{i}() {{}}\n")).unwrap();
    }
    let s = study(&db, &id).unwrap();
    assert!(s.material.chars().count() <= MATERIAL_MAX);
    let count = |k: &str| s.sources.iter().filter(|x| x.kind == k).count();
    assert_eq!(count("plan"), PLANS);
    assert_eq!(count("note"), NOTES);
    assert_eq!(count("file"), RECENT_FILES);
    assert!(
        s.material
            .lines()
            .all(|l| l.chars().count() <= PLAN_MAX + 2)
    );
    // Every part shown fits, so every one is a source.
    assert_eq!(s.sources.len(), 1 + PLANS + NOTES + RECENT_FILES + 1);
    let kept = save(&db, &id, &"summary words ".repeat(200), &s.sources).unwrap();
    assert!(kept.chars().count() <= SUMMARY_MAX);
    assert!(save(&db, &id, "  ", &s.sources).is_err());
}

#[test]
fn a_plan_digest_reads_title_and_steps() {
    let d = plan_digest(
        "docs/PLAN-X.md",
        "# X plan\n- [x] **1. A**\n- [ ] **2. B**\n",
    );
    assert_eq!(
        d,
        "Plan docs/PLAN-X.md: X plan. 1 steps done, 1 open. Open: 2. B"
    );
    assert_eq!(
        plan_digest("TODO.md", "# Todo\n- [x] one\n"),
        "Plan TODO.md: Todo. all 1 steps done."
    );
    assert_eq!(
        plan_digest("PLAN.md", "Just words\nmore"),
        "Plan PLAN.md. Just words more"
    );
}
