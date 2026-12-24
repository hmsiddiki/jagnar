use super::*;
use crate::screen::{Element, Rect, Screen, Window};
use std::sync::{Arc, Mutex};

fn part(name: &str, role: &str, password: bool) -> Element {
    Element {
        window: 1,
        role: role.into(),
        name: name.into(),
        value: String::new(),
        state: None,
        rect: Rect {
            x: 100,
            y: 100,
            width: 50,
            height: 20,
        },
        enabled: true,
        focused: false,
        password,
    }
}

fn look(parts: Vec<Element>) -> Seen {
    let r = Rect {
        x: 0,
        y: 0,
        width: 1000,
        height: 800,
    };
    Seen {
        screens: vec![Screen {
            index: 0,
            primary: true,
            rect: r.clone(),
            scale: 1.0,
            png: String::new(),
        }],
        windows: vec![Window {
            id: 1,
            title: "Mail".into(),
            app: "mail".into(),
            pid: 1,
            rect: r,
            focused: true,
            minimized: false,
            maximized: false,
        }],
        elements: parts,
        notes: vec![],
    }
}

/// Tools on a fake screen that gives `seen` for looks and keeps the acts done.
fn tools(seen: Seen) -> (Tools, Arc<Mutex<Vec<Value>>>) {
    let acts = Arc::new(Mutex::new(Vec::new()));
    let a2 = acts.clone();
    let seen = serde_json::to_value(&seen).unwrap();
    let t = Tools::new(Box::new(move |op, args| match op {
        "see" => Ok(seen.clone()),
        _ => {
            a2.lock().unwrap().push(args.clone());
            Ok(json!({}))
        }
    }));
    (t, acts)
}

fn answer(a: Action) -> String {
    match a {
        Action::Answer(v) => v.as_str().unwrap_or("").to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn declarations_are_named() {
    let names: Vec<String> = declarations()
        .iter()
        .map(|d| d["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        [
            "look",
            "act",
            "do_on_screen",
            "answer_job",
            "stop_job",
            "stop_live"
        ]
    );
}

#[test]
fn look_lists_numbered_controls_without_passwords() {
    let mut pw = part("Password", "field", true);
    pw.value = "hunter2".into();
    let mut to = part("To", "field", false);
    to.value = "a@b.c".into();
    to.focused = true;
    let text = look_text(&look(vec![part("Compose", "button", false), to, pw]));
    assert!(text.starts_with("Front window: Mail\n"), "{text}");
    assert!(text.contains("0 button \"Compose\""), "{text}");
    assert!(
        text.contains("1 field \"To\" = \"a@b.c\" (focused)"),
        "{text}"
    );
    assert!(text.contains("2 field \"Password\" (password)"), "{text}");
    assert!(!text.contains("hunter2"));
}

#[test]
fn plain_acts_are_done_after_a_look() {
    let (mut t, acts) = tools(look(vec![
        part("Compose", "button", false),
        part("Subject", "field", false),
    ]));
    assert!(answer(t.call("act", &json!({"commands": "click 0"}))).contains("look first"));
    assert!(answer(t.call("look", &json!({}))).contains("Compose"));
    let r = answer(t.call("act", &json!({"commands": "click 0\ntype 1 \"Hello\""})));
    assert!(r.starts_with("Done (3)"), "{r}");
    assert_eq!(acts.lock().unwrap().len(), 3);
    // The numbers are gone after acting: a look comes first again.
    assert!(answer(t.call("act", &json!({"commands": "click 0"}))).contains("look first"));
}

#[test]
fn risky_acts_go_to_a_screen_job() {
    let (mut t, acts) = tools(look(vec![
        part("Send", "button", false),
        part("Pay now", "button", false),
        part("Password", "field", true),
        part("Delete permanently", "button", false),
    ]));
    t.call("look", &json!({}));
    for c in [
        "click 0",
        "click 1",
        "click 2",
        "click 3",
        "sign_in example.com user",
        "fill card 2 number",
    ] {
        let r = answer(t.call("act", &json!({"commands": c})));
        assert!(
            r.contains("Nothing was done") || r.starts_with("Error"),
            "{c}: {r}"
        );
    }
    assert!(acts.lock().unwrap().is_empty());
}

#[test]
fn a_job_answer_counts_only_after_the_user_spoke() {
    let (mut t, _) = tools(look(vec![]));
    assert!(answer(t.call("answer_job", &json!({"yes": true}))).contains("not asking"));
    t.job_asked();
    assert!(answer(t.call("answer_job", &json!({"yes": true}))).contains("not answered"));
    t.heard();
    assert_eq!(
        t.call("answer_job", &json!({"yes": false})),
        Action::AnswerJob(false)
    );
    // Taken once: the next needs a new question.
    assert!(answer(t.call("answer_job", &json!({"yes": true}))).contains("not asking"));
    assert_eq!(
        t.call("do_on_screen", &json!({"goal": " send it "})),
        Action::StartJob("send it".into())
    );
    assert_eq!(t.call("stop_live", &json!({})), Action::StopLive);
    assert_eq!(t.call("stop_job", &json!({})), Action::StopJob);
}
