use super::*;
use crate::relay_list::Region;

fn entry(address: &str, country: &str) -> RelayEntry {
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

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn samples(rtts: &[Option<u64>]) -> Vec<Sample> {
    let t0 = Instant::now();
    rtts.iter()
        .enumerate()
        .map(|(i, r)| Sample {
            at: t0 + secs(i as u64),
            rtt: r.map(ms),
        })
        .collect()
}

/// Three relays (the Bangladesh one nearest, then Singapore, then Germany), all up at `t0`.
fn three(t0: Instant) -> Table {
    let mut t = Table::default();
    t.set_relays(&[
        entry("wss://bd", "BD"),
        entry("wss://sg", "SG"),
        entry("wss://de", "DE"),
    ]);
    for a in ["wss://bd", "wss://sg", "wss://de"] {
        t.set_up(a, true, t0);
    }
    t
}

/// Every relay answers a ping at `at` with its round trip (None: dropped).
fn ping(t: &mut Table, at: Instant, bd: Option<u64>, sg: Option<u64>, de: Option<u64>) {
    t.record("wss://bd", at, bd.map(ms));
    t.record("wss://sg", at, sg.map(ms));
    t.record("wss://de", at, de.map(ms));
}

#[test]
fn the_score_is_the_median_round_trip_plus_a_share_of_the_drop_penalty() {
    // Too few samples: no score (the time-zone order holds).
    assert_eq!(score(&samples(&[Some(40), Some(50)])), None);
    // The median, not the mean: one slow ping does not count much.
    assert_eq!(
        score(&samples(&[Some(40), Some(900), Some(50)])),
        Some(ms(50))
    );
    assert_eq!(
        score(&samples(&[Some(40), Some(60), Some(50), Some(70)])),
        Some(ms(55))
    );
    // One ping of four dropped: a quarter of the penalty.
    assert_eq!(
        score(&samples(&[Some(40), None, Some(40), Some(40)])),
        Some(ms(40) + DROP_PENALTY / 4)
    );
    // Nothing answered: the worst score.
    assert_eq!(
        score(&samples(&[None, None, None])),
        Some(NO_ANSWER + DROP_PENALTY)
    );
    // Clearly slow: over twice the best and 150 ms more.
    assert!(clearly_slow(ms(400), ms(100)));
}

#[test]
fn clearly_slow_needs_both_twice_and_the_extra() {
    assert!(clearly_slow(ms(190), ms(30)));
    // Twice as slow, but only 60 ms more: not worth a move.
    assert!(!clearly_slow(ms(120), ms(60)));
    // 200 ms more, but not twice.
    assert!(!clearly_slow(ms(500), ms(300)));
}

#[test]
fn the_measurement_beats_the_time_zone_guess_once_there_are_a_few_samples() {
    let t0 = Instant::now();
    let mut t = three(t0);
    // Nothing measured: the time-zone order.
    assert_eq!(t.order(t0), ["wss://bd", "wss://sg", "wss://de"]);
    // Two samples each: still the guess.
    ping(&mut t, t0 + secs(1), Some(200), Some(40), Some(90));
    ping(&mut t, t0 + secs(16), Some(210), Some(45), Some(95));
    assert_eq!(t.order(t0 + secs(16)), ["wss://bd", "wss://sg", "wss://de"]);
    // A third: the measured order.
    ping(&mut t, t0 + secs(31), Some(190), Some(42), Some(92));
    assert_eq!(t.order(t0 + secs(31)), ["wss://sg", "wss://de", "wss://bd"]);
    assert_eq!(t.preferred(t0 + secs(31)).as_deref(), Some("wss://sg"));
    // Close scores keep the nearer one first.
    let mut close = three(t0);
    for i in 0..3 {
        ping(&mut close, t0 + secs(i), Some(30), Some(40), Some(45));
    }
    assert_eq!(
        close.order(t0 + secs(3)),
        ["wss://bd", "wss://sg", "wss://de"]
    );
    // A relay that is down goes last, whatever it measured.
    t.set_up("wss://sg", false, t0 + secs(40));
    assert_eq!(t.order(t0 + secs(40)), ["wss://de", "wss://bd", "wss://sg"]);
    // The table step 5 shows.
    let rows = t.rows(t0 + secs(40));
    assert_eq!(rows[1].name, "SG");
    assert!(!rows[1].up);
    assert_eq!(rows[1].rtt_ms, Some(42));
    assert_eq!(rows[0].samples, 3);
}

#[test]
fn old_samples_leave_the_window_and_pings_come_sooner_while_a_relay_settles() {
    let t0 = Instant::now();
    let mut t = three(t0);
    assert!(t.probe_due("wss://bd", t0));
    assert!(!t.probe_due("wss://bd", t0 + secs(5)));
    // New: pinged every PROBE_SOON.
    assert!(t.probe_due("wss://bd", t0 + PROBE_SOON));
    for i in 0..4 {
        t.record("wss://bd", t0 + secs(i * 15), Some(ms(30)));
    }
    // Good for COME_BACK with enough samples: settled, pinged every PROBE_EVERY.
    let later = t0 + COME_BACK + secs(1);
    assert!(t.probe_due("wss://bd", later));
    assert!(!t.probe_due("wss://bd", later + PROBE_SOON));
    assert!(t.probe_due("wss://bd", later + PROBE_EVERY));
    // A drop: pinged soon again.
    t.record("wss://bd", later + PROBE_EVERY + secs(1), None);
    assert!(t.probe_due("wss://bd", later + PROBE_EVERY + PROBE_SOON));
    // Ten minutes on, the early samples are gone from the score.
    let far = t0 + WINDOW + secs(100);
    assert_eq!(t.rows(far)[0].samples, 1);
}

/// PLAN-MULTI-RELAY 4: the session's relay stalls (its ping goes unanswered): it moves to the next best at once.
#[test]
fn a_stalled_relay_is_left_at_once_for_the_next_best() {
    let t0 = Instant::now();
    let mut t = three(t0);
    for i in 0..3 {
        ping(&mut t, t0 + secs(i * 15), Some(30), Some(80), Some(200));
    }
    let now = t0 + secs(40);
    let mut c = Chooser::new("wss://bd");
    assert_eq!(c.next(&t, now, false), None);
    // The session's own ping went unanswered.
    assert_eq!(c.next(&t, now, true).as_deref(), Some("wss://sg"));
    // The same when the measuring link saw the drop.
    t.record("wss://bd", now + secs(1), None);
    assert_eq!(
        c.next(&t, now + secs(1), false).as_deref(),
        Some("wss://sg")
    );
    // Its link down too: the same.
    t.set_up("wss://bd", false, now + secs(2));
    assert_eq!(
        c.next(&t, now + secs(2), false).as_deref(),
        Some("wss://sg")
    );
    // The next best stalled as well: the one after it.
    t.record("wss://sg", now + secs(3), None);
    assert_eq!(c.next(&t, now + secs(3), true).as_deref(), Some("wss://de"));
    // Nowhere to go: it stays (and ends as before when its relay session ends).
    t.set_up("wss://de", false, now + secs(4));
    assert_eq!(c.next(&t, now + secs(4), true), None);
}

/// PLAN-MULTI-RELAY 4: the preferred relay comes back for less than COME_BACK and drops again: the session stays.
#[test]
fn a_short_recovery_keeps_the_session_where_it_went() {
    let t0 = Instant::now();
    let mut t = three(t0);
    for i in 0..3 {
        ping(&mut t, t0 + secs(i * 15), Some(30), Some(80), Some(200));
    }
    let mut c = Chooser::new("wss://bd");
    t.set_up("wss://bd", false, t0 + secs(50));
    let to = c.next(&t, t0 + secs(50), true).unwrap();
    assert_eq!(to, "wss://sg");
    c.moved(&to);
    // Bangladesh is back and answers well for two minutes.
    t.set_up("wss://bd", true, t0 + secs(60));
    let mut at = t0 + secs(60);
    while at < t0 + secs(180) {
        ping(&mut t, at, Some(30), Some(80), Some(200));
        assert_eq!(c.next(&t, at, false), None, "moved back too early");
        at += PROBE_SOON;
    }
    // Then it drops a ping: the wait starts over.
    ping(&mut t, at, None, Some(80), Some(200));
    assert_eq!(c.next(&t, at, false), None);
    at += PROBE_SOON;
    for _ in 0..8 {
        ping(&mut t, at, Some(30), Some(80), Some(200));
        assert_eq!(
            c.next(&t, at, false),
            None,
            "the drop did not restart the wait"
        );
        at += PROBE_SOON;
    }
    assert_eq!(c.current(), "wss://sg");
}

/// PLAN-MULTI-RELAY 4: the preferred relay stays good for COME_BACK in a row: the session goes back to it.
#[test]
fn a_steady_recovery_brings_the_session_back() {
    let t0 = Instant::now();
    let mut t = three(t0);
    for i in 0..3 {
        ping(&mut t, t0 + secs(i * 15), Some(30), Some(80), Some(200));
    }
    let mut c = Chooser::new("wss://bd");
    t.record("wss://bd", t0 + secs(50), None);
    let to = c.next(&t, t0 + secs(50), true).unwrap();
    c.moved(&to);
    assert_eq!(c.current(), "wss://sg");
    let back_at = t0 + secs(60);
    let mut at = back_at;
    let moved = loop {
        ping(&mut t, at, Some(30), Some(80), Some(200));
        if let Some(to) = c.next(&t, at, false) {
            break (to, at);
        }
        assert!(at < back_at + COME_BACK + PROBE_SOON * 2, "never came back");
        at += PROBE_SOON;
    };
    assert_eq!(moved.0, "wss://bd");
    // Not before it was good for COME_BACK (its first good ping after the drop opened the wait).
    assert!(moved.1 >= back_at + COME_BACK);
    c.moved(&moved.0);
    assert_eq!(c.next(&t, at + secs(1), false), None);
}

/// PLAN-MULTI-RELAY 4: a relay that turns clearly slow for SLOW_FOR is left for the best one; a short slow spell is not.
#[test]
fn a_clearly_slow_relay_is_left_after_a_sustained_spell_only() {
    let t0 = Instant::now();
    let mut t = three(t0);
    // Germany is where the session is (the nearest guess for this device), fine at first.
    let mut c = Chooser::new("wss://de");
    let mut at = t0;
    for _ in 0..3 {
        ping(&mut t, at, Some(60), Some(80), Some(40));
        at += PROBE_SOON;
    }
    assert_eq!(c.next(&t, at, false), None);
    // It turns slow (900 ms) for a short spell: its median follows after a few pings, then it recovers.
    for _ in 0..3 {
        ping(&mut t, at, Some(60), Some(80), Some(900));
        assert_eq!(c.next(&t, at, false), None);
        at += PROBE_SOON;
    }
    for _ in 0..6 {
        ping(&mut t, at, Some(60), Some(80), Some(40));
        at += PROBE_SOON;
    }
    assert_eq!(c.next(&t, at, false), None);
    // Slow for good: it leaves once the spell lasted SLOW_FOR.
    let mut moved = None;
    for _ in 0..30 {
        ping(&mut t, at, Some(60), Some(80), Some(900));
        if let Some(to) = c.next(&t, at, false) {
            moved = Some(to);
            break;
        }
        at += PROBE_SOON;
    }
    assert_eq!(moved.as_deref(), Some("wss://bd"));
}

fn peer_row(address: &str, up: bool, score: Option<u64>) -> Row {
    Row {
        address: address.into(),
        up,
        score_ms: score,
        ..Default::default()
    }
}

/// PLAN-MULTI-RELAY 5: both sides' measurements pick the relay: here Singapore is the best for this device alone, but
/// the other device is far from it, so Germany (good for both) comes first; a relay the other device is not on comes
/// after every usable one, and a stall moves there only when nothing else is left. No table: this device's alone.
#[test]
fn both_sides_tables_are_combined_and_a_relay_the_other_device_is_not_on_comes_last() {
    let t0 = Instant::now();
    let mut t = three(t0);
    for i in 0..4 {
        ping(&mut t, t0 + secs(i), Some(60), Some(20), Some(90));
    }
    let now = t0 + secs(4);
    let mut c = Chooser::new("wss://sg");
    assert_eq!(c.order(&t, now), t.order(now), "no table: the same order");
    assert_eq!(c.order(&t, now)[0], "wss://sg");

    // The other device: Germany 30 ms, Singapore 400 ms, not on Bangladesh.
    c.set_peer(vec![
        peer_row("wss://de/", true, Some(30)),
        peer_row("wss://sg", true, Some(400)),
        peer_row("wss://bd", false, Some(10)),
    ]);
    assert_eq!(c.score_both(&t, "wss://de", now), Some(ms(120)));
    assert_eq!(c.score_both(&t, "wss://sg", now), Some(ms(420)));
    assert!(!c.peer_there("wss://bd"));
    assert_eq!(c.order(&t, now), ["wss://de", "wss://sg", "wss://bd"]);
    // Singapore is clearly slow for the pair (420 > 2 x 120 + 150): left after the sustained spell for Germany.
    assert_eq!(c.next(&t, now, false), None);
    assert_eq!(
        c.next(&t, now + SLOW_FOR, false),
        Some("wss://de".to_string())
    );

    // A relay the other device has no score for counts as its worst known one.
    let mut d = Chooser::new("wss://de");
    d.set_peer(vec![
        peer_row("wss://de", true, Some(30)),
        peer_row("wss://sg", true, None),
    ]);
    assert_eq!(d.score_both(&t, "wss://sg", now), Some(ms(50)));

    // On Germany, which stalls: Singapore (the other device is there) before Bangladesh (it is not).
    let mut e = Chooser::new("wss://de");
    e.set_peer(vec![
        peer_row("wss://de", true, Some(30)),
        peer_row("wss://sg", true, Some(400)),
    ]);
    assert_eq!(e.next(&t, now, true), Some("wss://sg".to_string()));
    // Singapore down too: Bangladesh is all that is left, so it is tried (the other device's table may be behind).
    t.set_up("wss://sg", false, now);
    assert_eq!(e.next(&t, now, true), Some("wss://bd".to_string()));
}

/// PLAN-MULTI-RELAY 6 (seen live): two relays about as good swap first place as their round trips wobble; the session
/// stays where it is instead of moving with them, however long both stay good.
#[test]
fn relays_about_as_good_do_not_make_the_session_flap() {
    let t0 = Instant::now();
    let mut t = three(t0);
    let mut c = Chooser::new("wss://sg");
    let mut at = t0;
    for i in 0..60u64 {
        // Singapore and Germany a few ms apart, first one and then the other.
        let (sg, de) = if i % 8 < 4 { (76, 74) } else { (74, 76) };
        ping(&mut t, at, Some(400), Some(sg), Some(de));
        assert_eq!(c.next(&t, at, false), None, "moved at ping {i}");
        at += PROBE_SOON;
    }
    assert_eq!(c.current(), "wss://sg");
}
