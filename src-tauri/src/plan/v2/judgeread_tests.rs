use super::*;
use crate::plan::v2::import::import_layout;
use serde_json::json;

const PLAN: &str = "# Auth\n\n## A\n\n- [x] **1. Base**\n- [ ] **2. Table**\n  - Done when: `php tests/run.php` passes\n- [ ] **3. Pages**\n  - Done when: tests for the `/login` and `/register` answers\n  - Needs: 2\n- [ ] **3a. Forgot page**\n  - Done when: `false` is returned for a bad token\n- [ ] **4. Mail**\n  - Validate: the mail reads well\n";

fn plan(db: &Db) -> i64 {
    import_layout(db, "p", "PLAN.md", PLAN, None).unwrap().id
}

fn step(db: &Db, p: i64, n: &str) -> Step {
    db::step_by_number(db, p, n).unwrap().unwrap()
}

#[test]
fn the_layout_guesses_nothing_every_check_line_stays_words_and_no_step_is_a_part() {
    let db = Db::open_in_memory().unwrap();
    let p = plan(&db);
    for s in db::steps(&db, p).unwrap() {
        assert_eq!(s.parent_id, None, "{}", s.number);
        for c in db::checks(&db, p, Some(s.id)).unwrap() {
            assert_eq!(c.kind, "words", "{}: {}", s.number, c.spec);
        }
    }
    assert!(needs_read(&db, p).unwrap());
    let q = prompt(&db, p, PLAN).unwrap();
    assert!(q.contains("- 3a Forgot page") && q.contains("check line: tests for the `/login`"));
    assert!(q.contains("- 1 (done) Base") && q.contains("THE PLAN FILE"));
}

#[test]
fn the_judges_reading_sets_parents_needs_checks_and_split_parts() {
    let db = Db::open_in_memory().unwrap();
    let p = plan(&db);
    let answer = json!({
        "steps": [
            {"number": "2", "parent": null, "needs": [], "checks": [{"kind": "tests", "command": "php tests/run.php", "text": "`php tests/run.php` passes"}]},
            {"number": "3", "parent": null, "needs": ["2", "99", "3"], "checks": [{"kind": "words", "text": "tests for /login"}]},
            {"number": "3a", "parent": "3", "needs": [], "checks": [{"kind": "command", "text": "`false` is returned"}]},
            {"number": "4", "parent": null, "needs": ["4-1"], "checks": [{"kind": "eyes", "text": "reads well"}]}
        ],
        "new_steps": [
            {"number": "4-1", "parent": "4", "title": "Mail sender", "details": ["- write the sender"], "checks": [{"kind": "file", "path": "mail.php", "text": "mail.php"}]},
            {"number": "4-2", "parent": "4", "title": "Mail text", "needs": ["4-1"]}
        ],
        "notes": "an auth plugin"
    });
    let r = take(&db, p, PLAN, &format!("Here it is:\n{answer}")).unwrap();
    assert_eq!((r.steps, r.new_steps), (4, 2));
    assert!(!needs_read(&db, p).unwrap());

    assert_eq!(
        step(&db, p, "3").needs,
        vec!["2"],
        "unknown and own numbers dropped"
    );
    assert_eq!(step(&db, p, "3a").parent_id, Some(step(&db, p, "3").id));
    let c3a = db::checks(&db, p, Some(step(&db, p, "3a").id)).unwrap();
    assert_eq!(
        c3a[0].kind, "words",
        "a command check with no command is words"
    );
    let c2 = db::checks(&db, p, Some(step(&db, p, "2").id)).unwrap();
    assert_eq!(
        (c2[0].kind.as_str(), c2[0].spec["min"].as_u64()),
        ("tests", Some(1))
    );

    let s4 = step(&db, p, "4");
    assert_eq!(s4.needs, vec!["4-1"]);
    let order: Vec<String> = db::steps(&db, p)
        .unwrap()
        .into_iter()
        .map(|s| s.number)
        .collect();
    let at = |n: &str| order.iter().position(|x| x == n).unwrap();
    assert!(at("4") < at("4-1") && at("4-1") < at("4-2"), "{order:?}");
    assert_eq!(step(&db, p, "4-2").parent_id, Some(s4.id));
    assert_eq!(step(&db, p, "4-2").needs, vec!["4-1"]);

    // Done steps stay as they were; the reading is in the judge's log.
    assert_eq!(step(&db, p, "1").status, Status::Done);
    assert!(
        runjudge::log(&db, p)
            .unwrap()
            .iter()
            .any(|e| e.kind == READ_KIND && e.text.contains("an auth plugin"))
    );
}

#[test]
fn an_answer_that_cannot_be_read_changes_nothing() {
    let db = Db::open_in_memory().unwrap();
    let p = plan(&db);
    let before = db::steps(&db, p).unwrap();
    for bad in ["", "no json here", "{\"notes\": \"x\"}", "{\"steps\": 3}"] {
        assert!(take(&db, p, PLAN, bad).is_err(), "{bad}");
    }
    assert_eq!(db::steps(&db, p).unwrap(), before);
    assert!(needs_read(&db, p).unwrap());
}

#[test]
fn parents_that_make_a_loop_are_dropped() {
    let db = Db::open_in_memory().unwrap();
    let p = plan(&db);
    let answer = json!({"steps": [
        {"number": "2", "parent": "3"},
        {"number": "3", "parent": "3a"},
        {"number": "3a", "parent": "2"},
        {"number": "4", "parent": "4"}
    ]});
    take(&db, p, PLAN, &answer.to_string()).unwrap();
    assert_eq!(step(&db, p, "4").parent_id, None);
    assert_no_loops(&db, p);
}

#[test]
fn check_kinds_without_their_target_are_words() {
    for c in [
        json!({"kind": "tests"}),
        json!({"kind": "command", "command": "  "}),
        json!({"kind": "url"}),
        json!({"kind": "file"}),
        json!({"kind": "shell", "command": "ls"}),
        json!({}),
    ] {
        assert_eq!(check_of(&c).0, "words", "{c}");
    }
    let (k, s) = check_of(&json!({"kind": "url", "url": "http://x/", "text": "x"}));
    assert_eq!(
        (k.as_str(), s["status"].as_u64(), s["text"].as_str()),
        ("url", Some(200), Some("x"))
    );
}

fn assert_no_loops(db: &Db, p: i64) {
    let steps = db::steps(db, p).unwrap();
    for s in &steps {
        let mut at = s.parent_id;
        let mut hops = 0;
        while let Some(id) = at {
            hops += 1;
            assert!(hops <= steps.len(), "parent loop through step {}", s.number);
            at = steps.iter().find(|x| x.id == id).and_then(|x| x.parent_id);
        }
    }
}

/// Plans of every shape (numbers with letters and dashes, done and open steps, any check lines), read by a judge
/// that answers anything (random parents, needs, check kinds, splits): the database always ends with every step
/// kept, no parent loop, needs naming only real steps, and only check kinds the runner knows.
#[test]
fn any_plan_shape_and_any_judge_answer_leave_a_sound_plan() {
    let mut seed: u64 = 0x5eed;
    let mut rnd = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    let kinds = [
        "tests", "command", "url", "file", "words", "eyes", "bogus", "",
    ];
    for round in 0..300 {
        let db = Db::open_in_memory().unwrap();
        let count = 1 + rnd(12) as usize;
        let mut numbers = Vec::new();
        let mut text = format!("# Plan {round}\n\n## Steps\n\n");
        for i in 1..=count {
            let n = match rnd(4) {
                0 => format!("{i}a"),
                1 => format!("{i}-{}", rnd(3) + 1),
                _ => i.to_string(),
            };
            let mark = if rnd(4) == 0 { "x" } else { " " };
            text.push_str(&format!("- [{mark}] **{n}. Step {n}**\n"));
            for _ in 0..rnd(3) {
                text.push_str(&format!(
                    "  - Done when: `cmd {}` and `/path/{}` words\n",
                    rnd(9),
                    rnd(9)
                ));
            }
            if rnd(3) == 0 && !numbers.is_empty() {
                let k: &String = &numbers[rnd(numbers.len() as u64) as usize];
                text.push_str(&format!("  - Needs: {k}\n"));
            }
            numbers.push(n);
        }
        let p = import_layout(&db, "p", "PLAN.md", &text, None).unwrap().id;
        let before = db::steps(&db, p).unwrap().len();
        let pick = |r: u64, numbers: &Vec<String>| -> Value {
            if r.is_multiple_of(3) {
                Value::Null
            } else {
                json!(numbers[(r as usize) % numbers.len()])
            }
        };
        let mut steps = Vec::new();
        for n in &numbers {
            let checks: Vec<Value> = (0..rnd(3))
                .map(|_| {
                    let k = kinds[rnd(kinds.len() as u64) as usize];
                    if rnd(2) == 0 {
                        json!({"kind": k, "text": "t"})
                    } else {
                        json!({"kind": k, "command": "ls", "url": "http://x", "path": "a", "text": "t"})
                    }
                })
                .collect();
            steps.push(json!({
                "number": n,
                "parent": pick(rnd(100), &numbers),
                "needs": [pick(rnd(100), &numbers), "nope"],
                "checks": checks
            }));
        }
        let new_steps: Vec<Value> = (0..rnd(3))
            .map(|i| json!({"number": format!("s{i}"), "parent": pick(rnd(100) + 1, &numbers), "title": "part", "needs": [pick(rnd(100), &numbers)]}))
            .collect();
        let answer = json!({"steps": steps, "new_steps": new_steps}).to_string();
        take(&db, p, &text, &answer).unwrap();

        let after = db::steps(&db, p).unwrap();
        assert!(after.len() >= before, "round {round}: a step was lost");
        let all: HashSet<String> = after.iter().map(|s| s.number.clone()).collect();
        for s in &after {
            for n in &s.needs {
                assert!(
                    all.contains(n),
                    "round {round}: step {} needs unknown {n}",
                    s.number
                );
            }
            for c in db::checks(&db, p, Some(s.id)).unwrap() {
                assert!(
                    ["tests", "command", "url", "file", "words", "eyes"].contains(&c.kind.as_str()),
                    "round {round}: kind {}",
                    c.kind
                );
            }
        }
        assert_no_loops(&db, p);
        assert!(!needs_read(&db, p).unwrap());
    }
}

#[test]
fn steps_set_aside_on_questions_from_before_the_reading_open_again() {
    let db = Db::open_in_memory().unwrap();
    let p = plan(&db);
    let (s2, s3, s4) = (
        step(&db, p, "2").id,
        step(&db, p, "3").id,
        step(&db, p, "4").id,
    );
    for id in [s2, s3, s4] {
        db::step_set_status(&db, id, Status::SetAside).unwrap();
    }
    // Step 2's question and step 3's first are from the old setup; step 4 has no question at all.
    let old = db::blocker_add(&db, p, Some(s2), "decision", "check 28 is prose", "", &[]).unwrap();
    let old3 =
        db::blocker_add(&db, p, Some(s3), "grant", "write service accounts", "", &[]).unwrap();
    db.conn()
        .execute("UPDATE v2_blockers SET created_at = created_at - 100", [])
        .unwrap();
    let answer =
        json!({"steps": [{"number": "2"}, {"number": "3"}, {"number": "3a"}, {"number": "4"}]});
    let r = take(&db, p, PLAN, &answer.to_string()).unwrap();
    assert_eq!(r.reopened, 2);
    assert_eq!(step(&db, p, "2").status, Status::Open);
    assert_eq!(db::blocker_get(&db, old.id).unwrap().status, "dropped");
    assert_eq!(
        step(&db, p, "4").status,
        Status::SetAside,
        "no question: stays"
    );

    // A question asked after the reading keeps its step set aside, at the run's start too.
    db::step_set_status(&db, s3, Status::SetAside).unwrap();
    let new3 =
        db::blocker_add(&db, p, Some(s3), "grant", "write service accounts", "", &[]).unwrap();
    assert!(reopen_set_aside(&db, p).unwrap().is_empty());
    assert_eq!(step(&db, p, "3").status, Status::SetAside);
    assert_eq!(db::blocker_get(&db, new3.id).unwrap().status, "open");
    assert_eq!(db::blocker_get(&db, old3.id).unwrap().status, "dropped");
}

/// Step (6): the judge makes a plain-words line runnable when something the runner can run proves it; the plan's
/// line stays as the check's words, a db check is kept with its query, and a check that sends runs once in a run.
#[test]
fn the_judge_makes_plain_words_lines_runnable_and_keeps_the_plans_words() {
    let db = Db::open_in_memory().unwrap();
    let p = plan(&db);
    let q = prompt(&db, p, PLAN).unwrap();
    assert!(q.contains("Make every line one the runner can run whenever a command, a URL, a file or a read-only query"), "{q}");
    assert!(
        q.contains("\"kind\":\"db\"") && q.contains("\"sends\": true"),
        "{q}"
    );

    let line = "the webhook answered 200 to one real post";
    let answer = json!({"steps": [
        {"number": "2", "checks": [{"kind": "db", "db": "data/test.db", "query": "SELECT name FROM regions", "contains": "north", "text": "the table has a row for north"}]},
        {"number": "4", "checks": [{"kind": "command", "command": "curl -s -o /dev/null -w '%{http_code}' -X POST http://127.0.0.1:4391/hook", "contains": "200", "sends": true, "text": line}]},
    ]})
    .to_string();
    take(&db, p, PLAN, &answer).unwrap();
    let c4 = &db::checks(&db, p, Some(step(&db, p, "4").id)).unwrap()[0];
    assert_eq!(c4.kind, "command");
    assert_eq!(c4.spec["once"], json!(true));
    assert!(c4.spec.get("sends").is_none(), "{}", c4.spec);
    assert_eq!(c4.spec["contains"], json!("200"));
    assert_eq!(crate::plan::v2::view::check_words(c4), line);
    let c2 = &db::checks(&db, p, Some(step(&db, p, "2").id)).unwrap()[0];
    assert_eq!(
        (c2.kind.as_str(), c2.spec["query"].as_str()),
        ("db", Some("SELECT name FROM regions"))
    );
    // A db check without its query or database is words.
    assert_eq!(check_of(&json!({"kind": "db", "db": "x.db"})).0, "words");
    assert_eq!(
        check_of(&json!({"kind": "db", "query": "SELECT 1"})).0,
        "words"
    );
}
