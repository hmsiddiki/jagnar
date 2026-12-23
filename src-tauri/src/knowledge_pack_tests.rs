//! O1-K tests: a release is read part by part for this Jagnar's version, taken only when newer and signed, kept with
//! its signature checked again, and says in one Inbox line what it brings.

use super::*;
use crate::knowledge::{keygen, sign};
use std::cell::RefCell;

fn release(version: u64, parts: Value) -> String {
    json!({"format": 2, "version": version, "published": "2026-11-30", "note": "Test release", "parts": parts})
        .to_string()
}

fn parts() -> Value {
    json!({
        "freeProviders": {"needs": "0.1.60", "checkedOn": "2026-11-30", "items": [
            {"id": "groq", "name": "Groq", "how": "key", "url": "https://console.groq.com/keys", "note": "fast"}]},
        "localModels": {"needs": "0.1.60", "items": [
            {"name": "qwen3-coder:30b", "role": "coder", "sizeGb": 19, "thinking": false, "note": "coding"}]},
        "modelNotes": {"needs": "0.1.60", "items": [
            {"model": "openrouter/some-model", "tools": "unreliable", "problems": "tool calls often break"}]},
        "modelStrength": {"needs": "0.1.113", "items": [
            {"model": "gemini*pro", "score": 85}, {"model": "llama3*70b", "score": 45}]},
        "responses": {"needs": "0.1.60", "items": [
            {"id": "busy-provider", "when": "provider is busy", "do": "wait", "minutes": 5, "say": "The provider is busy"},
            {"id": "lockfile", "when": "index\\.lock", "do": "tell", "say": "Remove .git/index.lock only when no git runs."}]},
    })
}

#[test]
fn a_release_is_read_part_by_part_for_this_version() {
    let p = parse(&release(2, parts()), "0.1.60").unwrap();
    assert_eq!(p.version, 2);
    // modelStrength needs 0.1.113, newer than 0.1.60: skipped there, taken by a newer Jagnar.
    assert_eq!(p.parts.len(), 4);
    assert_eq!(p.skipped, vec!["modelStrength"]);
    let newer = parse(&release(2, parts()), "0.1.113").unwrap();
    assert_eq!(
        newer.parts["modelStrength"]["items"][0]["model"],
        "gemini*pro"
    );
    assert!(newer.summary().contains("2 model strengths"));
    assert_eq!(p.responses().len(), 2);
    assert_eq!(
        p.summary(),
        "1 free provider, 1 local model, 1 model note, 2 smart responses"
    );

    // An older Jagnar skips the parts it cannot use and takes the rest.
    let mut newer = parts();
    newer["responses"]["needs"] = json!("0.2.0");
    newer["brainMethods"] = json!({"needs": "0.3.0", "items": []});
    let p = parse(&release(3, newer), "0.1.60").unwrap();
    assert!(!p.parts.contains_key("responses"));
    assert_eq!(
        p.skipped,
        vec!["brainMethods", "modelStrength", "responses"]
    );
    assert!(p.responses().is_empty());
}

#[test]
fn a_broken_release_is_refused_everywhere() {
    let bad = |what: &str, change: &dyn Fn(&mut Value)| {
        let mut p = parts();
        change(&mut p);
        let e = parse(&release(2, p), "0.1.60").unwrap_err();
        assert!(e.contains(what), "{what}: {e}");
    };
    bad("https", &|p| {
        p["freeProviders"]["items"][0]["url"] = json!("http://x")
    });
    bad("twice", &|p| {
        let one = p["freeProviders"]["items"][0].clone();
        p["freeProviders"]["items"]
            .as_array_mut()
            .unwrap()
            .push(one)
    });
    bad("pattern", &|p| {
        p["responses"]["items"][1]["when"] = json!("(unclosed")
    });
    bad("must be \"wait\"", &|p| {
        p["responses"]["items"][1]["do"] = json!("run")
    });
    bad("1 to 120", &|p| {
        p["responses"]["items"][0]["minutes"] = json!(0)
    });
    bad("version", &|p| p["localModels"]["needs"] = json!("soon"));
    bad("says nothing", &|p| {
        p["modelNotes"]["items"][0] = json!({"model": "x"})
    });
    bad("score must be", &|p| {
        p["modelStrength"]["items"][0]["score"] = json!(150)
    });
    bad("score must be", &|p| {
        p["modelStrength"]["items"][1] = json!({"model": "x"})
    });
    bad("bad name", &|p| {
        p["modelStrength"]["items"][0]["model"] = json!("bad name*")
    });
    // Also a broken part this Jagnar would skip.
    bad("https", &|p| {
        p["freeProviders"]["needs"] = json!("9.0.0");
        p["freeProviders"]["items"][0]["url"] = json!("ftp://x")
    });
    assert!(
        parse(&json!({"format": 3}).to_string(), "0.1.60")
            .unwrap_err()
            .contains("newer Jagnar")
    );
    assert!(parse(&release(2, json!({})), "0.1.60").is_err());
}

#[test]
fn only_a_newer_signed_release_is_taken_and_kept_with_its_signature() {
    let db = Db::open_in_memory().unwrap();
    let (secret, public) = keygen().unwrap();
    let v2 = release(2, parts());
    let sig2 = sign(v2.as_bytes(), &secret).unwrap();

    // A changed file or another key is refused.
    let changed = v2.replace("Test release", "Changed");
    assert!(take(&db, &changed, &sig2, &public, "0.1.60").is_err());
    let (other, _) = keygen().unwrap();
    let foreign = sign(v2.as_bytes(), &other).unwrap();
    assert!(take(&db, &v2, &foreign, &public, "0.1.60").is_err());
    assert!(kept_with(&db, &public, "0.1.60").is_none());

    assert_eq!(
        take(&db, &v2, &sig2, &public, "0.1.60")
            .unwrap()
            .unwrap()
            .version,
        2
    );
    assert_eq!(kept_with(&db, &public, "0.1.60").unwrap().version, 2);
    assert!(
        take(&db, &v2, &sig2, &public, "0.1.60").unwrap().is_none(),
        "the same one again"
    );

    // Never an older one.
    let v1 = release(1, parts());
    let sig1 = sign(v1.as_bytes(), &secret).unwrap();
    assert!(take(&db, &v1, &sig1, &public, "0.1.60").unwrap().is_none());
    assert_eq!(kept_with(&db, &public, "0.1.60").unwrap().version, 2);

    // The kept copy is checked again on every read: changed in the database, it counts for nothing.
    db.conn()
        .execute(
            "UPDATE flags SET value = replace(value, 'Test release', 'Changed') WHERE key = ?1",
            [KEPT],
        )
        .unwrap();
    assert!(kept_with(&db, &public, "0.1.60").is_none());
    assert!(state_with(&db, &public, "0.1.60")["release"].is_null());
}

/// A one-shot local web server answering `/k.json` and `/k.json.sig`.
fn serve(body: String, sig: String) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let answer = if first.contains(".sig ") { &sig } else { &body };
            let mut s = stream;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}/k.json")
}

#[test]
fn the_check_takes_a_newer_release_by_itself_with_one_inbox_line() {
    let db = Db::open_in_memory().unwrap();
    let (secret, public) = keygen().unwrap();
    let body = release(2, parts());
    let sig = sign(body.as_bytes(), &secret).unwrap();
    let url = serve(body, sig);
    let told = RefCell::new(0);
    let tell = |_: &Value| *told.borrow_mut() += 1;

    let st = check_with(&db, &url, &public, "0.1.60", &tell);
    assert_eq!(st["release"]["version"], 2);
    assert_eq!(st["error"], "");
    assert!(st["checkedAt"].as_i64().unwrap() > 0);
    let items = crate::inbox::list(&db).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, "knowledge");
    assert!(items[0].text.contains("2 smart responses"));
    assert_eq!(*told.borrow(), 1);

    // The next look finds nothing new: no second line.
    check_with(&db, &url, &public, "0.1.60", &tell);
    assert_eq!(crate::inbox::list(&db).unwrap().len(), 1);
    assert_eq!(*told.borrow(), 1);
    assert_eq!(responses_with(&db, &public).len(), 2);
}

fn responses_with(db: &Db, key: &str) -> Vec<Response> {
    kept_with(db, key, "0.1.60")
        .map(|p| p.responses())
        .unwrap_or_default()
}

#[test]
fn a_failed_look_is_kept_and_the_release_stays() {
    let db = Db::open_in_memory().unwrap();
    let st = check_with(&db, "http://example.com/k.json", "x", "0.1.60", &|_| {});
    assert!(st["error"].as_str().unwrap().contains("https"));
    assert!(st["release"].is_null());
}

#[test]
fn a_test_key_counts_only_for_an_address_on_this_machine() {
    assert_eq!(trusted_key_for("http://127.0.0.1:9/k.json", Some("T")), "T");
    assert_eq!(
        trusted_key_for(
            "https://download.jagnar.com/releases/knowledge2.json",
            Some("T")
        ),
        knowledge::PUBLIC_KEY
    );
    assert_eq!(
        trusted_key_for("http://127.0.0.1.evil.com/k", Some("T")),
        knowledge::PUBLIC_KEY
    );
}

#[test]
fn a_response_matches_by_its_pattern_without_case() {
    let p = parse(&release(2, parts()), "0.1.60").unwrap();
    let r = p.responses();
    assert!(r[0].matches("Error: Provider is BUSY, try later"));
    assert!(!r[0].matches("all fine"));
    assert!(r[1].matches("fatal: Unable to create '.git/index.lock': File exists."));
}

#[test]
fn a_kept_release_clears_older_knowledge_lines_and_keeps_its_own() {
    let db = Db::open_in_memory().unwrap();
    let old = crate::inbox::NewItem {
        kind_of: "info".into(),
        kind: "knowledge".into(),
        title: "Newer knowledge from Jagnar (version 1, 2026-11-11)".into(),
        text: String::new(),
        key: Some("knowledge:1".into()),
        open: None,
        form: None,
        source: None,
    };
    crate::inbox::add_new(&db, &old).unwrap();
    let (secret, public) = keygen().unwrap();
    let body = release(2, parts());
    let sig = sign(body.as_bytes(), &secret).unwrap();
    let url = serve(body, sig);
    check_with(&db, &url, &public, "0.1.60", &|_| {});
    let open: Vec<String> = crate::inbox::list(&db)
        .unwrap()
        .into_iter()
        .filter(|i| i.status == "open")
        .filter_map(|i| i.key)
        .collect();
    assert_eq!(
        open,
        vec!["knowledge:2"],
        "the old line went, the new one stays"
    );
}

#[test]
fn claude_model_rows_are_checked_and_read() {
    let with = |items: Value| {
        release(
            4,
            json!({"claudeModels": {"needs": "0.1.60", "checkedOn": "2026-12-23", "items": items}}),
        )
    };
    let good = json!([
        {"id": "claude-opus-5-6", "label": "Opus 5.6", "family": "opus", "price": [4, 20], "status": "served"},
        {"id": "claude-opus-5", "label": "Opus 5", "family": "opus", "price": [5, 25], "status": "retiring",
            "retires": "2027-02-01"},
        {"id": "claude-fable-5", "label": "Fable 5", "family": "fable", "price": [10, 50], "status": "retired"},
    ]);
    let p = parse(&with(good.clone()), "0.1.60").unwrap();
    let rows = p.claude_models();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].retires, "2027-02-01");
    assert_eq!(rows[2].status, "retired");
    assert_eq!(p.summary(), "3 Claude models");
    // A row without a status is served.
    let p = parse(
        &with(json!([{"id": "claude-x-1", "label": "X 1", "family": "x", "price": [1, 2]}])),
        "0.1.60",
    )
    .unwrap();
    assert_eq!(p.claude_models()[0].status, "served");

    let bad = |what: &str, change: &dyn Fn(&mut Value)| {
        let mut items = good.clone();
        change(&mut items);
        let e = parse(&with(items), "0.1.60").unwrap_err();
        assert!(e.contains(what), "{what}: {e}");
    };
    bad("status", &|i| i[0]["status"] = json!("gone"));
    bad("price", &|i| i[0]["price"] = json!([4]));
    bad("price", &|i| i[0]["price"] = json!([-1, 2]));
    bad("family", &|i| i[0]["family"] = json!("Opus"));
    bad("label", &|i| i[0]["label"] = json!(""));
    bad("retires", &|i| i[1]["retires"] = json!("soon"));
    bad("twice", &|i| {
        let one = i[0].clone();
        i.as_array_mut().unwrap().push(one)
    });
    bad("bad name", &|i| i[0]["id"] = json!("claude opus"));
}

#[test]
fn paid_roles_are_checked_and_counted() {
    let with = |items: Value| {
        release(
            4,
            json!({"paidRoles": {"needs": "0.1.60", "checkedOn": "2026-12-23", "items": items}}),
        )
    };
    let good = json!([{"agent": "claude-code", "talker": "haiku", "reviewer": "opus"}]);
    let p = parse(&with(good.clone()), "0.1.60").unwrap();
    assert_eq!(p.summary(), "1 paid agent's voice roles");
    assert_eq!(p.parts["paidRoles"]["items"][0]["reviewer"], "opus");

    let bad = |what: &str, change: &dyn Fn(&mut Value)| {
        let mut items = good.clone();
        change(&mut items);
        let e = parse(&with(items), "0.1.60").unwrap_err();
        assert!(e.contains(what), "{what}: {e}");
    };
    bad("talker", &|i| i[0]["talker"] = json!(""));
    bad("reviewer", &|i| i[0]["reviewer"] = json!("claude opus"));
    bad("bad name", &|i| i[0]["agent"] = json!(""));
    bad("twice", &|i| {
        let one = i[0].clone();
        i.as_array_mut().unwrap().push(one)
    });
}
