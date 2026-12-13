use super::*;
use serde_json::json;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("src/a.rs"), "pub fn alpha() {}\npub fn beta() {}\n").unwrap();
    std::fs::write(d.join("src/b.rs"), "pub struct Gamma;\n").unwrap();
    std::fs::write(d.join("README.md"), "Readme\n").unwrap();
    dir
}

fn on(db: &Db) {
    let mut m = serde_json::Map::new();
    m.insert(SETTING.into(), json!(true));
    crate::settings::set_many(db, &m).unwrap();
}

fn bump(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    // Make sure the time differs even on a coarse clock.
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
}

#[test]
fn is_off_by_default_and_answers_nothing_then() {
    let db = Db::open_in_memory().unwrap();
    let dir = project();
    assert!(!enabled(&db));
    assert!(get(&db, dir.path(), "", "code_map", "").is_err());
    on(&db);
    assert!(enabled(&db));
}

#[test]
fn builds_the_whole_project_then_reads_only_changed_files() {
    let db = Db::open_in_memory().unwrap();
    on(&db);
    let dir = project();
    let first = update(&db, dir.path(), "").unwrap();
    assert_eq!((first.total, first.read), (2, 2));
    let map = get(&db, dir.path(), "", "code_map", "").unwrap();
    assert!(
        map.contains("src/a.rs") && map.contains("fn alpha:1") && map.contains("struct Gamma:1")
    );
    // Nothing changed: nothing is read.
    let again = update(&db, dir.path(), "").unwrap();
    assert_eq!((again.read, again.dropped), (0, 0));
    // One file changed, one added, one gone: only those are touched.
    bump(
        &dir.path().join("src/a.rs"),
        "pub fn alpha() {}\npub fn delta() {}\n",
    );
    std::fs::write(dir.path().join("src/c.rs"), "pub fn eps() {}\n").unwrap();
    std::fs::remove_file(dir.path().join("src/b.rs")).unwrap();
    let s = update(&db, dir.path(), "").unwrap();
    assert_eq!((s.read, s.dropped, s.total), (2, 1, 2));
    let map = get(&db, dir.path(), "", "code_map", "src/").unwrap();
    assert!(map.contains("fn delta:2") && map.contains("fn eps:1"));
    assert!(!map.contains("Gamma"));
    let recent = get(&db, dir.path(), "", "recent", "").unwrap();
    assert!(recent.contains("src/a.rs") && recent.contains("src/c.rs"));
    assert!(get(&db, dir.path(), "", "nope", "").is_err());
}

#[test]
fn writes_a_read_only_copy_under_the_db_dir() {
    let data = tempfile::tempdir().unwrap();
    let db = Db::open(&data.path().join("jagnar.db")).unwrap();
    on(&db);
    let dir = project();
    update(&db, dir.path(), "").unwrap();
    let file = file_path(&db, dir.path()).unwrap();
    assert!(
        file.canonicalize()
            .unwrap()
            .starts_with(data.path().canonicalize().unwrap())
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("fn alpha:1"));
    assert!(std::fs::metadata(&file).unwrap().permissions().readonly());
    // An update rewrites it.
    bump(&dir.path().join("src/a.rs"), "pub fn zeta() {}\n");
    update(&db, dir.path(), "").unwrap();
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("fn zeta:1")
    );
}

#[test]
fn chats_get_the_tool_only_with_the_setting_on() {
    let db = Db::open_in_memory().unwrap();
    let dir = project();
    let names = |db: &Db| -> Vec<String> {
        use crate::mcp::Tools;
        let server = crate::mcp::Server::new(dir.path()).with_memory(db.clone(), "p1");
        server
            .list()
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(!names(&db).contains(&"index_get".to_string()));
    on(&db);
    assert!(names(&db).contains(&"index_get".to_string()));
}

#[test]
fn the_handover_note_stays_short_over_five_handovers_when_on() {
    // Each session writes a note that holds the old note plus a lot of new work; the kept note is capped.
    let mut note = String::from("Handover note\nGoal: ship the cart.\nNext: tests.");
    let mut sizes = Vec::new();
    for round in 0..5 {
        let grown = format!(
            "{note}\n{}",
            (0..80)
                .map(|i| format!("Done in round {round}: step {i} changed src/file{i}.rs"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        note = compact_note(&grown);
        sizes.push(note.chars().count());
    }
    assert!(sizes.iter().all(|n| *n < NOTE_MAX + 200), "{sizes:?}");
    assert_eq!(sizes[4], sizes[3], "does not keep growing: {sizes:?}");
    assert!(note.contains("project index"));
    assert_eq!(compact_note(&note), note);
}

#[test]
fn the_handover_request_is_unchanged_when_off_and_short_when_on() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(
        crate::chat_handover::request_for(&db, 150_000),
        crate::chat_handover::request(150_000)
    );
    on(&db);
    let r = crate::chat_handover::request_for(&db, 150_000);
    assert!(r.starts_with(crate::chat_handover::HANDOVER_MARK) && r.contains("index_get"));
    assert!(!r.contains("what is done and checked"));
}
