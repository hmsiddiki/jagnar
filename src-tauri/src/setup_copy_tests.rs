//! O1-S tests: a set-up copy is written sealed, read by another device of the account, and copied once.

use super::*;
use crate::memory_account::tests::{Machine, account};
use std::sync::Mutex;

fn set(m: &Machine, values: Value) {
    crate::settings::set_many(&m.db, values.as_object().unwrap()).unwrap();
}

fn get(m: &Machine, k: &str) -> Value {
    crate::settings::get_all(&m.db)
        .unwrap()
        .get(k)
        .cloned()
        .unwrap_or(Value::Null)
}

fn puts(acct: &std::sync::Arc<std::sync::Mutex<crate::memory_account::tests::Account>>) -> usize {
    acct.lock().unwrap().calls_matching(".qxs")
}

#[test]
fn only_settings_that_travel_go_and_what_names_this_machine_stays() {
    let all = json!({
        "brain": {"providers": [{"id": "openrouter"}], "models": []},
        "appearance": {"uiScale": 1.1},
        "languages": {"formatOnSave": true, "xdebugFile": "C:/x.log", "toolsOff": true},
        "agents": {"claude": {"model": "opus", "baseUrl": "http://127.0.0.1:8787"}},
        "rules": {"p1": {"fix": "x"}},
        "memoryDisk": {"mode": "account"},
        "masters": [],
        "startup": [{"id": "s"}],
    });
    let t = travel(all.as_object().unwrap());
    assert!(t.contains_key("brain") && t.contains_key("appearance"));
    for k in ["rules", "memoryDisk", "masters", "startup"] {
        assert!(!t.contains_key(k), "{k} belongs to the machine");
    }
    assert!(t["languages"].get("xdebugFile").is_none() && t["languages"].get("toolsOff").is_none());
    assert!(t["agents"]["claude"].get("baseUrl").is_none());

    let here = json!({
        "languages": {"xdebugFile": "/home/u/x.log", "toolsOff": false},
        "agents": {"claude": {"model": "sonnet", "baseUrl": "http://127.0.0.1:9999"}},
    });
    let m = merged(here.as_object().unwrap(), &t);
    assert_eq!(m["languages"]["formatOnSave"], true, "the copy's choice");
    assert_eq!(
        m["languages"]["xdebugFile"], "/home/u/x.log",
        "this machine's path stays"
    );
    assert_eq!(m["languages"]["toolsOff"], false);
    assert_eq!(m["agents"]["claude"]["model"], "opus");
    assert_eq!(m["agents"]["claude"]["baseUrl"], "http://127.0.0.1:9999");
    let sneaky = json!({"memoryDisk": {"mode": "off"}, "rules": {}});
    assert!(
        merged(&Map::new(), sneaky.as_object().unwrap()).is_empty(),
        "a copy never sets machine settings"
    );
}

/// This PC is set up and syncs memory; its copy goes to the account sealed and only when something changed. A new
/// device lists it before it has the key, gets the key with one Yes, sees what would come over, and copies it once:
/// settings without keys first, keys only when asked; its own machine settings stay.
#[test]
fn o1s_a_new_device_is_set_up_like_this_pc() {
    let acct = account();
    let pc = Machine::new(&acct, "s-1111aaaa", "Office PC");
    set(
        &pc,
        json!({
            "brain": {"providers": [{"id": "openrouter", "kind": "openai"}, {"id": "ollama", "kind": "ollama"}],
                      "models": [{"id": "ollama/qwen3-coder:30b"}, {"id": "openrouter/free-1"}], "local": true, "omniAssist": false},
            "appearance": {"editorFontSize": 15, "uiScale": 1, "minimap": false},
            "team": {"mode": "paid-decides"},
            "rules": {"pc-project": {"fix": "claude"}},
        }),
    );
    pc.on();
    pc.look();
    assert_eq!(puts(&acct), 1, "the copy is written");
    {
        let a = acct.lock().unwrap();
        let (sealed, _, _) = a.files.iter().find(|(n, _)| n.ends_with(".qxs")).unwrap().1;
        let text = String::from_utf8_lossy(sealed);
        assert!(
            !text.contains("sk-test-key") && !text.contains("qwen3"),
            "the site cannot read it"
        );
    }
    pc.look();
    pc.look();
    assert_eq!(puts(&acct), 1, "nothing changed: not written again");
    set(
        &pc,
        json!({"appearance": {"editorFontSize": 16, "uiScale": 1, "minimap": false}}),
    );
    pc.look();
    assert_eq!(puts(&acct), 2, "a changed setting is written");

    // The Mac: signed in, its own settings, no key yet.
    let mac = Machine::new(&acct, "s-2222bbbb", "Mac mini");
    set(
        &mac,
        json!({"rules": {"mac-project": {"fix": "own"}}, "appearance": {"editorFontSize": 12}}),
    );
    let listed = mac.with(list).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Office PC", "listed by name before the key");
    assert!(
        mac.with(|c| preview(c, &listed[0].file)).is_err(),
        "no key yet"
    );
    mac.on();
    pc.look();
    pc.say("s-2222bbbb", "yes");
    mac.look();

    let p = mac.with(|c| preview(c, &listed[0].file)).unwrap();
    assert_eq!(p.name, "Office PC");
    assert!(
        p.settings.contains(&"brain".to_string()) && !p.settings.contains(&"rules".to_string())
    );
    assert_eq!(p.keys, vec!["openrouter"]);
    assert_eq!(p.local_models, vec!["qwen3-coder:30b"]);

    let kept: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let keep = |id: &str, k: &str| {
        kept.lock().unwrap().push((id.into(), k.into()));
        Ok(())
    };
    let done = mac
        .with(|c| apply_with(c, &listed[0].file, true, false, &keep))
        .unwrap();
    assert!(done.settings >= 3 && done.keys.is_empty());
    assert!(kept.lock().unwrap().is_empty(), "keys only when ticked");
    assert_eq!(
        get(&mac, "appearance")["editorFontSize"],
        16,
        "the PC's appearance"
    );
    assert_eq!(get(&mac, "team")["mode"], "paid-decides");
    assert_eq!(
        get(&mac, "brain")["models"][0]["id"],
        "ollama/qwen3-coder:30b"
    );
    assert_eq!(
        get(&mac, "rules"),
        json!({"mac-project": {"fix": "own"}}),
        "its own run rules stay"
    );
    assert_eq!(
        get(&mac, "memoryDisk")["mode"],
        "account",
        "its memory disk choice stays"
    );
    assert_eq!(get(&mac, OFFER_KEY), "done");

    mac.with(|c| apply_with(c, &listed[0].file, false, true, &keep))
        .unwrap();
    assert_eq!(
        *kept.lock().unwrap(),
        vec![("openrouter".to_string(), "sk-test-key".to_string())]
    );
}

/// STABLE-FLOWS 0.1.86 (Mac): after a device signed in again, "Set this computer up like another device?" named its
/// copy "A device": the copy was written by the old sign-in, and with nothing changed it was never written again.
#[test]
fn a_copy_written_before_a_new_sign_in_is_written_again_under_the_new_one() {
    let acct = account();
    let mut pc = Machine::new(&acct, "s-1111aaaa", "Office PC");
    pc.on();
    pc.look();
    assert_eq!(puts(&acct), 1);
    let mac = Machine::new(&acct, "s-2222bbbb", "Mac mini");
    assert_eq!(mac.with(list).unwrap()[0].name, "Office PC");

    pc.sign_in_again("s-1111cccc", "Office PC");
    assert_eq!(
        mac.with(list).unwrap()[0].name,
        "",
        "the old sign-in is gone"
    );
    pc.look();
    assert_eq!(puts(&acct), 2, "written again under the new sign-in");
    assert_eq!(mac.with(list).unwrap()[0].name, "Office PC");
    pc.look();
    assert_eq!(puts(&acct), 2, "named again: not written again");

    // A writer the account lists without a name even after the new write: written at most once more, no loop.
    acct.lock().unwrap().names.remove("s-1111cccc");
    pc.look();
    pc.look();
    pc.look();
    assert_eq!(puts(&acct), 3, "once more, then held");
}

#[test]
fn a_copy_name_is_checked_before_it_is_asked_for() {
    let acct = account();
    let pc = Machine::new(&acct, "s-3333cccc", "PC");
    pc.on();
    assert!(pc.with(|c| preview(c, "../users/me")).is_err());
    assert!(
        pc.with(|c| preview(c, "abc.qxm")).is_err(),
        "only set-up copies"
    );
}
