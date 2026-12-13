//! Copy-first: the copy is made beside the project, the work reaches the project only when every step is done, a
//! kept copy can be applied or thrown away, the copy's config names its own database and address and the real ones
//! come back when applied, and a folder that is not a Jagnar copy is never replaced.

use super::*;
use std::fs;

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

fn run_id() -> String {
    format!("c{}", uuid::Uuid::new_v4().simple())
}

/// A project folder inside its own temp folder, so its copy goes beside it there.
fn project() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let real = t.path().join("site");
    fs::create_dir_all(&real).unwrap();
    (t, real)
}

#[test]
fn with_every_step_done_the_copys_work_is_applied_and_the_copy_is_removed() {
    let (_t, real) = project();
    write(&real, "a.php", b"<?php // a\n");
    write(&real, "old.php", b"<?php // old\n");
    write(&real, ".git/HEAD", b"ref: refs/heads/main\n");
    let id = run_id();
    let st = make(&real, &id, &[]).unwrap();
    let copy = PathBuf::from(&st.copy);
    assert!(copy.ends_with("site-jagnar-copy"), "{}", st.copy);
    assert!(copy.join(MARKER).exists());
    assert!(!copy.join(".git").exists(), "git history is not copied");
    assert!(st.said.contains("only when every step is done"));
    assert!(
        !st.copy.contains("?") && !st.said.contains("?\\"),
        "plain paths: {}",
        st.copy
    );

    // The run's work, on the copy only.
    write(&copy, "a.php", b"<?php // fixed\n");
    write(&copy, "src/new.php", b"<?php // new\n");
    write(&copy, "logo.png", &[0x89, b'P', b'N', b'G', 1]);
    fs::remove_file(copy.join("old.php")).unwrap();
    assert_eq!(
        fs::read(real.join("a.php")).unwrap(),
        b"<?php // a\n",
        "the project is untouched meanwhile"
    );

    let said = finish(&id, true).unwrap();
    assert!(
        said.starts_with("Applied to the project: 4 files"),
        "{said}"
    );
    assert_eq!(fs::read(real.join("a.php")).unwrap(), b"<?php // fixed\n");
    assert_eq!(
        fs::read(real.join("src/new.php")).unwrap(),
        b"<?php // new\n"
    );
    assert_eq!(
        fs::read(real.join("logo.png")).unwrap(),
        vec![0x89, b'P', b'N', b'G', 1]
    );
    assert!(!real.join("old.php").exists());
    assert!(!real.join(MARKER).exists());
    assert!(!copy.exists(), "the copy is removed");
    assert_eq!(info(&id).unwrap().status, "applied");
}

#[test]
fn a_run_that_did_not_finish_keeps_the_copy_until_the_owner_applies_or_throws_it_away() {
    let (_t, real) = project();
    write(&real, "a.php", b"a\n");
    let id = run_id();
    let st = make(&real, &id, &[]).unwrap();
    let copy = PathBuf::from(&st.copy);
    write(&copy, "a.php", b"b\n");
    let said = finish(&id, false).unwrap();
    assert!(
        said.starts_with("Not every step is done, so the project was not changed."),
        "{said}"
    );
    assert_eq!(fs::read(real.join("a.php")).unwrap(), b"a\n");
    assert!(copy.exists());
    assert_eq!(info(&id).unwrap().status, "kept");

    let said = throw_away(&id).unwrap();
    assert!(said.contains("the project was not changed"));
    assert!(!copy.exists());
    assert_eq!(fs::read(real.join("a.php")).unwrap(), b"a\n");
    assert!(apply(&id).unwrap_err().contains("already thrown"));

    // Apply anyway, on another kept copy.
    let id = run_id();
    let st = make(&real, &id, &[]).unwrap();
    write(Path::new(&st.copy), "a.php", b"c\n");
    finish(&id, false).unwrap();
    apply(&id).unwrap();
    assert_eq!(fs::read(real.join("a.php")).unwrap(), b"c\n");
}

#[test]
fn a_folder_that_is_not_a_jagnar_copy_is_never_replaced() {
    let (t, real) = project();
    write(&real, "a.txt", b"a\n");
    write(&t.path().join("site-jagnar-copy"), "mine.txt", b"owner's\n");
    let e = make(&real, &run_id(), &[]).unwrap_err();
    assert!(e.contains("is not a Jagnar copy"), "{e}");
    assert!(t.path().join("site-jagnar-copy/mine.txt").exists());
}

#[test]
fn the_copys_config_names_its_own_database_and_address_and_the_real_ones_come_back() {
    let text = "<?php\nreturn array (\n  'db_name' => 'shop',\n  'site_url' => 'https://aloelo.dev/site',\n);\n";
    let (u_real, u_copy) = urls(text, "site", "site-jagnar-copy").unwrap();
    assert_eq!(
        (u_real.as_str(), u_copy.as_str()),
        (
            "https://aloelo.dev/site",
            "https://aloelo.dev/site-jagnar-copy"
        )
    );
    assert_eq!(
        urls("'site_url' => 'https://x.dev/website'", "site", "c"),
        None,
        "only the whole folder name"
    );
    let l = DbLogin {
        name: "shop".into(),
        ..Default::default()
    };
    let swapped = swap_db_name(text, "config.php", &l, "shop_jagnar_copy");
    assert!(
        swapped.contains("'db_name' => 'shop_jagnar_copy'"),
        "{swapped}"
    );
    let env = "DB_CONNECTION=mysql\nDB_DATABASE=shop\nAPP_URL=http://localhost/site\n";
    assert!(swap_db_name(env, ".env", &l, "x").contains("DB_DATABASE=x\n"));
    let wp = "define( 'DB_NAME', 'shop' );";
    assert_eq!(
        swap_db_name(wp, "wp-config.php", &l, "x"),
        "define( 'DB_NAME', 'x' );"
    );

    // A step that changed the copy's config: applied with the real name and address back.
    let st = CopyState {
        configs: vec!["config.php".into()],
        db_real: "shop".into(),
        db_copy: "shop_jagnar_copy".into(),
        url_real: u_real,
        url_copy: u_copy,
        ..Default::default()
    };
    let copy_text = "'db_name' => 'shop_jagnar_copy',\n'site_url' => 'https://aloelo.dev/site-jagnar-copy',\n'new' => 1,\n";
    let back = String::from_utf8(back_to_real(
        &st,
        "config.php",
        copy_text.as_bytes().to_vec(),
    ))
    .unwrap();
    assert_eq!(
        back,
        "'db_name' => 'shop',\n'site_url' => 'https://aloelo.dev/site',\n'new' => 1,\n"
    );
    assert_eq!(
        back_to_real(&st, "other.php", b"shop_jagnar_copy".to_vec()),
        b"shop_jagnar_copy"
    );
}

/// Live MySQL/MariaDB (opt-in): JAGNAR_CF_PROJECT names a scratch project folder whose config.php has a local login,
/// db_name jagnar_cf_scratch and a site_url ending in the folder's name. Both databases are dropped at the end.
#[test]
#[ignore]
fn live_mysql_copy_first_applies_the_copys_database() {
    let Ok(dir) = std::env::var("JAGNAR_CF_PROJECT") else {
        return;
    };
    let real = PathBuf::from(dir);
    let l = rp::find_db(&real).expect("a login");
    assert_eq!(l.name, "jagnar_cf_scratch", "only a scratch database");
    let at = real.parent().unwrap().to_path_buf();
    rp::run_sql(&l, &at, "DROP DATABASE IF EXISTS jagnar_cf_scratch; CREATE DATABASE jagnar_cf_scratch; USE jagnar_cf_scratch; CREATE TABLE t (id INT PRIMARY KEY, v VARCHAR(80)); INSERT INTO t VALUES (1,'https://aloelo.dev/cfsite/page');").unwrap();
    let id = run_id();
    let st = make(&real, &id, &[]).unwrap();
    assert_eq!(st.db_copy, "jagnar_cf_scratch_jagnar_copy");
    let cfg = fs::read_to_string(Path::new(&st.copy).join("config.php")).unwrap();
    assert!(
        cfg.contains("jagnar_cf_scratch_jagnar_copy") && cfg.contains("/cfsite-jagnar-copy"),
        "{cfg}"
    );
    let dump = |name: &str| {
        let f = at.join("cf-check.sql");
        rp::dump_as(
            &DbLogin {
                name: name.into(),
                ..l.clone()
            },
            &f,
            false,
        )
        .unwrap();
        let t = fs::read_to_string(&f).unwrap();
        let _ = fs::remove_file(&f);
        t
    };
    assert!(
        dump(&st.db_copy).contains("/cfsite-jagnar-copy/page"),
        "the copy's rows name the copy's address"
    );
    rp::run_sql(
        &l,
        &at,
        "USE jagnar_cf_scratch_jagnar_copy; INSERT INTO t VALUES (2,'by the run');",
    )
    .unwrap();
    assert!(
        !dump("jagnar_cf_scratch").contains("by the run"),
        "the real database is untouched meanwhile"
    );
    let said = finish(&id, true).unwrap();
    assert!(said.contains("now holds the copy's changes"), "{said}");
    let now = dump("jagnar_cf_scratch");
    assert!(
        now.contains("by the run") && now.contains("'https://aloelo.dev/cfsite/page'"),
        "{now}"
    );
    assert!(
        !fs::read_to_string(real.join("config.php"))
            .unwrap()
            .contains("jagnar_copy")
    );
    rp::run_sql(&l, &at, "DROP DATABASE IF EXISTS jagnar_cf_scratch; DROP DATABASE IF EXISTS jagnar_cf_scratch_jagnar_copy;").unwrap();
}

/// Gate run 2026-12-02: the check's verdict said "test on https://aloelo.dev/qpgate" while the work was on the copy.
/// Every step is told the copy's address and database.
#[test]
fn every_step_is_told_to_test_the_copys_site_and_database() {
    let st = CopyState {
        copy: r"E:\www\qpgate-jagnar-copy".into(),
        url_real: "https://aloelo.dev/qpgate".into(),
        url_copy: "https://aloelo.dev/qpgate-jagnar-copy".into(),
        db_real: "qpgate".into(),
        db_copy: "qpgate_jagnar_copy".into(),
        ..Default::default()
    };
    let n = step_note(&st);
    assert!(n.contains("Test on the copy's site at https://aloelo.dev/qpgate-jagnar-copy, not on https://aloelo.dev/qpgate"), "{n}");
    assert!(
        n.contains("The copy's database is qpgate_jagnar_copy (not qpgate)."),
        "{n}"
    );
    assert!(
        !step_note(&CopyState {
            copy: "c".into(),
            ..Default::default()
        })
        .contains("site")
    );
}

/// Gate run 2 (2026-12-02): Claude Code's own Auto check refused a temporary admin in the copy's database and curl on the
/// copy's site, and the run asked the owner for a login. The copy run's sessions now tell that check what the copy is,
/// and keep the real project, database and site outside it; the step note says to make the login itself.
#[test]
fn the_agents_own_check_learns_the_copy_is_the_runs_test_bed_and_the_real_project_is_not() {
    let st = CopyState {
        real: r"E:\www\qpgate".into(),
        copy: r"E:\www\qpgate-jagnar-copy".into(),
        url_real: "https://aloelo.dev/qpgate".into(),
        url_copy: "https://aloelo.dev/qpgate-jagnar-copy".into(),
        db_real: "qpgate".into(),
        db_copy: "qpgate_jagnar_copy".into(),
        ..Default::default()
    };
    let (env, allow) = auto_mode_note(&st);
    assert!(
        env.contains(
            r"in the folder E:\www\qpgate-jagnar-copy, with its own database qpgate_jagnar_copy"
        ),
        "{env}"
    );
    assert!(
        env.contains("its own local site at https://aloelo.dev/qpgate-jagnar-copy"),
        "{env}"
    );
    assert!(
        env.contains(r"never to be changed: the real project folder E:\www\qpgate, the database qpgate, the site https://aloelo.dev/qpgate."),
        "{env}"
    );
    assert!(allow.starts_with("Scratch Copy Testing:"), "{allow}");
    assert!(allow.contains("temporary admin"), "{allow}");
    assert!(
        allow.contains("Does not cover the real project folder"),
        "{allow}"
    );
    let n = step_note(&st);
    assert!(
        n.contains("never ask the owner for a login to the copy")
            && n.contains("nothing outside the copy is changed (another project's notes or memory"),
        "{n}"
    );
}

/// Found 2026-12-03: a copy-first run that stopped with steps left was resumed by making a NEW copy from the real
/// project, so the copy's done steps were left behind. A run that goes on finds its plan's copy while that copy still
/// holds unfinished work; an applied or thrown copy, another project's copy, or a missing folder is never taken.
#[test]
fn a_run_that_goes_on_takes_its_unfinished_copy_and_nothing_else() {
    let (t, real) = project();
    write(&real, "a.php", b"a\n");
    let id = run_id();
    let st = make(&real, &id, &[]).unwrap();
    write(Path::new(&st.copy), "a.php", b"step 4 done\n");
    finish(&id, false).unwrap();
    assert_eq!(info(&id).unwrap().status, "kept");

    let back = going_on(&id, &real).expect("the kept copy");
    assert_eq!(back.copy, st.copy);
    assert_eq!(info(&id).unwrap().status, "working");
    assert_eq!(
        fs::read(Path::new(&back.copy).join("a.php")).unwrap(),
        b"step 4 done\n"
    );
    // The same project written another way (a verbatim path on Windows) is still the same project.
    assert!(going_on(&id, &plain(&fs::canonicalize(&real).unwrap())).is_some());

    // Not another project's, and not once thrown away.
    let other = t.path().join("other");
    fs::create_dir_all(&other).unwrap();
    assert!(going_on(&id, &other).is_none());
    throw_away(&id).unwrap();
    assert!(going_on(&id, &real).is_none());

    // Not once applied.
    let id = run_id();
    make(&real, &id, &[]).unwrap();
    finish(&id, true).unwrap();
    assert!(going_on(&id, &real).is_none());
    assert!(going_on("no-such-copy", &real).is_none());
}

/// Gate run 2026-12-03: the copy's short addresses gave 404, the local nginx had a rule for the real folder only.
#[test]
fn the_real_sites_web_rule_without_one_for_the_copy_is_named_with_the_copys_rule() {
    let conf = "server {\n  location / {\n  }\n  location /qpfixbase { try_files $uri $uri/ /qpfixbase/index.php?$args; }\n}\n";
    assert_eq!(
        web_rule_in(conf, "qpfixbase", "qpfixbase-jagnar-copy"),
        Some((
            4,
            "location /qpfixbase-jagnar-copy { try_files $uri $uri/ /qpfixbase-jagnar-copy/index.php?$args; }".into()
        ))
    );
    // The copy has its own rule already, or the real site has none: nothing to say.
    let both = format!(
        "{conf}location /qpfixbase-jagnar-copy {{ try_files $uri /qpfixbase-jagnar-copy/index.php; }}\n"
    );
    assert_eq!(
        web_rule_in(&both, "qpfixbase", "qpfixbase-jagnar-copy"),
        None
    );
    assert_eq!(web_rule_in(conf, "qpgate", "qpgate-jagnar-copy"), None);
    // A longer name that starts the same is another site.
    assert_eq!(
        web_rule_in(
            "location /qpfixbase2 { }\n",
            "qpfixbase",
            "qpfixbase-jagnar-copy"
        ),
        None
    );
}

#[test]
fn a_rule_written_as_a_block_is_given_whole() {
    let conf = "location /qpfixbase {\n\t\ttry_files $uri $uri/ /qpfixbase/index.php?$args;\n}\n";
    assert_eq!(
        web_rule_in(conf, "qpfixbase", "qpfixbase-jagnar-copy"),
        Some((
            1,
            "location /qpfixbase-jagnar-copy { try_files $uri $uri/ /qpfixbase-jagnar-copy/index.php?$args; }".into()
        ))
    );
}

#[test]
fn applying_keeps_what_the_owner_changed_in_the_project_meanwhile() {
    let (_t, real) = project();
    let base = b"- [ ] **1. One**\n- [ ] **2. Two**\n- [ ] **3. Three**\n";
    write(&real, "PLAN.md", base);
    write(&real, "a.php", b"a1\na2\na3\na4\n");
    write(&real, "gone.txt", b"bye\n");
    let id = run_id();
    let st = make(&real, &id, &[]).unwrap();
    let copy = PathBuf::from(&st.copy);

    // The run marks step 1 done; the owner adds a step 4 in the project meanwhile: both are kept.
    write(
        &copy,
        "PLAN.md",
        b"- [x] **1. One**\n- [ ] **2. Two**\n- [ ] **3. Three**\n",
    );
    write(
        &real,
        "PLAN.md",
        b"- [ ] **1. One**\n- [ ] **2. Two**\n- [ ] **3. Three**\n- [ ] **4. Four**\n",
    );
    // The same line changed differently: the owner's stays, the run's goes beside it.
    write(&copy, "a.php", b"a1\nRUN\na3\na4\n");
    write(&real, "a.php", b"a1\nOWNER\na3\na4\n");
    // The run deleted a file the owner changed: the owner's file stays.
    fs::remove_file(copy.join("gone.txt")).unwrap();
    write(&real, "gone.txt", b"still here\n");

    let said = finish(&id, true).unwrap();
    assert_eq!(
        fs::read_to_string(real.join("PLAN.md")).unwrap(),
        "- [x] **1. One**\n- [ ] **2. Two**\n- [ ] **3. Three**\n- [ ] **4. Four**\n"
    );
    assert_eq!(
        fs::read_to_string(real.join("a.php")).unwrap(),
        "a1\nOWNER\na3\na4\n"
    );
    assert_eq!(
        fs::read_to_string(real.join("a.php.jagnar-copy")).unwrap(),
        "a1\nRUN\na3\na4\n"
    );
    assert_eq!(
        fs::read_to_string(real.join("gone.txt")).unwrap(),
        "still here\n"
    );
    assert!(said.contains("not written over: a.php"), "{said}");
    assert!(said.contains("gone.txt (the run deleted it"), "{said}");
}
