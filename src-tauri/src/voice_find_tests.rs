use super::*;

fn item(kind: &str, id: &str, name: &str) -> Item {
    Item {
        kind: kind.into(),
        id: id.into(),
        name: name.into(),
        detail: String::new(),
        words: String::new(),
        also: String::new(),
    }
}

fn plan(id: &str, file_title: &str, project: &str) -> Item {
    Item {
        kind: "plan".into(),
        id: id.into(),
        name: format!("{file_title} in {project}"),
        detail: String::new(),
        words: file_title.into(),
        also: project.into(),
    }
}

fn lists() -> Vec<Item> {
    vec![
        item("project", "p1", "Jagnar"),
        item("project", "p2", "Jagnar mobile"),
        item("project", "p3", "qCommerce"),
        item("project", "p4", "Amirul Arham"),
        plan("p1:docs/PLAN-VOICE-HANDS.md", "PLAN VOICE HANDS", "Jagnar"),
        plan("p2:PLAN-LIVE-VIEW.md", "PLAN LIVE VIEW", "Jagnar mobile"),
        item("task", "t1", "Check the VPS disks"),
        item("reminder", "r1", "Call the bank"),
        item("note", "n1", "How to deploy to basevm376"),
    ]
}

fn names(f: &Found) -> Vec<&str> {
    f.items.iter().map(|i| i.name.as_str()).collect()
}

#[test]
fn an_exact_name_is_found() {
    let f = pick("Jagnar", "project", &lists(), &[]);
    assert_eq!(f.result, "found");
    assert_eq!(f.items[0].id, "p1");
    // Jagnar mobile has a word not heard: it fits less and is not asked about.
    let f = pick("the qCommerce project", "", &lists(), &[]);
    assert_eq!((f.result, f.items[0].id.as_str()), ("found", "p3"));
    let f = pick("call the bank", "reminder", &lists(), &[]);
    assert_eq!((f.result, f.items[0].id.as_str()), ("found", "r1"));
}

#[test]
fn a_name_that_sounds_the_same_is_found() {
    let f = pick("jugnar mobil", "project", &lists(), &[]);
    assert_eq!((f.result, f.items[0].id.as_str()), ("found", "p2"));
    // Run together or split apart, the same name.
    let f = pick("q commerce", "", &lists(), &[]);
    assert_eq!((f.result, f.items[0].id.as_str()), ("found", "p3"));
    let f = pick("amirularham", "", &lists(), &[]);
    assert_eq!((f.result, f.items[0].id.as_str()), ("found", "p4"));
}

#[test]
fn names_that_sound_alike_are_asked_never_guessed() {
    let mut l = lists();
    l.push(item("project", "p5", "Jagner"));
    let f = pick("jagnar", "project", &l, &[]);
    assert_eq!(f.result, "ask");
    let n = names(&f);
    assert!(n.contains(&"Jagnar") && n.contains(&"Jagner"), "{n:?}");
    assert!(!n.contains(&"Jagnar mobile"), "{n:?}");
    assert_eq!(f.key, "jagnar");
}

#[test]
fn an_unknown_name_is_none() {
    let f = pick("Dhaka Post", "", &lists(), &[]);
    assert_eq!(f.result, "none");
    assert!(f.items.is_empty());
}

#[test]
fn a_plan_is_found_by_its_file_name_and_its_project_tips_the_scale() {
    let f = pick("voice hands plan", "plan", &lists(), &[]);
    assert_eq!(
        (f.result, f.items[0].id.as_str()),
        ("found", "p1:docs/PLAN-VOICE-HANDS.md")
    );
    let f = pick("the live view plan of jagnar mobile", "", &lists(), &[]);
    assert_eq!(
        (f.result, f.items[0].id.as_str()),
        ("found", "p2:PLAN-LIVE-VIEW.md")
    );
    // The project's name alone never finds one of its plans.
    let f = pick("jagnar mobile", "plan", &lists(), &[]);
    assert_eq!((f.result, f.items[0].kind.as_str()), ("found", "project"));
}

#[test]
fn a_wrong_kind_still_finds_the_name() {
    let f = pick("qCommerce", "plan", &lists(), &[]);
    assert_eq!((f.result, f.items[0].id.as_str()), ("found", "p3"));
}

#[test]
fn an_answer_given_before_picks_directly() {
    let mut l = lists();
    l.push(item("project", "p5", "Jagner"));
    let learned = vec![Learned {
        heard: "Jagnar".into(),
        kind: "project".into(),
        id: "p5".into(),
        name: "Jagner".into(),
    }];
    let f = pick("the jagnar project", "", &l, &learned);
    assert_eq!(
        (f.result, f.items[0].id.as_str(), f.learned),
        ("found", "p5", true)
    );
    // Forgotten (the pair deleted in Settings, Voice): asked again.
    let f = pick("jagnar", "project", &l, &[]);
    assert_eq!((f.result, f.learned), ("ask", false));
}

#[test]
fn a_learned_item_that_is_gone_is_asked_again() {
    let mut l = lists();
    l.push(item("project", "p5", "Jagner"));
    let learned = vec![Learned {
        heard: "jagnar".into(),
        kind: "project".into(),
        id: "p9".into(),
        name: "Jagnar old".into(),
    }];
    let f = pick("jagnar", "project", &l, &learned);
    assert_eq!((f.result, f.gone, f.learned), ("ask", true, false));
}

#[test]
fn learned_pairs_are_read_from_the_settings() {
    let s = json!({"found_names": [
        {"heard": "jugnar", "kind": "project", "id": "p1", "name": "Jagnar"},
        {"bad": true},
    ]});
    let l = learned_of(&s);
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].id, "p1");
    assert!(learned_of(&json!({})).is_empty());
}

#[test]
fn plan_titles_read_as_words() {
    assert_eq!(plan_title("docs/PLAN-VOICE-HANDS.md"), "PLAN VOICE HANDS");
    assert_eq!(plan_title("todo_list.md"), "todo list");
    assert_eq!(key_of("The Jagnar Project!"), "jagnar");
    assert_eq!(key_of("the project"), "the project");
}

#[test]
fn the_lists_come_from_jagnars_own_store() {
    let db = Db::open_in_memory().unwrap();
    let dir = std::env::temp_dir().join(format!("jagnar-find-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/PLAN-VOICE-HANDS.md"), "# plan").unwrap();
    crate::projects::add(&db, &dir.display().to_string()).unwrap();
    let all = items(&db, "").unwrap();
    assert!(all.iter().any(|i| i.kind == "project"));
    assert!(
        all.iter()
            .any(|i| i.kind == "plan" && i.words == "PLAN VOICE HANDS")
    );
    // Plans are read only when they may be meant.
    assert!(
        !items(&db, "project")
            .unwrap()
            .iter()
            .any(|i| i.kind == "plan")
    );
    let f = find(&db, &json!({}), "voice hands plan", "").unwrap();
    assert_eq!((f.result, f.items[0].kind.as_str()), ("found", "plan"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn named_in_finds_whole_names_said_word_for_word() {
    let l = lists();
    let ids = |heard: &str| {
        named_in(heard, &l)
            .into_iter()
            .map(|i| i.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("how far is the Jagnar project"), vec!["p1"]);
    assert_eq!(ids("what is left in jagnar mobile?"), vec!["p1", "p2"]);
    assert_eq!(ids("did I call the bank yet"), vec!["r1"]);
    assert_eq!(ids("check the VPS disks again"), vec!["t1"]);
    // Part of a name, plans and notes, and unrelated words: nothing.
    assert!(ids("how is amirul doing").is_empty());
    assert!(ids("plan voice hands").is_empty());
    assert!(ids("how to deploy to basevm376").is_empty());
    assert!(ids("what time is it").is_empty());
}

#[test]
fn named_in_skips_short_names_and_keeps_at_most_three() {
    let mut l = vec![item("project", "x", "Qa")];
    for n in 0..5 {
        l.push(item("task", &format!("t{n}"), "water plants"));
    }
    assert!(named_in("qa", &l).is_empty());
    assert_eq!(named_in("water plants", &l).len(), NAMED_MAX);
}
