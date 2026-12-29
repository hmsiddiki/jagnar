use super::*;
use std::sync::{Arc, Mutex};

/// The agents as the handover sees them: what was written where, what was stopped, what the apps were told.
#[derive(Clone, Default)]
struct Fake {
    writes: Arc<Mutex<Vec<(String, String)>>>,
    stopped: Arc<Mutex<Vec<String>>>,
    told: Arc<Mutex<Vec<(String, Value)>>>,
    runs: Arc<Mutex<Vec<String>>>,
    fail_new: Arc<Mutex<bool>>,
    vias: Arc<Mutex<Vec<String>>>,
}

impl Hub for Fake {
    fn write(
        &self,
        db: &Db,
        id: Option<&str>,
        prompt: &str,
        like: &Session,
        via: &str,
    ) -> Result<Session, String> {
        self.vias.lock().unwrap().push(via.to_string());
        let id = match id {
            Some(id) => id.to_string(),
            None => {
                if *self.fail_new.lock().unwrap() {
                    return Err("no agent".into());
                }
                let n = format!("n{}", self.writes.lock().unwrap().len());
                db.conn()
                    .execute(
                        "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                         VALUES (?1, ?2, 'New', ?3, ?4, ?5, 'running', 9, 9)",
                        params![n, like.project_id, like.agent, like.model, like.mode],
                    )
                    .unwrap();
                n
            }
        };
        agent::append_event(
            db,
            &id,
            &json!({"type": "jagnar_user", "text": prompt}).to_string(),
        );
        self.writes
            .lock()
            .unwrap()
            .push((id.clone(), prompt.to_string()));
        agent::get(db, &id)
    }
    fn stop(&self, id: &str) {
        self.stopped.lock().unwrap().push(id.to_string());
    }
    fn link(&self, db: &Db, id: &str, from: &str) -> Result<(), String> {
        agent::link(db, id, from)
    }
    fn tell(&self, id: &str, handover: Value) {
        self.told.lock().unwrap().push((id.to_string(), handover));
    }
    fn in_run(&self, id: &str) -> bool {
        self.runs.lock().unwrap().iter().any(|r| r == id)
    }
}

impl Fake {
    fn writes(&self) -> Vec<(String, String)> {
        self.writes.lock().unwrap().clone()
    }
}

fn chat() -> (Db, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("jagnar.db")).unwrap();
    let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
    db.conn()
        .execute(
            "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
             VALUES ('s1', ?1, 'Shop work', 'claude-code', 'm', 'default', 'idle', 1, 1)",
            [&project.id],
        )
        .unwrap();
    for l in [
        json!({"type": "jagnar_user", "text": "Build the cart page"}),
        said("The cart page is half done."),
        json!({"type": "assistant", "message": {"content": [], "usage": {"input_tokens": 10, "cache_read_input_tokens": 160_000}}}),
    ] {
        agent::append_event(&db, "s1", &l.to_string());
    }
    (db, dir)
}

fn said(text: &str) -> Value {
    json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
}

const NOTE: &str = "Handover note\n\nGoal: the cart page. Done: the list. Left: the totals.";

#[test]
fn the_texts_and_the_due_rule_are_the_ones_the_apps_used() {
    let ask = Setting {
        when: "ask".into(),
        limit: 150_000,
    };
    assert!(!due(149_999, &ask, false, 0));
    assert!(due(150_000, &ask, false, 0));
    assert!(!due(160_000, &ask, true, 0), "this chat set to never");
    assert!(
        !due(190_000, &ask, false, 150_000),
        "not now holds until 50k more"
    );
    assert!(due(200_000, &ask, false, 150_000));
    assert!(!due(
        900_000,
        &Setting {
            when: "off".into(),
            limit: 1
        },
        false,
        0
    ));
    assert!(request(160_400).starts_with(HANDOVER_MARK));
    assert!(request(160_400).contains("about 160k tokens"));
    let p = resume_prompt(NOTE, "", "Build the cart page", 160_000, "");
    assert!(p.starts_with(RESUME_MARK) && p.contains(NOTE));
    assert!(p.contains("The user's last request in that session:\n\nBuild the cart page"));
    let p = resume_prompt(NOTE, "", "old", 160_000, "Now the totals");
    assert!(p.contains("The user's new message, which says what comes next:\n\nNow the totals"));
    assert!(!p.contains("old"));
}

#[test]
fn a_handover_asks_for_the_note_holds_messages_and_the_new_session_gets_them_in_order() {
    let (db, _dir) = chat();
    let hub = Fake::default();
    begin(&hub, &db, "s1", false).unwrap();
    assert!(begin(&hub, &db, "s1", false).is_err(), "one at a time");
    let w = hub.writes();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].0, "s1");
    assert!(w[0].1.starts_with(HANDOVER_MARK) && w[0].1.contains("160k"));
    // The phone and the window send while the note is written: held, in order.
    assert!(agent::with_via("phone", || hold(
        &db,
        "s1",
        "First from the phone"
    )));
    assert!(agent::with_via("window", || hold(
        &db,
        "s1",
        "Then from the window"
    )));
    assert_eq!(get(&db, "s1").unwrap().held.len(), 2);
    assert!(
        hub.told
            .lock()
            .unwrap()
            .iter()
            .any(|(id, v)| id == "s1" && v["stage"] == "asking")
    );
    // The agent answers with its note; its turn ends.
    agent::append_event(&db, "s1", &said(NOTE).to_string());
    turn_ended(&hub, &db, "s1");
    let w = hub.writes();
    assert_eq!(w.len(), 4, "{w:?}");
    let new = w[1].0.clone();
    assert!(w[1].1.starts_with(RESUME_MARK));
    assert!(w[1].1.contains(NOTE));
    assert!(
        w[1].1.contains("Build the cart page"),
        "the last request goes with it"
    );
    assert_eq!(
        w[2..]
            .iter()
            .map(|(id, p)| (id.as_str(), p.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (new.as_str(), "First from the phone"),
            (new.as_str(), "Then from the window")
        ]
    );
    // Each held message reaches the new session as sent by its own app; the handover's own prompts as the handover.
    assert_eq!(*hub.vias.lock().unwrap(), vec![VIA, VIA, "phone", "window"]);
    let s = agent::get(&db, &new).unwrap();
    assert_eq!(s.continues_from.as_deref(), Some("s1"));
    assert_eq!(s.title, "Shop work");
    assert_eq!(agent::newest(&db, "s1"), new);
    assert!(get(&db, "s1").is_none(), "done");
    assert!(!hold(&db, "s1", "late"), "nothing is held any more");
    assert!(
        hub.told
            .lock()
            .unwrap()
            .iter()
            .any(|(id, v)| id == "s1" && v.is_null())
    );
}

#[test]
fn a_restart_at_each_stage_goes_on_from_there() {
    // Asking: no agent outlived the master; the end of the chat stands in for the note.
    let (db, _dir) = chat();
    let hub = Fake::default();
    begin(&hub, &db, "s1", false).unwrap();
    hold(&db, "s1", "Held one");
    resume_all(&hub, &db);
    let w = hub.writes();
    assert!(w[1].1.contains("The cart page is half done."), "{}", w[1].1);
    assert_eq!(w.last().unwrap().1, "Held one");
    assert!(get(&db, "s1").is_none());

    // Starting: the note was taken; the new session starts once.
    let (db, _dir) = chat();
    let hub = Fake::default();
    db.conn()
        .execute(
            "INSERT INTO chat_handovers (from_id, stage, was, note, request, held) VALUES ('s1', 'starting', 160000, ?1, 'Build it', '[\"Held\"]')",
            [NOTE],
        )
        .unwrap();
    resume_all(&hub, &db);
    let w = hub.writes();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].1.contains(NOTE) && w[0].1.contains("Build it"));
    assert_eq!(w[1], (w[0].0.clone(), "Held".to_string()));

    // Linking: the new one started before the restart; it is linked, not started again.
    let (db, _dir) = chat();
    let hub = Fake::default();
    let n = hub
        .write(&db, None, "resume", &agent::get(&db, "s1").unwrap(), VIA)
        .unwrap()
        .id;
    db.conn()
        .execute(
            "INSERT INTO chat_handovers (from_id, stage, held, to_id) VALUES ('s1', 'linking', '[\"Held\"]', ?1)",
            [&n],
        )
        .unwrap();
    resume_all(&hub, &db);
    assert_eq!(
        agent::get(&db, &n).unwrap().continues_from.as_deref(),
        Some("s1")
    );
    assert_eq!(hub.writes().len(), 2);
    assert_eq!(hub.writes()[1], (n.clone(), "Held".to_string()));

    // Sending: what was sent before the restart is not sent again.
    let (db, _dir) = chat();
    let hub = Fake::default();
    let n = hub
        .write(&db, None, "resume", &agent::get(&db, "s1").unwrap(), VIA)
        .unwrap()
        .id;
    agent::link(&db, &n, "s1").unwrap();
    db.conn()
        .execute(
            "INSERT INTO chat_handovers (from_id, stage, held, to_id) VALUES ('s1', 'sending', '[\"Second\"]', ?1)",
            [&n],
        )
        .unwrap();
    // A message to the new session while it gets the held ones waits behind them.
    assert!(hold(&db, &n, "Third"));
    resume_all(&hub, &db);
    let sent: Vec<String> = hub.writes()[1..].iter().map(|w| w.1.clone()).collect();
    assert_eq!(sent, vec!["Second", "Third"]);
    assert!(get(&db, "s1").is_none());
}

#[test]
fn a_silent_agent_is_stopped_and_the_chat_goes_on_without_its_note() {
    let (db, _dir) = chat();
    let hub = Fake::default();
    set_wait_secs(1);
    begin(&hub, &db, "s1", false).unwrap();
    set_wait_secs(180);
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while get(&db, "s1").is_some() {
        assert!(
            std::time::Instant::now() < until,
            "the handover did not go on"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*hub.stopped.lock().unwrap(), vec!["s1".to_string()]);
    assert!(hub.writes()[1].1.contains("The cart page is half done."));
}

#[test]
fn a_turn_end_offers_or_starts_a_handover_by_the_setting_and_leaves_run_sessions_alone() {
    let (db, _dir) = chat();
    let hub = Fake::default();
    // Ask me first (the default): offered to the apps, nothing written.
    turn_ended(&hub, &db, "s1");
    assert!(hub.writes().is_empty());
    assert!(
        hub.told
            .lock()
            .unwrap()
            .iter()
            .any(|(_, v)| v["stage"] == "offer")
    );
    assert_eq!(
        state(&hub, &db, "s1").unwrap()["stage"],
        "offer",
        "an app opening the chat sees the offer"
    );
    // Not now: no offer until the chat has grown 50k more.
    not_now(&db, "s1", context(&db, "s1"));
    hub.told.lock().unwrap().clear();
    turn_ended(&hub, &db, "s1");
    assert!(hub.told.lock().unwrap().is_empty());
    assert!(state(&hub, &db, "s1").is_none());
    // A run works in the session: the runner hands it over, not the chat.
    let (db, _dir) = chat();
    let mut all = serde_json::Map::new();
    all.insert(
        "chatHandover".into(),
        json!({"when": "auto", "limit": 100_000}),
    );
    crate::settings::set_many(&db, &all).unwrap();
    let hub = Fake::default();
    hub.runs.lock().unwrap().push("s1".into());
    turn_ended(&hub, &db, "s1");
    assert!(hub.writes().is_empty());
    // Automatically: it starts at once.
    hub.runs.lock().unwrap().clear();
    turn_ended(&hub, &db, "s1");
    assert!(hub.writes()[0].1.starts_with(HANDOVER_MARK));
    assert_eq!(get(&db, "s1").unwrap().stage, "asking");
}

#[test]
fn a_reopened_starred_chat_keeps_its_note_until_a_message_comes() {
    let (db, _dir) = chat();
    let hub = Fake::default();
    begin(&hub, &db, "s1", true).unwrap();
    agent::append_event(&db, "s1", &said(NOTE).to_string());
    turn_ended(&hub, &db, "s1");
    let h = get(&db, "s1").unwrap();
    assert_eq!(h.stage, "noted");
    assert_eq!(shown(&h)["note"], NOTE);
    assert!(!hold(&db, "s1", "x"), "a kept note holds nothing");
    take_note(
        &hub,
        &db,
        "s1",
        Some("Handover note\n\nEdited by the owner, long enough."),
        "Now the totals",
    )
    .unwrap();
    let w = hub.writes();
    let first = &w.last().unwrap().1;
    assert!(
        first.contains("Edited by the owner") && first.contains("Now the totals"),
        "{first}"
    );
    assert!(
        !first.contains("The user's last request"),
        "a reopened chat's old request is not sent as the request"
    );
    // Step 9: it is in the owner's own words from the earlier session, as background.
    assert!(first.contains("Turn 1: Build the cart page"), "{first}");
    assert!(get(&db, "s1").is_none());
}

#[test]
fn a_new_session_that_does_not_start_leaves_the_chat_as_it_was() {
    let (db, _dir) = chat();
    let hub = Fake::default();
    begin(&hub, &db, "s1", false).unwrap();
    hold(&db, "s1", "Held");
    *hub.fail_new.lock().unwrap() = true;
    agent::append_event(&db, "s1", &said(NOTE).to_string());
    turn_ended(&hub, &db, "s1");
    assert!(get(&db, "s1").is_none());
    assert_eq!(
        hub.writes().last().unwrap(),
        &("s1".to_string(), "Held".to_string())
    );
    assert!(
        hub.told
            .lock()
            .unwrap()
            .iter()
            .any(|(_, v)| v["stage"] == "failed")
    );
}

#[test]
fn the_masters_start_holds_a_message_for_a_chat_handing_over_and_starts_nothing() {
    let (db, dir) = chat();
    let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
    db.conn()
        .execute(
            "INSERT INTO chat_handovers (from_id, stage) VALUES ('s1', 'asking')",
            [],
        )
        .unwrap();
    let agents = agent::Agents::default();
    let start = |prompt: &str| {
        agents.start(
            &db,
            &project,
            Some("s1"),
            prompt,
            "m",
            "default",
            None,
            None,
            false,
            true,
            true,
            None,
            &[],
            "claude-code",
            None,
            None,
            None,
            None,
        )
    };
    let lines_before = line_count(&db, "s1");
    let s = agent::with_via("phone", || start("From the phone")).unwrap();
    assert_eq!(s.id, "s1");
    assert_eq!(
        get(&db, "s1").unwrap().held,
        vec![Held {
            text: "From the phone".into(),
            via: "phone".into()
        }]
    );
    assert_eq!(
        line_count(&db, "s1"),
        lines_before,
        "nothing was sent into the old session"
    );
}

/// Live on Windows 2026-12-10: a chat that took over at about 60k worked on in one long turn to 305k with the limit at
/// 150k, because the handover was looked at only when a turn ended. On Auto it now starts in the middle of the turn,
/// at the first model call past the limit; the turn's own end (before the agent read the request) does not take its
/// last words as the note; the note finishes it.
#[test]
fn one_long_turn_hands_over_in_its_middle_on_auto() {
    let (db, _dir) = chat();
    // Its own id: the mark of a mid-turn request is kept by id across the process.
    db.conn()
        .execute_batch("PRAGMA foreign_keys = OFF")
        .unwrap();
    for t in ["sessions SET id", "session_events SET session_id"] {
        db.conn()
            .execute(&format!("UPDATE {t} = 'long1'"), [])
            .unwrap();
    }
    db.conn().execute_batch("PRAGMA foreign_keys = ON").unwrap();
    let call = |n: u64| {
        json!({"type": "assistant", "message": {"content": [], "usage": {"input_tokens": 5, "cache_read_input_tokens": n}}})
            .to_string()
    };
    let hub = Fake::default();
    // Ask me first: nothing in the middle of a turn (the offer waits for the turn's end).
    grew(&hub, &db, "long1", &call(200_000));
    assert!(hub.writes().is_empty() && hub.told.lock().unwrap().is_empty());
    let mut all = serde_json::Map::new();
    all.insert(
        "chatHandover".into(),
        json!({"when": "auto", "limit": 150_000}),
    );
    crate::settings::set_many(&db, &all).unwrap();
    grew(&hub, &db, "long1", &call(120_000));
    assert!(hub.writes().is_empty(), "under the limit");
    hub.runs.lock().unwrap().push("long1".into());
    grew(&hub, &db, "long1", &call(160_000));
    assert!(hub.writes().is_empty(), "a run's session is the runner's");
    hub.runs.lock().unwrap().clear();
    grew(&hub, &db, "long1", &call(160_000));
    let w = hub.writes();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].0, "long1");
    assert!(w[0].1.starts_with(HANDOVER_MARK));
    assert_eq!(get(&db, "long1").unwrap().stage, "asking");
    grew(&hub, &db, "long1", &call(170_000));
    assert_eq!(hub.writes().len(), 1, "asked once");
    // The turn that was going on ends before the agent read the request: still asking.
    agent::append_event(
        &db,
        "long1",
        &said("Edited cart.js; the totals are next.").to_string(),
    );
    agent::append_event(&db, "long1", &json!({"type": "result"}).to_string());
    turn_ended(&hub, &db, "long1");
    assert_eq!(get(&db, "long1").unwrap().stage, "asking");
    // Its note comes: the chat goes on in a new session from it.
    agent::append_event(&db, "long1", &said(NOTE).to_string());
    turn_ended(&hub, &db, "long1");
    let w = hub.writes();
    assert_eq!(w.len(), 2, "{w:#?}");
    assert!(w[1].1.starts_with(RESUME_MARK) && w[1].1.contains(NOTE));
}

/// A session that took a chat over counts from its first model call in the middle of its first turn too.
#[test]
fn a_session_that_took_over_counts_from_its_first_call_in_the_middle_of_a_turn() {
    let (db, _dir) = chat();
    db.conn()
        .execute_batch("PRAGMA foreign_keys = OFF")
        .unwrap();
    for t in ["sessions SET id", "session_events SET session_id"] {
        db.conn()
            .execute(&format!("UPDATE {t} = 'long2'"), [])
            .unwrap();
    }
    db.conn().execute_batch("PRAGMA foreign_keys = ON").unwrap();
    db.conn()
        .execute(
            "UPDATE sessions SET continues_from = 'older' WHERE id = 'long2'",
            [],
        )
        .unwrap();
    let mut all = serde_json::Map::new();
    all.insert(
        "chatHandover".into(),
        json!({"when": "auto", "limit": 150_000}),
    );
    crate::settings::set_many(&db, &all).unwrap();
    let call = |n: u64| {
        json!({"type": "assistant", "message": {"content": [], "usage": {"input_tokens": 5, "cache_read_input_tokens": n}}})
            .to_string()
    };
    let hub = Fake::default();
    grew(&hub, &db, "long2", &call(30_000));
    assert!(hub.writes().is_empty(), "its start");
    assert_eq!(not_now_at(&db, "long2"), 30_005);
    grew(&hub, &db, "long2", &call(120_000));
    assert!(hub.writes().is_empty(), "under the limit");
    // Past the limit in the same long first turn: asked at the limit, not 50k later.
    grew(&hub, &db, "long2", &call(152_000));
    assert_eq!(hub.writes().len(), 1);
    assert_eq!(not_now_at(&db, "long2"), 30_005);
}

// Step 8 (PLAN-JUDGE-CHAT): an index over the old chat and a tool to read its turns.

/// A project with sessions `ids`, each going on from the one before it, and the project's folder.
fn chain_of(ids: &[&str]) -> (Db, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("jagnar.db")).unwrap();
    let project = crate::projects::add(&db, &dir.path().to_string_lossy()).unwrap();
    for (i, id) in ids.iter().enumerate() {
        db.conn()
            .execute(
                "INSERT INTO sessions (id, project_id, title, agent, model, mode, status, created_at, updated_at)
                 VALUES (?1, ?2, 'Shop work', 'claude-code', 'm', 'default', 'idle', 1, 1)",
                params![id, project.id],
            )
            .unwrap();
        if i > 0 {
            agent::link(&db, id, ids[i - 1]).unwrap();
        }
    }
    (db, dir, project.path)
}

fn owner(db: &Db, id: &str, text: &str) {
    agent::append_event(
        db,
        id,
        &json!({"type": "jagnar_user", "text": text}).to_string(),
    );
}

fn agent_line(db: &Db, id: &str, line: Value) {
    agent::append_event(db, id, &line.to_string());
}

fn tool(name: &str, input: Value) -> Value {
    json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t", "name": name, "input": input}]}})
}

fn result(text: &str) -> Value {
    json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t", "content": text}]}})
}

const CORRECTION: &str =
    "No, don't add steps to PLAN.md. I told you twice: keep prices in cents, never as floats.";

#[test]
fn the_chat_index_lists_each_owner_turn_with_its_files_and_lifts_a_correction_word_for_word() {
    let (db, _dir, root) = chain_of(&["s0"]);
    owner(&db, "s0", "Build the cart page");
    agent_line(
        &db,
        "s0",
        tool("Read", json!({"file_path": format!("{root}/src/shop.rs")})),
    );
    agent_line(&db, "s0", result("fn shop() {}"));
    agent_line(
        &db,
        "s0",
        tool("Edit", json!({"file_path": format!("{root}/src/cart.rs")})),
    );
    agent_line(
        &db,
        "s0",
        said("The cart page is built; totals use floats."),
    );
    owner(&db, "s0", CORRECTION);
    agent_line(
        &db,
        "s0",
        tool(
            "Write",
            json!({"file_path": format!("{root}/src/price.rs")}),
        ),
    );
    agent_line(&db, "s0", said("Prices are now kept in cents."));
    // The handover request and the note are Jagnar's lines, not an owner turn.
    owner(&db, "s0", &request(160_000));
    agent_line(&db, "s0", said(NOTE));

    let turns = crate::chat_index::turns(&db, "s0");
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(turns[0].changed, vec!["src/cart.rs"]);
    assert_eq!(turns[0].read, vec!["src/shop.rs"]);
    assert_eq!(turns[1].changed, vec!["src/price.rs"]);

    let index = crate::chat_index::index_of(&db, "s0");
    assert!(
        index.index.contains("1. Build the cart page"),
        "{}",
        index.index
    );
    assert!(index.index.contains("src/cart.rs"), "{}", index.index);
    assert!(
        index.index.contains("The cart page is built"),
        "{}",
        index.index
    );
    assert!(
        index.index.contains("2. No, don't add steps"),
        "{}",
        index.index
    );
    assert!(index.index.contains("src/price.rs"), "{}", index.index);
    // Word for word, with its turn.
    assert!(
        index.lifted.contains(&format!("Turn 2: {CORRECTION}")),
        "{}",
        index.lifted
    );
    assert!(
        index.lifted.contains("Turn 1: Build the cart page"),
        "{}",
        index.lifted
    );
    assert!(!index.lifted.contains("Handover"), "{}", index.lifted);
}

#[test]
fn the_chat_turns_tool_reads_exactly_the_asked_turns_and_follows_continues_from() {
    let (db, dir, root) = chain_of(&["s0", "s1", "s2"]);
    owner(&db, "s0", "turn one words");
    agent_line(&db, "s0", said("reply one"));
    owner(&db, "s0", "turn two words");
    agent_line(
        &db,
        "s0",
        tool("Bash", json!({"command": "cargo test cart"})),
    );
    agent_line(&db, "s0", result("test result: ok. 3 passed"));
    agent_line(&db, "s0", said("reply two"));
    owner(
        &db,
        "s1",
        &resume_prompt(NOTE, "", "turn two words", 160_000, ""),
    );
    agent_line(&db, "s1", said("going on from the note"));
    owner(&db, "s1", "turn three words");
    agent_line(
        &db,
        "s1",
        tool("Edit", json!({"file_path": format!("{root}/src/cart.rs")})),
    );
    agent_line(&db, "s1", said("reply three"));
    owner(&db, "s1", "turn four words");
    agent_line(&db, "s1", said("reply four"));
    owner(&db, "s2", "the new session's own words");

    // The index at the s1 -> s2 handover numbers the whole chain.
    let index = crate::chat_index::index_of(&db, "s1");
    assert!(
        index.index.contains("4. turn four words"),
        "{}",
        index.index
    );
    assert!(
        index.lifted.contains("Turn 1: turn one words"),
        "{}",
        index.lifted
    );

    let read = crate::chat_index::read(&db, "s2", 2, 3).unwrap();
    for want in [
        "Turn 2",
        "turn two words",
        "cargo test cart",
        "3 passed",
        "reply two",
        "going on from the note",
        "Turn 3",
        "turn three words",
        "src/cart.rs",
        "reply three",
    ] {
        assert!(read.contains(want), "{want}: {read}");
    }
    for not in [
        "turn one words",
        "reply one",
        "turn four words",
        "the new session's own words",
    ] {
        assert!(!read.contains(not), "{not}: {read}");
    }
    // Past the end, and a chat that continues from nothing.
    assert!(
        crate::chat_index::read(&db, "s2", 9, 12)
            .unwrap_err()
            .contains("4 turns")
    );
    assert!(crate::chat_index::read(&db, "s0", 1, 1).is_err());

    // The jagnar MCP server offers it to the session it was started for.
    let mut server = crate::mcp::Server::new(dir.path())
        .with_memory(db.clone(), "p1")
        .with_session("s2");
    let names: Vec<String> = crate::mcp::Tools::list(&server)
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(names.contains(&"chat_turns".to_string()));
    let out = server
        .call("chat_turns", &json!({"from": 3, "to": 3}))
        .unwrap();
    assert!(
        out.contains("turn three words") && !out.contains("turn two words"),
        "{out}"
    );
    let bare = crate::mcp::Server::new(dir.path()).with_memory(db, "p1");
    assert!(
        !crate::mcp::Tools::list(&bare)
            .to_string()
            .contains("chat_turns")
    );
}

#[test]
fn the_chat_index_and_turn_reads_stay_bounded() {
    let (db, _dir, root) = chain_of(&["s0", "s1"]);
    let big = "x".repeat(50_000);
    for n in 0..400 {
        owner(
            &db,
            "s0",
            &format!("please do job {n} {}", "and more words ".repeat(30)),
        );
        agent_line(
            &db,
            "s0",
            tool("Edit", json!({"file_path": format!("{root}/src/f{n}.rs")})),
        );
        agent_line(&db, "s0", result(&big));
        agent_line(&db, "s0", said(&big));
    }
    owner(&db, "s0", CORRECTION);
    owner(&db, "s0", &big);
    let index = crate::chat_index::index_of(&db, "s0");
    assert!(
        index.index.chars().count() <= crate::chat_index::INDEX_MAX,
        "{}",
        index.index.len()
    );
    assert!(
        index.lifted.chars().count() <= crate::chat_index::LIFT_MAX,
        "{}",
        index.lifted.len()
    );
    // A short correction is never cut, however long the chat; a pasted wall is.
    assert!(
        index.lifted.contains(&format!("Turn 401: {CORRECTION}")),
        "{}",
        index.lifted
    );
    assert!(index.lifted.contains("Turn 402: xxx"), "{}", index.lifted);
    assert!(!index.lifted.contains(&big));

    let read = crate::chat_index::read(&db, "s1", 1, 400).unwrap();
    assert!(
        read.chars().count() <= crate::chat_index::READ_MAX + 200,
        "{}",
        read.len()
    );
    assert!(
        read.contains("Turn 1") && !read.contains("Turn 40\n"),
        "{read}"
    );
    assert!(read.contains("ask for"), "says how to go on: {read}");
}

// Step 9 (PLAN-JUDGE-CHAT): the new session starts from the note, the owner's own words and the index.

/// A long chat in session `id`: `turns` owner turns, each with a big tool output and a long reply; turn 3 is the
/// correction. Returns the size of the whole transcript in characters.
fn long_chat(db: &Db, id: &str, root: &str, turns: usize) -> usize {
    let output = "fn line() { let x = 1; }\n".repeat(800);
    let reply = "Done with this part; the next part follows. ".repeat(50);
    for n in 1..=turns {
        let words = match n {
            3 => CORRECTION.to_string(),
            n if n == turns => "Now finish the totals page".to_string(),
            n => format!("Please do job {n} on the shop"),
        };
        owner(db, id, &words);
        agent_line(
            db,
            id,
            tool("Read", json!({"file_path": format!("{root}/src/r{n}.rs")})),
        );
        agent_line(db, id, result(&output));
        agent_line(
            db,
            id,
            tool("Edit", json!({"file_path": format!("{root}/src/f{n}.rs")})),
        );
        agent_line(db, id, said(&reply));
    }
    crate::chat_handover::lines(db, id, 0, None)
        .iter()
        .map(|l| l.chars().count())
        .sum()
}

/// Hands session `id` over (the agent answers with NOTE) and gives the new session's first message.
fn handed_over(db: &Db, id: &str) -> String {
    let hub = Fake::default();
    begin(&hub, db, id, false).unwrap();
    agent::append_event(db, id, &said(NOTE).to_string());
    turn_ended(&hub, db, id);
    let w = hub.writes();
    assert!(w.len() >= 2, "{w:?}");
    w[1].1.clone()
}

#[test]
fn the_new_session_starts_from_the_note_the_owners_words_and_the_index_and_stays_small() {
    let (db, _dir, root) = chain_of(&["s0"]);
    let whole = long_chat(&db, "s0", &root, 150);
    let p = handed_over(&db, "s0");

    assert!(p.starts_with(RESUME_MARK), "{p}");
    let at = |what: &str| p.find(what).unwrap_or_else(|| panic!("{what}: {p}"));
    // In order: the note, the owner's words (word for word, the correction of turn 3 too), the index with how to read
    // a turn, the last request.
    let note = at(NOTE);
    let words = at(OWNER_WORDS_HEAD);
    let correction = at(&format!("Turn 3: {CORRECTION}"));
    let index = at("# Index of the earlier chat (150 turns)");
    let how = at("chat_turns");
    let last = at("The user's last request in that session:\n\nNow finish the totals page");
    assert!(
        note < words && words < correction && correction < index,
        "{p}"
    );
    assert!(index < how && how < last, "{p}");
    assert!(p.contains("src/f150.rs"), "the files of a turn: {p}");
    // Nothing else from the old chat: no tool output, no reply in full.
    assert!(!p.contains("fn line()"), "{p}");
    assert!(!p.contains(&"Done with this part; the next part follows. ".repeat(3)));

    let size = p.chars().count();
    eprintln!(
        "step 9 measure: transcript {whole} chars (~{}k tokens); resume message {size} chars (~{}k tokens); \
         note-only message {} chars",
        whole / 4000,
        size / 4000,
        resume_prompt(NOTE, "", "Now finish the totals page", 0, "")
            .chars()
            .count()
    );
    assert!(whole > 2_000_000, "a long chat: {whole}");
    assert!(size < 60_000, "{size}");
}

#[test]
fn an_agent_without_the_read_tool_gets_the_owners_words_and_is_told_the_turns_cannot_be_read() {
    let (db, _dir, root) = chain_of(&["s0"]);
    db.conn()
        .execute(
            "UPDATE sessions SET agent = ?1 WHERE id = 's0'",
            [agent::OWN_AGENT],
        )
        .unwrap();
    long_chat(&db, "s0", &root, 20);
    let p = handed_over(&db, "s0");
    assert!(p.contains(&format!("Turn 3: {CORRECTION}")), "{p}");
    assert!(p.contains("# Index of the earlier chat (20 turns)"), "{p}");
    assert!(!p.contains("chat_turns"), "{p}");
    assert!(p.contains("cannot be read"), "{p}");

    // Claude Code with Jagnar's tools turned off in Settings cannot read them either.
    let (db, _dir, root) = chain_of(&["s0"]);
    let off = json!({"agents": {"claude-code": {"indexTools": false}}});
    crate::settings::set_many(&db, off.as_object().unwrap()).unwrap();
    long_chat(&db, "s0", &root, 5);
    let p = handed_over(&db, "s0");
    assert!(
        p.contains("cannot be read") && !p.contains("chat_turns"),
        "{p}"
    );
}

#[test]
fn an_empty_chat_hands_over_with_the_note_only() {
    let (db, _dir) = chat();
    db.conn()
        .execute("DELETE FROM session_events WHERE session_id = 's1'", [])
        .unwrap();
    let p = handed_over(&db, "s1");
    assert!(p.contains(NOTE) && !p.contains(OWNER_WORDS_HEAD), "{p}");
}
