use super::*;
use crate::tasks::Job;

const HOUR: i64 = 3600 * 1000;

/// 2026-12-22 10:00 UTC.
fn now_ms() -> i64 {
    "2026-12-22T10:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond()
}

fn task(kind: &str, title: &str, schedule: Schedule, next_at: Option<i64>, state: &str) -> Task {
    Task {
        id: title.into(),
        kind: kind.into(),
        title: title.into(),
        project_id: None,
        jobs: vec![Job::Remind { text: title.into() }],
        schedule,
        missed: "once".into(),
        tell: vec!["banner".into()],
        state: state.into(),
        next_at,
        last_at: None,
        last_ok: None,
        last_text: String::new(),
        created_at: 0,
        updated_at: 0,
        from: String::new(),
        running: false,
    }
}

fn daily(days: Vec<u8>) -> Schedule {
    Schedule::Daily {
        time: "09:00".into(),
        days,
    }
}

fn usage(name: &str, chats: i64, runs: i64, opened_at: i64) -> Usage {
    Usage {
        name: name.into(),
        path: format!("~/p/{name}"),
        chats,
        runs,
        opened_at,
    }
}

fn me(title: &str, body: &str) -> Entry {
    Entry {
        id: String::new(),
        kind: "fact".into(),
        part: "me".into(),
        scope: String::new(),
        title: title.into(),
        body: body.into(),
        tags: String::new(),
        status: "active".into(),
        source: "user".into(),
        created_at: 0,
        updated_at: 0,
        uses: 0,
    }
}

#[test]
fn the_three_projects_used_most_lately_come_first_and_unused_ones_are_left_out() {
    let now = now_ms() / 1000;
    let old = now - LATELY_SECS - 10;
    let all = [
        usage("Little", 1, 0, old),
        usage("Jagnar", 12, 2, now - 60),
        usage("Shop", 4, 0, now - 3600),
        usage("Idle", 0, 0, old),
        usage("Opened", 0, 0, now - 100),
        usage("Busy", 6, 3, old),
    ];
    let lines = top_projects(&all, now);
    assert_eq!(lines.len(), TOP_PROJECTS);
    assert!(
        lines[0].starts_with("Project Jagnar (~/p/Jagnar): 12 chats, 2 plan runs lately"),
        "{lines:?}"
    );
    assert!(lines[1].starts_with("Project Busy"));
    assert!(lines[2].starts_with("Project Shop"));
    assert!(lines.iter().all(|l| !l.contains("Idle")));
    // Only an opening lately: still a project in use when nothing else is.
    assert_eq!(
        top_projects(&[usage("Opened", 0, 0, now - 100)], now),
        ["Project Opened (~/p/Opened): opened lately"]
    );
    assert!(top_projects(&[usage("Idle", 0, 0, old)], now).is_empty());
}

#[test]
fn tasks_that_run_daily_or_very_often_are_regular_things() {
    let tasks = [
        task("task", "Back up the site", daily(vec![]), None, "on"),
        task(
            "task",
            "Check mail",
            Schedule::Every {
                minutes: 60,
                from: 0,
            },
            None,
            "on",
        ),
        task("task", "Weekly report", daily(vec![1]), None, "on"),
        task(
            "task",
            "Workdays standup",
            daily(vec![1, 2, 3, 4, 5]),
            None,
            "on",
        ),
        task("task", "Paused one", daily(vec![]), None, "paused"),
        task("task", "When asked", Schedule::Manual, None, "on"),
        task(
            "task",
            "Once",
            Schedule::Once {
                at: now_ms() + HOUR,
            },
            None,
            "on",
        ),
        task(
            "task",
            "Every three days",
            Schedule::Every {
                minutes: 3 * 24 * 60,
                from: 0,
            },
            None,
            "on",
        ),
        task(
            "reminder",
            "Drink water",
            Schedule::Every {
                minutes: 60,
                from: 0,
            },
            None,
            "on",
        ),
    ];
    let lines = frequent_tasks(&tasks);
    assert_eq!(
        lines,
        [
            "Task (every 1 h): Check mail",
            "Task (daily 09:00): Back up the site",
            "Task (09:00 Mon,Tue,Wed,Thu,Fri): Workdays standup"
        ]
    );
}

#[test]
fn reminders_due_today_or_within_24_hours_are_shown_and_far_ones_are_left_out() {
    let now = now_ms();
    let utc = TimeZone::UTC;
    let tasks = [
        task(
            "reminder",
            "Call the bank",
            Schedule::Once { at: now + 7 * HOUR },
            Some(now + 7 * HOUR),
            "on",
        ),
        task(
            "reminder",
            "Pay rent",
            Schedule::Once {
                at: now + 20 * HOUR,
            },
            Some(now + 20 * HOUR),
            "on",
        ),
        task(
            "reminder",
            "Earlier today",
            Schedule::Once { at: now - 2 * HOUR },
            Some(now - 2 * HOUR),
            "on",
        ),
        task(
            "reminder",
            "In two days",
            Schedule::Once {
                at: now + 48 * HOUR,
            },
            Some(now + 48 * HOUR),
            "on",
        ),
        task(
            "reminder",
            "Yesterday",
            Schedule::Once {
                at: now - 20 * HOUR,
            },
            Some(now - 20 * HOUR),
            "on",
        ),
        task(
            "reminder",
            "Paused",
            Schedule::Once { at: now + HOUR },
            Some(now + HOUR),
            "paused",
        ),
        task(
            "task",
            "A task",
            Schedule::Once { at: now + HOUR },
            Some(now + HOUR),
            "on",
        ),
    ];
    assert_eq!(
        near_reminders(&tasks, now, &utc),
        [
            "Reminder today 08:00: Earlier today",
            "Reminder today 17:00: Call the bank",
            "Reminder tomorrow 06:00: Pay rent"
        ]
    );
}

#[test]
fn every_part_is_capped() {
    let now = now_ms();
    let many: Vec<Task> = (0..20)
        .map(|i| {
            let at = now + i64::from(i) * 60_000;
            task(
                "reminder",
                &format!("R{i} {}", "word ".repeat(60)),
                Schedule::Once { at },
                Some(at),
                "on",
            )
        })
        .collect();
    let lines = near_reminders(&many, now, &TimeZone::UTC);
    assert_eq!(lines.len(), TOP_REMINDERS);
    assert!(lines.iter().all(|l| l.chars().count() <= LINE_MAX));
    let often: Vec<Task> = (0..10)
        .map(|i| task("task", &format!("T{i}"), daily(vec![]), None, "on"))
        .collect();
    assert_eq!(frequent_tasks(&often).len(), TOP_TASKS);

    let long: Vec<String> = (0..40)
        .map(|i| format!("Line {i} {}", "about the user ".repeat(30)))
        .collect();
    let raw = raw_lines(&long);
    assert!(raw.len() <= RAW_LINES);
    assert!(raw.iter().map(|l| l.chars().count()).sum::<usize>() <= RAW_MAX);

    let dir = tempfile::tempdir().unwrap();
    let kept = save_summary(dir.path(), &"Likes short answers. ".repeat(100), "fp").unwrap();
    assert!(kept.chars().count() <= SUMMARY_MAX);
    assert!(kept.ends_with('…'));
}

#[test]
fn about_me_lines_leave_out_skills_projects_and_suggestions() {
    let mut skill = me("Weekly order", "steps");
    skill.kind = "skill".into();
    let mut project = me("Uses PHP", "");
    project.part = "project".into();
    project.scope = "p1".into();
    let mut waiting = me("Maybe", "");
    waiting.status = "suggested".into();
    let lines = about_lines(&[
        me("Name", "Neel"),
        skill,
        project,
        waiting,
        me("Uses Vivaldi", ""),
    ]);
    assert_eq!(lines, ["Name: Neel", "Uses Vivaldi"]);
    // The same entries in another order are the same About me; an edit is a new one.
    let fp = fingerprint(&lines);
    assert_eq!(
        fp,
        fingerprint(&["Uses Vivaldi".to_string(), "Name: Neel".to_string()])
    );
    assert_ne!(
        fp,
        fingerprint(&["Name: Neel".to_string(), "Uses Firefox".to_string()])
    );
    assert_eq!(fingerprint(&[]), "");
}

fn add_project(db: &Db, id: &str, opened: i64) {
    db.conn()
        .execute(
            "INSERT INTO projects (id, name, path, kind, tags, settings, added_at, last_opened_at)
             VALUES (?1, ?1, ?2, 'node', '[]', '{}', 0, ?3)",
            rusqlite::params![id, format!("/p/{id}"), opened],
        )
        .unwrap();
}

fn add_chats(db: &Db, project: &str, n: usize, at: i64) {
    for i in 0..n {
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES (?1, ?2, 't', 'a', 'm', 'chat', 'idle', ?3, ?3)",
                rusqlite::params![format!("{project}-{i}-{at}"), project, at],
            )
            .unwrap();
    }
}

#[test]
fn the_regular_things_are_worked_out_once_a_day_and_again_when_tasks_change() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let utc = TimeZone::UTC;
    let now = now_ms();
    add_project(&db, "alpha", now / 1000 - 60);
    add_chats(&db, "alpha", 3, now / 1000 - 60);
    let first = regular(dir.path(), &db, now, &utc).unwrap();
    assert_eq!(first.len(), 1);
    assert!(first[0].starts_with("Project alpha"), "{first:?}");

    // More use the same day: the kept lines stay (worked out once a day).
    add_project(&db, "beta", now / 1000);
    add_chats(&db, "beta", 9, now / 1000);
    assert_eq!(regular(dir.path(), &db, now + HOUR, &utc).unwrap(), first);

    // A reminder added the same day is seen at once.
    let at = now + 3 * HOUR;
    crate::tasks::add_in(
        &db,
        &serde_json::from_value(serde_json::json!({
            "kind": "reminder", "title": "Call the bank",
            "jobs": [{"kind": "remind", "text": "Call the bank"}],
            "schedule": {"kind": "once", "at": at},
        }))
        .unwrap(),
        now,
        &utc,
    )
    .unwrap();
    let again = regular(dir.path(), &db, now + 2 * HOUR, &utc).unwrap();
    assert!(again[0].starts_with("Project beta"), "{again:?}");
    assert_eq!(again.last().unwrap(), "Reminder today 13:00: Call the bank");

    // The next day everything is worked out again (the reminder is past, beta stays first).
    let next = regular(dir.path(), &db, now + 24 * HOUR, &utc).unwrap();
    assert!(next.iter().all(|l| !l.starts_with("Reminder")), "{next:?}");
    assert!(next[0].starts_with("Project beta"));
}

#[test]
fn the_summary_is_used_only_while_about_me_is_what_it_was_made_from() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let utc = TimeZone::UTC;
    // Nothing in About me: nothing to summarise.
    let s = state(dir.path(), &db, now_ms(), &utc).unwrap();
    assert_eq!(s["stale"], false);
    assert_eq!(s["summary"], "");

    crate::memory::save(&db, &me("Name", "Neel")).unwrap();
    crate::memory::save(&db, &me("Uses Vivaldi", "")).unwrap();
    let s = state(dir.path(), &db, now_ms(), &utc).unwrap();
    assert_eq!(s["stale"], true, "no summary yet: one is to be made");
    assert_eq!(s["summary"], "");
    assert_eq!(
        s["lines"].as_array().unwrap().len(),
        2,
        "the raw lines meanwhile"
    );
    let fp = s["fp"].as_str().unwrap().to_string();

    save_summary(dir.path(), "Neel opens sites in Vivaldi.", &fp).unwrap();
    let s = state(dir.path(), &db, now_ms(), &utc).unwrap();
    assert_eq!(
        s["stale"], false,
        "not made again while About me is the same"
    );
    assert_eq!(s["summary"], "Neel opens sites in Vivaldi.");
    assert!(
        s["lines"].as_array().unwrap().is_empty(),
        "the summary goes instead of the raw lines"
    );

    crate::memory::save(&db, &me("Likes short answers", "")).unwrap();
    let s = state(dir.path(), &db, now_ms(), &utc).unwrap();
    assert_eq!(s["stale"], true, "About me changed: made again");
    assert_eq!(s["summary"], "");
    assert_ne!(s["fp"], fp.as_str());
    assert_eq!(s["lines"].as_array().unwrap().len(), 3);
}
