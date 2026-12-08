//! Return points: the project's database is found in its own config, a rewind puts files (text and binary) and the
//! database back, asks first when files changed after the run, keeps the run's own log, and only the last few
//! points per project are kept.

use super::*;
use std::fs;

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

fn run_id() -> String {
    format!("t{}", uuid::Uuid::new_v4().simple())
}

#[test]
fn the_database_login_is_read_from_the_projects_own_config() {
    let t = tempfile::tempdir().unwrap();
    assert_eq!(find_db(t.path()), None);

    write(
        t.path(),
        "config.php",
        b"<?php\nreturn array (\n  'db_host' => '127.0.0.1',\n  'db_name' => 'shop',\n  'db_user' => 'root',\n  'db_pass' => 'x\"y',\n);\n",
    );
    let l = find_db(t.path()).unwrap();
    assert_eq!(
        (
            l.kind.as_str(),
            l.host.as_str(),
            l.name.as_str(),
            l.user.as_str(),
            l.pass.as_str(),
            l.from.as_str()
        ),
        ("mysql", "127.0.0.1", "shop", "root", "x\"y", "config.php")
    );

    write(
        t.path(),
        "wp-config.php",
        b"<?php\ndefine( 'DB_NAME', 'blog' );\ndefine('DB_USER', 'wp');\ndefine('DB_PASSWORD', 'pw');\ndefine('DB_HOST', 'localhost:3307');\n",
    );
    let l = find_db(t.path()).unwrap();
    assert_eq!(
        (
            l.name.as_str(),
            l.host.as_str(),
            l.port.as_str(),
            l.from.as_str()
        ),
        ("blog", "localhost", "3307", "wp-config.php")
    );

    write(
        t.path(),
        ".env",
        b"APP_NAME=x\nDB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3306\nDB_DATABASE=\"app\"\nDB_USERNAME=app\nDB_PASSWORD='s3'\n",
    );
    let l = find_db(t.path()).unwrap();
    assert_eq!(
        (
            l.name.as_str(),
            l.port.as_str(),
            l.pass.as_str(),
            l.from.as_str()
        ),
        ("app", "3306", "s3", ".env")
    );

    // SQLite: the file must be there.
    write(t.path(), ".env", b"DB_CONNECTION=sqlite\n");
    assert_eq!(
        find_db(t.path()).map(|l| l.from),
        Some("wp-config.php".into())
    );
    write(t.path(), "database/database.sqlite", b"SQLite format 3\0");
    let l = find_db(t.path()).unwrap();
    assert_eq!(
        (l.kind.as_str(), l.name.as_str()),
        ("sqlite", "database.sqlite")
    );
}

#[test]
fn a_rewind_puts_text_and_binary_files_back_moves_added_ones_aside_and_keeps_the_runs_log() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let plan = "plans/FIX.md";
    write(root, plan, b"- [ ] **1. Fix**\n");
    write(root, "src/a.php", b"<?php // a\n");
    write(root, "img/logo.png", &[0x89, b'P', b'N', b'G', 0, 1, 2, 3]);
    let snap = crate::snapshots::take(root, &["plans".into()]).unwrap();
    let id = run_id();
    let p = save(root, &id, plan, &snap.id, &["plans".into()]).unwrap();
    assert!(p.db.is_none() && p.db_note.is_empty());
    assert!(said(&p).contains("Rewind to before this run"));

    // The run's work.
    write(root, plan, b"- [x] **1. Fix**\n");
    write(root, "src/a.php", b"<?php // b\n");
    write(root, "img/logo.png", &[0x89, b'P', b'N', b'G', 9, 9]);
    write(root, "src/new.php", b"<?php // new\n");
    let logs = crate::plan::guidance::log_dir(plan);
    write(root, &format!("{logs}/RUN.md"), b"step 1 done\n");
    close(root, &id).unwrap();
    assert!(info(&id).unwrap().files);

    let r = rewind(root, &id, false).unwrap();
    assert!(r.done && r.asked.is_empty(), "{r:?}");
    assert_eq!(fs::read(root.join("src/a.php")).unwrap(), b"<?php // a\n");
    assert_eq!(
        fs::read(root.join("img/logo.png")).unwrap(),
        vec![0x89, b'P', b'N', b'G', 0, 1, 2, 3],
        "binary files go back too"
    );
    assert_eq!(fs::read(root.join(plan)).unwrap(), b"- [ ] **1. Fix**\n");
    assert!(!root.join("src/new.php").exists());
    assert!(
        Path::new(&r.moved_to).join("src/new.php").exists(),
        "added files are moved aside, not deleted"
    );
    assert!(
        root.join(format!("{logs}/RUN.md")).exists(),
        "the run's own log stays"
    );
    assert!(r.said.starts_with("4 files put back"), "{}", r.said);
    assert!(info(&id).unwrap().rewound_at.is_some());
}

#[test]
fn files_changed_after_the_run_are_named_first_and_go_back_only_with_a_yes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "a.txt", b"before\n");
    let snap = crate::snapshots::take(root, &[]).unwrap();
    let id = run_id();
    save(root, &id, "PLAN.md", &snap.id, &[]).unwrap();
    write(root, "a.txt", b"by the run\n");
    close(root, &id).unwrap();
    // The owner's own change after the run.
    write(root, "b.txt", b"mine\n");

    let r = rewind(root, &id, false).unwrap();
    assert!(!r.done);
    assert_eq!(r.asked, vec!["b.txt".to_string()]);
    assert_eq!(
        fs::read(root.join("a.txt")).unwrap(),
        b"by the run\n",
        "nothing done yet"
    );

    let r = rewind(root, &id, true).unwrap();
    assert!(r.done);
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"before\n");
    assert!(!root.join("b.txt").exists());
}

#[test]
fn a_sqlite_database_is_saved_with_the_point_and_put_back_by_the_rewind() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, ".env", b"DB_CONNECTION=sqlite\n");
    // Bigger than a snapshot keeps, so only the return point's own copy can put it back.
    let big = vec![7u8; (crate::snapshots::MAX_TEXT_BYTES + 10) as usize];
    write(root, "database/database.sqlite", &big);
    let snap = crate::snapshots::take(root, &[]).unwrap();
    let id = run_id();
    let p = save(root, &id, "PLAN.md", &snap.id, &[]).unwrap();
    assert_eq!(
        p.db.as_ref().map(|d| d.name.as_str()),
        Some("database.sqlite")
    );
    assert!(said(&p).contains("its database database.sqlite"));
    assert_eq!(info(&id).unwrap().db, "database.sqlite");

    write(root, "database/database.sqlite", b"changed by the run");
    close(root, &id).unwrap();
    let r = rewind(root, &id, false).unwrap();
    assert!(r.done, "{r:?}");
    assert_eq!(
        fs::read(root.join("database/database.sqlite")).unwrap(),
        big
    );
    assert!(
        r.db.starts_with("the database database.sqlite is back"),
        "{}",
        r.db
    );
    // The database as it was just before the rewind is kept beside the point.
    let kept = fs::read_dir(point_dir(&id).unwrap())
        .unwrap()
        .flatten()
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("before-rewind-")
        });
    assert!(kept);
}

#[test]
fn only_the_last_few_points_of_a_project_are_kept_and_their_snapshots_are_pinned() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "a.txt", b"x\n");
    let mut ids = vec![];
    let canon = root.canonicalize().unwrap().to_string_lossy().to_string();
    for i in 0..(KEEP_PER_PROJECT + 2) {
        let snap = crate::snapshots::take(root, &[]).unwrap();
        let id = format!("{}-{i}", run_id());
        // Older points first.
        store(&Point {
            run_id: id.clone(),
            root: canon.clone(),
            plan_file: "PLAN.md".into(),
            at: 1_000 + i as u64,
            snapshot: snap.id.clone(),
            ..Default::default()
        })
        .unwrap();
        ids.push((id, snap.id));
    }
    // The pruning happens on the next save or close.
    close(root, &ids.last().unwrap().0).unwrap();
    let left: Vec<bool> = ids.iter().map(|(id, _)| load(id).is_some()).collect();
    assert_eq!(left.iter().filter(|x| **x).count(), KEEP_PER_PROJECT);
    assert!(!left[0] && !left[1] && left[2]);
    let pins =
        fs::read_to_string(crate::paths::data_dir().join("snapshots").join("pinned")).unwrap();
    assert!(pins.contains(&ids.last().unwrap().1));
    assert!(!pins.contains(&ids[0].1));
}

#[test]
fn another_projects_point_is_refused() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    write(a.path(), "x.txt", b"x\n");
    let snap = crate::snapshots::take(a.path(), &[]).unwrap();
    let id = run_id();
    save(a.path(), &id, "PLAN.md", &snap.id, &[]).unwrap();
    assert!(
        rewind(b.path(), &id, true)
            .unwrap_err()
            .contains("another project")
    );
}

/// Live MySQL/MariaDB round trip on a throwaway database (opt-in): JAGNAR_RP_PROJECT names a scratch folder whose
/// config.php has a local login and db_name jagnar_rp_scratch. The database is dropped at the end.
#[test]
#[ignore]
fn live_mysql_dump_and_rewind_on_a_scratch_database() {
    let Ok(dir) = std::env::var("JAGNAR_RP_PROJECT") else {
        return;
    };
    let root = PathBuf::from(dir);
    let l = find_db(&root).expect("a login in config.php");
    assert_eq!(l.name, "jagnar_rp_scratch", "only a scratch database");
    let sql = |text: &str| {
        let f = root.join("q.sql");
        fs::write(&f, text).unwrap();
        let mut nameless = l.clone();
        nameless.name.clear();
        load_dump(&nameless, &f).unwrap();
    };
    let rows = || {
        let f = root.join("check.sql");
        dump(&l, &f).unwrap();
        let t = fs::read_to_string(&f).unwrap();
        let _ = fs::remove_file(&f);
        t
    };
    sql(
        "DROP DATABASE IF EXISTS jagnar_rp_scratch; CREATE DATABASE jagnar_rp_scratch; USE jagnar_rp_scratch; CREATE TABLE t (id INT PRIMARY KEY, v VARCHAR(20)); INSERT INTO t VALUES (1,'before');",
    );
    write(&root, "a.txt", b"before\n");
    let snap = crate::snapshots::take(&root, &[]).unwrap();
    let id = run_id();
    let p = save(&root, &id, "PLAN.md", &snap.id, &[]).unwrap();
    assert!(
        p.db.as_ref().is_some_and(|d| d.bytes > 0),
        "{:?} {}",
        p.db,
        p.db_note
    );

    sql(
        "USE jagnar_rp_scratch; UPDATE t SET v='by the run' WHERE id=1; CREATE TABLE added (x INT);",
    );
    write(&root, "a.txt", b"by the run\n");
    assert!(rows().contains("by the run"));
    close(&root, &id).unwrap();

    let r = rewind(&root, &id, false).unwrap();
    assert!(r.done, "{r:?}");
    let now = rows();
    assert!(
        now.contains("'before'") && !now.contains("by the run"),
        "the row is back"
    );
    assert!(
        !now.contains("CREATE TABLE `added`"),
        "the table the run added is gone"
    );
    assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"before\n");
    sql("DROP DATABASE IF EXISTS jagnar_rp_scratch;");
    let _ = fs::remove_file(root.join("q.sql"));
}

/// Step 35: files outside the project the run wrote go back with the rewind (originals from the point, new ones
/// moved aside), and one changed again after the run is named first.
#[test]
fn a_rewind_puts_outside_files_back_and_asks_when_one_changed_after_the_run() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("proj");
    let out = t.path().join("outside");
    fs::create_dir_all(&root).unwrap();
    write(&out, "conf.ini", b"before\n");
    write(&root, "a.txt", b"a\n");
    let snap = crate::snapshots::take(&root, &[]).unwrap();
    let id = run_id();
    save(&root, &id, "PLAN.md", &snap.id, &[]).unwrap();

    // The run, under Auto: the originals are kept before each write.
    assert_eq!(
        keep_outside(&id, &out.join("conf.ini")).unwrap(),
        "kept the original"
    );
    assert_eq!(
        keep_outside(&id, &out.join("new.txt")).unwrap(),
        "a new file"
    );
    assert_eq!(
        keep_outside(&id, &out.join("conf.ini")).unwrap(),
        "already kept"
    );
    write(&out, "conf.ini", b"by the run\n");
    write(&out, "new.txt", b"new\n");
    close(&root, &id).unwrap();

    // Someone changes it again after the run: asked first, nothing done.
    write(&out, "conf.ini", b"by the owner\n");
    let r = rewind(&root, &id, false).unwrap();
    assert!(!r.done);
    assert_eq!(
        r.asked,
        vec![out.join("conf.ini").to_string_lossy().to_string()]
    );
    assert_eq!(fs::read(out.join("conf.ini")).unwrap(), b"by the owner\n");

    let r = rewind(&root, &id, true).unwrap();
    assert!(r.done, "{r:?}");
    assert_eq!(fs::read(out.join("conf.ini")).unwrap(), b"before\n");
    assert!(!out.join("new.txt").exists());
    assert!(
        r.said.contains("2 files outside the project put back"),
        "{}",
        r.said
    );
    let aside = r
        .said
        .split("kept in ")
        .nth(1)
        .unwrap()
        .trim_end_matches(['.', ')']);
    let names: Vec<String> = fs::read_dir(aside)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(names.iter().any(|n| n.ends_with("conf.ini")), "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("new.txt")), "{names:?}");
}
