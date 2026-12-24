use super::*;
use crate::relay_list::{Region, default_relay};

fn relay(address: &str, country: &str) -> RelayEntry {
    RelayEntry {
        address: address.into(),
        name: country.into(),
        region: Region {
            country: country.into(),
            place: country.into(),
        },
        stopped: false,
    }
}

fn countries(list: &[RelayEntry]) -> Vec<&str> {
    list.iter().map(|r| r.region.country.as_str()).collect()
}

#[test]
fn the_first_pick_follows_the_time_zone_and_an_unknown_zone_keeps_the_list_order() {
    let list = vec![
        relay("wss://sg.example", "SG"),
        relay("wss://de.example", "DE"),
        relay("wss://bd.example", "BD"),
    ];
    assert_eq!(
        countries(&by_nearness(&list, Some("Asia/Dhaka"))),
        ["BD", "SG", "DE"]
    );
    assert_eq!(
        countries(&by_nearness(&list, Some("Asia/Singapore"))),
        ["SG", "BD", "DE"]
    );
    assert_eq!(
        countries(&by_nearness(&list, Some("Europe/Berlin"))),
        ["DE", "BD", "SG"]
    );
    // A zone not in the table goes by its continent.
    assert_eq!(
        countries(&by_nearness(&list, Some("Europe/Tallinn")))[0],
        "DE"
    );
    assert_eq!(
        countries(&by_nearness(&list, Some("America/New_York")))[0],
        "DE"
    );
    for unknown in [None, Some("UTC"), Some("Etc/UTC"), Some("Nowhere/Else")] {
        assert_eq!(
            countries(&by_nearness(&list, unknown)),
            ["SG", "DE", "BD"],
            "{unknown:?}"
        );
    }
    // A relay of an unknown country goes after the known ones.
    let mut odd = list.clone();
    odd.insert(0, relay("wss://xx.example", "XX"));
    assert_eq!(
        countries(&by_nearness(&odd, Some("Asia/Dhaka"))),
        ["BD", "SG", "DE", "XX"]
    );
}

#[test]
fn the_default_and_the_set_relay_are_always_kept_beside_the_nearest_others() {
    let mut list = vec![default_relay()];
    for (a, c) in [
        ("wss://de.example", "DE"),
        ("wss://bd.example", "BD"),
        ("wss://in.example", "IN"),
        ("wss://fr.example", "FR"),
        ("wss://us.example", "US"),
    ] {
        list.push(relay(a, c));
    }
    // Set to the default: the default plus the three nearest others, nearest first.
    let kept = choose(&list, DEFAULT_RELAY, Some("Europe/Berlin"), COMPUTER_RELAYS);
    assert_eq!(countries(&kept), ["DE", "FR", "IN", "SG"]);
    assert_eq!(kept[3].address, DEFAULT_RELAY);
    let kept = choose(&list, "", Some("Asia/Dhaka"), COMPUTER_RELAYS);
    assert_eq!(countries(&kept), ["BD", "IN", "SG", "DE"]);
    // A phone: its best one and the default.
    let kept = choose(&list, DEFAULT_RELAY, Some("Europe/Berlin"), PHONE_RELAYS);
    assert_eq!(countries(&kept), ["DE", "SG"]);
    // Set to a relay of its own (not in the list): it stays, the default too, and it counts as one of the others.
    let own = "wss://own.example";
    let kept = choose(&list, own, Some("Europe/Berlin"), COMPUTER_RELAYS);
    let addresses: Vec<&str> = kept.iter().map(|r| r.address.as_str()).collect();
    assert_eq!(addresses.len(), 4, "{addresses:?}");
    assert!(addresses.contains(&own) && addresses.contains(&DEFAULT_RELAY));
    assert_eq!(
        *addresses.last().unwrap(),
        own,
        "an unknown region goes last"
    );
    // A stopped relay is never picked; no zone keeps the list order.
    list[1].stopped = true;
    let kept = choose(&list, DEFAULT_RELAY, None, COMPUTER_RELAYS);
    assert_eq!(countries(&kept), ["SG", "BD", "IN", "FR"]);
}
