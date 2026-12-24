//! PLAN-MULTI-RELAY 2 tests: the relay list comes with the signed knowledge release; the built-in default is always
//! first; stopped, broken and repeated relays are dropped; an older Jagnar skips the part.

use super::*;
use crate::knowledge::{keygen, sign};
use crate::knowledge_pack::{kept_with, parse, take};
use serde_json::json;

const PIN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn items() -> Value {
    json!([
        {"address": format!("wss://203.0.113.8:47443#pin={PIN}"), "name": "Bangladesh",
         "region": {"country": "BD", "place": "Dhaka"}},
        {"address": "wss://de.relay.example.net", "name": "Germany",
         "region": {"country": "DE", "place": "Falkenstein"}},
        {"address": "wss://old.relay.example.net", "name": "Old",
         "region": {"country": "US", "place": "Ohio"}, "stopped": true},
    ])
}

fn release(version: u64, items: Value, needs: &str) -> String {
    json!({"format": 2, "version": version, "published": "2026-12-24", "note": "Relays",
           "parts": {"relays": {"needs": needs, "items": items}}})
    .to_string()
}

fn names(list: &[RelayEntry]) -> Vec<&str> {
    list.iter().map(|r| r.name.as_str()).collect()
}

#[test]
fn a_good_list_is_read_with_the_default_first_and_stopped_relays_dropped() {
    let pack = parse(&release(1, items(), "0.1.119"), "0.1.119").unwrap();
    assert_eq!(pack.relays().len(), 3);
    assert_eq!(pack.summary(), "3 relays");
    let list = from_pack(Some(&pack));
    assert_eq!(names(&list), vec!["Jagnar relay", "Bangladesh", "Germany"]);
    assert_eq!(list[0].address, DEFAULT_RELAY);
    assert_eq!(
        list[1].address,
        format!("wss://203.0.113.8:47443#pin={PIN}")
    );
    assert_eq!(list[2].region.country, "DE");
    assert!(list.iter().all(|r| !r.stopped));
}

#[test]
fn no_knowledge_means_the_default_alone() {
    assert_eq!(from_pack(None), vec![default_relay()]);
    let db = Db::open_in_memory().unwrap();
    let (_, public) = keygen().unwrap();
    assert_eq!(relays_with(&db, &public, "0.1.119"), vec![default_relay()]);
}

#[test]
fn an_older_jagnar_skips_the_relay_part() {
    let pack = parse(&release(1, items(), "0.1.200"), "0.1.119").unwrap();
    assert_eq!(pack.skipped, vec!["relays"]);
    assert!(pack.relays().is_empty());
    assert_eq!(from_pack(Some(&pack)), vec![default_relay()]);
}

#[test]
fn the_kept_list_counts_only_with_its_signature_and_a_stopped_relay_goes_at_the_next_release() {
    let db = Db::open_in_memory().unwrap();
    let (secret, public) = keygen().unwrap();
    let v1 = release(1, items(), "0.1.119");
    let sig1 = sign(v1.as_bytes(), &secret).unwrap();

    // A list changed after signing (a relay slipped in) is refused.
    let slipped = v1.replace("de.relay.example.net", "evil.example.net");
    assert!(take(&db, &slipped, &sig1, &public, "0.1.119").is_err());
    assert_eq!(relays_with(&db, &public, "0.1.119"), vec![default_relay()]);

    take(&db, &v1, &sig1, &public, "0.1.119").unwrap().unwrap();
    assert_eq!(
        names(&relays_with(&db, &public, "0.1.119")),
        vec!["Jagnar relay", "Bangladesh", "Germany"]
    );

    // Changed in the database, the kept list counts for nothing.
    db.conn()
        .execute(
            "UPDATE flags SET value = replace(value, 'de.relay.example.net', 'evil.example.net') WHERE key = 'knowledge-release'",
            [],
        )
        .unwrap();
    assert_eq!(relays_with(&db, &public, "0.1.119"), vec![default_relay()]);

    // The next release stops Germany: dropped with no app update.
    let mut stopped = items();
    stopped[1]["stopped"] = json!(true);
    let v2 = release(2, stopped, "0.1.119");
    let sig2 = sign(v2.as_bytes(), &secret).unwrap();
    take(&db, &v2, &sig2, &public, "0.1.119").unwrap().unwrap();
    assert!(kept_with(&db, &public, "0.1.119").is_some());
    assert_eq!(
        names(&relays_with(&db, &public, "0.1.119")),
        vec!["Jagnar relay", "Bangladesh"]
    );
}

#[test]
fn a_bad_relay_item_refuses_the_release() {
    let bad = |what: &str, change: &dyn Fn(&mut Value)| {
        let mut it = items();
        change(&mut it);
        let e = parse(&release(1, it, "0.1.119"), "0.1.119").unwrap_err();
        assert!(e.contains(what), "{what}: {e}");
    };
    bad("wss://", &|it| {
        it[1]["address"] = json!("http://de.relay.example.net")
    });
    bad("wss://", &|it| {
        it[1]["address"] = json!("ws://de.relay.example.net")
    });
    bad("#pin=", &|it| {
        it[0]["address"] = json!("wss://203.0.113.8:47443#pin=short")
    });
    bad("no address", &|it| it[1]["address"] = json!(""));
    bad("twice", &|it| {
        it[2]["address"] = json!("WSS://DE.relay.example.net/")
    });
    bad("country", &|it| {
        it[1]["region"]["country"] = json!("Germany")
    });
    bad("place", &|it| it[1]["region"] = json!({"country": "DE"}));
    bad("name", &|it| it[1]["name"] = json!(""));
    bad("stopped", &|it| it[2]["stopped"] = json!("yes"));
    // An older Jagnar checks the part too: a broken list is refused everywhere.
    let mut it = items();
    it[1]["address"] = json!("http://x");
    assert!(parse(&release(1, it, "0.1.200"), "0.1.119").is_err());
}

#[test]
fn repeats_broken_entries_and_the_default_are_handled_in_a_plain_list() {
    let r = |address: &str, name: &str| RelayEntry {
        address: address.into(),
        name: name.into(),
        region: Region {
            country: "DE".into(),
            place: "Berlin".into(),
        },
        stopped: false,
    };
    let mut stopped_default = r("wss://Relay.Jagnar.com/", "Singapore");
    stopped_default.stopped = true;
    let list = usable(&[
        stopped_default,
        r("wss://a.example.net", "A"),
        r("WSS://A.example.net", "A again"),
        r("", "Empty"),
        r("http://b.example.net", "Broken"),
        r("wss://c.example.net", "C"),
    ]);
    // The default stays (every Jagnar knows it) and takes the listed name; repeats and broken ones go.
    assert_eq!(names(&list), vec!["Singapore", "A", "C"]);
    assert_eq!(list[0].address, DEFAULT_RELAY);
    assert!(!list[0].stopped);
}
