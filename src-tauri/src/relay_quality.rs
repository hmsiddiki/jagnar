//! PLAN-MULTI-RELAY 4: how good each linked relay is, and which one a session should be on.
//!
//! Each relay a device keeps its account side open on is pinged now and then (every PROBE_EVERY, every PROBE_SOON
//! while it is new or after a failure); a ping not answered within PROBE_LIMIT counts as dropped. The last WINDOW of
//! samples gives each relay a score: the median round trip plus a penalty for the dropped share. The relays are then
//! ordered by score once they have a few samples (scores closer than CLOSE count as equal and keep the time-zone
//! order of relay_pick.rs), so the measurement beats the guess when the two clearly disagree.
//!
//! A session (`Chooser`) moves away at once when its relay stalls (a ping not answered, or its link down), after
//! SLOW_FOR when its relay is clearly slower than the best, and back to the preferred relay only once that one has
//! been good for COME_BACK in a row, so a shaky link does not make it flap. Everything here takes the time as an
//! argument (the tests run a fake clock); relay_client.rs and relay_links.rs do the pinging and the moving.

use crate::relay_list::{RelayEntry, same_key};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How often a settled relay is pinged.
pub const PROBE_EVERY: Duration = Duration::from_secs(120);
/// How often a relay is pinged while it is new, after a failure, and until it has been good for COME_BACK.
pub const PROBE_SOON: Duration = Duration::from_secs(15);
/// A ping not answered in this time counts as dropped (and the relay as stalled).
pub const PROBE_LIMIT: Duration = Duration::from_secs(5);
/// How often an open session pings its own relay.
pub const SESSION_PROBE: Duration = Duration::from_secs(10);
/// The samples a score is made of.
pub const WINDOW: Duration = Duration::from_secs(600);
/// Samples a relay needs before its score counts (until then the time-zone order holds).
pub const MIN_SAMPLES: usize = 3;
/// Added to the score for the share of pings dropped (all dropped: the whole of it).
pub const DROP_PENALTY: Duration = Duration::from_millis(2000);
/// Scores closer than this count as equal (the nearer relay stays first).
pub const CLOSE: Duration = Duration::from_millis(25);
/// Clearly slow: over twice the best's score and this much more.
pub const SLOW_EXTRA: Duration = Duration::from_millis(150);
/// How long a relay must stay clearly slow before a session leaves it.
pub const SLOW_FOR: Duration = Duration::from_secs(60);
/// How long the preferred relay must have been good in a row before a session comes back to it.
pub const COME_BACK: Duration = Duration::from_secs(180);
/// The round trip counted for a relay that answered none of its pings.
const NO_ANSWER: Duration = Duration::from_millis(5000);

/// One ping: when, and its round trip (None: dropped).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub at: Instant,
    pub rtt: Option<Duration>,
}

/// The median of the answered round trips (None when nothing was answered).
pub fn median(samples: &[Sample]) -> Option<Duration> {
    let mut answered: Vec<Duration> = samples.iter().filter_map(|s| s.rtt).collect();
    if answered.is_empty() {
        return None;
    }
    answered.sort();
    let n = answered.len();
    Some(if n % 2 == 1 {
        answered[n / 2]
    } else {
        (answered[n / 2 - 1] + answered[n / 2]) / 2
    })
}

/// A relay's score from its samples (lower is better): the median round trip plus DROP_PENALTY times the share
/// dropped. None below MIN_SAMPLES.
pub fn score(samples: &[Sample]) -> Option<Duration> {
    if samples.len() < MIN_SAMPLES {
        return None;
    }
    let drops = samples.iter().filter(|s| s.rtt.is_none()).count() as u32;
    let base = median(samples).unwrap_or(NO_ANSWER);
    Some(base + DROP_PENALTY * drops / samples.len() as u32)
}

/// Whether a relay scoring `current` is clearly slower than the best one (`best`): over twice and SLOW_EXTRA more.
pub fn clearly_slow(current: Duration, best: Duration) -> bool {
    current > best * 2 && current > best + SLOW_EXTRA
}

/// What is known about one relay.
#[derive(Clone, Debug)]
struct Measured {
    entry: RelayEntry,
    key: String,
    samples: VecDeque<Sample>,
    up: bool,
    /// Since when it has been up with every ping answered (None: down, or its last ping dropped).
    good_since: Option<Instant>,
    probed: Option<Instant>,
}

/// One relay's line in the measured table (step 5 and the status show it). PLAN-MULTI-RELAY 5: the other device of a
/// session tells its own table inside the session (`RELAYS`), so it is read back too (fields it lacks stay empty).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Row {
    pub address: String,
    pub name: String,
    pub country: String,
    pub place: String,
    pub up: bool,
    /// The median round trip over the window, in milliseconds.
    pub rtt_ms: Option<u64>,
    pub score_ms: Option<u64>,
    pub drops: u32,
    pub samples: usize,
    /// How long it has been good in a row, in seconds (0 when it is not).
    pub good_secs: u64,
}

/// The measured relays of one device, in the time-zone order they were given.
#[derive(Clone, Debug, Default)]
pub struct Table {
    relays: Vec<Measured>,
}

impl Table {
    /// The relays to measure, nearest first; what was measured about the ones still there is kept.
    pub fn set_relays(&mut self, entries: &[RelayEntry]) {
        let old = std::mem::take(&mut self.relays);
        for e in entries {
            let key = same_key(&e.address);
            let kept = old.iter().find(|m| m.key == key).cloned();
            self.relays.push(match kept {
                Some(mut m) => {
                    m.entry = e.clone();
                    m
                }
                None => Measured {
                    entry: e.clone(),
                    key,
                    samples: VecDeque::new(),
                    up: false,
                    good_since: None,
                    probed: None,
                },
            });
        }
    }

    fn get(&self, address: &str) -> Option<&Measured> {
        let key = same_key(address);
        self.relays.iter().find(|m| m.key == key)
    }

    fn get_mut(&mut self, address: &str) -> Option<&mut Measured> {
        let key = same_key(address);
        self.relays.iter_mut().find(|m| m.key == key)
    }

    /// A ping on `address`: its round trip, or None when it was dropped.
    pub fn record(&mut self, address: &str, now: Instant, rtt: Option<Duration>) {
        let Some(m) = self.get_mut(address) else {
            return;
        };
        m.samples.push_back(Sample { at: now, rtt });
        while m
            .samples
            .front()
            .is_some_and(|s| now.saturating_duration_since(s.at) > WINDOW)
        {
            m.samples.pop_front();
        }
        match rtt {
            Some(_) if m.up => {
                m.good_since.get_or_insert(now);
            }
            Some(_) => {}
            None => m.good_since = None,
        }
    }

    /// The link to `address` came up or went down.
    pub fn set_up(&mut self, address: &str, up: bool, now: Instant) {
        let Some(m) = self.get_mut(address) else {
            return;
        };
        if up && !m.up {
            m.good_since = Some(now);
        }
        if !up {
            m.good_since = None;
        }
        m.up = up;
    }

    /// Whether a ping on `address` is due (and notes it as sent when it is).
    pub fn probe_due(&mut self, address: &str, now: Instant) -> bool {
        let soon = self.settling(address, now);
        let Some(m) = self.get_mut(address) else {
            return false;
        };
        let every = if soon { PROBE_SOON } else { PROBE_EVERY };
        let due = m
            .probed
            .is_none_or(|p| now.saturating_duration_since(p) >= every);
        if due {
            m.probed = Some(now);
        }
        due
    }

    /// New, just failed, or not good for COME_BACK yet: pinged more often.
    fn settling(&self, address: &str, now: Instant) -> bool {
        self.get(address).is_none_or(|m| {
            m.samples.len() < MIN_SAMPLES || self.good_for(address, now) < COME_BACK
        })
    }

    fn window(m: &Measured, now: Instant) -> Vec<Sample> {
        m.samples
            .iter()
            .filter(|s| now.saturating_duration_since(s.at) <= WINDOW)
            .copied()
            .collect()
    }

    /// The relay's score now (None: unknown, or too few samples). A relay good for COME_BACK in a row is forgiven
    /// the pings it dropped before (its score is its round trip alone again).
    pub fn score_of(&self, address: &str, now: Instant) -> Option<Duration> {
        let m = self.get(address)?;
        let samples = Self::window(m, now);
        if self.good_for(address, now) >= COME_BACK {
            let answered: Vec<Sample> = samples.into_iter().filter(|s| s.rtt.is_some()).collect();
            return score(&answered);
        }
        score(&samples)
    }

    /// How long `address` has been up with every ping answered.
    pub fn good_for(&self, address: &str, now: Instant) -> Duration {
        self.get(address)
            .and_then(|m| m.good_since.filter(|_| m.up))
            .map(|since| now.saturating_duration_since(since))
            .unwrap_or_default()
    }

    /// Down, unknown, or its last ping dropped.
    pub fn stalled(&self, address: &str, now: Instant) -> bool {
        self.get(address)
            .is_none_or(|m| !m.up || Self::window(m, now).last().is_some_and(|s| s.rtt.is_none()))
    }

    /// The relays best first: the ones up and not stalled, those with a score by it (scores closer than CLOSE count
    /// as equal and keep the time-zone order), then those with too few samples in the time-zone order; the stalled
    /// and down ones last, in the time-zone order.
    pub fn order(&self, now: Instant) -> Vec<String> {
        let mut good: Vec<(usize, u128, usize)> = Vec::new();
        let mut rest = Vec::new();
        for (i, m) in self.relays.iter().enumerate() {
            if self.stalled(&m.entry.address, now) {
                rest.push(i);
                continue;
            }
            match self.score_of(&m.entry.address, now) {
                Some(s) => good.push((0, s.as_millis() / CLOSE.as_millis(), i)),
                None => good.push((1, 0, i)),
            }
        }
        good.sort();
        good.into_iter()
            .map(|(_, _, i)| i)
            .chain(rest)
            .map(|i| self.relays[i].entry.address.clone())
            .collect()
    }

    /// The relay a session should be on: the best one up (None when none is).
    pub fn preferred(&self, now: Instant) -> Option<String> {
        self.order(now)
            .into_iter()
            .next()
            .filter(|a| !self.stalled(a, now))
    }

    /// PLAN-MULTI-RELAY 7: what was measured about `address` is forgotten (a phone tries a relay that failed for its
    /// session again a while later, as a computer's link to it would be tried again).
    pub fn forget(&mut self, address: &str) {
        if let Some(m) = self.get_mut(address) {
            m.samples.clear();
            m.good_since = None;
        }
    }

    /// The relay's list entry (its name and region), when measured here.
    pub fn entry(&self, address: &str) -> Option<RelayEntry> {
        self.get(address).map(|m| m.entry.clone())
    }

    /// The measured table, in the time-zone order.
    pub fn rows(&self, now: Instant) -> Vec<Row> {
        self.relays
            .iter()
            .map(|m| {
                let samples = Self::window(m, now);
                Row {
                    address: m.entry.address.clone(),
                    name: m.entry.name.clone(),
                    country: m.entry.region.country.clone(),
                    place: m.entry.region.place.clone(),
                    up: m.up,
                    rtt_ms: median(&samples).map(|d| d.as_millis() as u64),
                    score_ms: self
                        .score_of(&m.entry.address, now)
                        .map(|d| d.as_millis() as u64),
                    drops: samples.iter().filter(|s| s.rtt.is_none()).count() as u32,
                    samples: samples.len(),
                    good_secs: self.good_for(&m.entry.address, now).as_secs(),
                }
            })
            .collect()
    }
}

/// Which relay one session is on, and where it should go.
#[derive(Clone, Debug)]
pub struct Chooser {
    current: String,
    /// Since when its relay has been clearly slower than the best.
    slow_since: Option<Instant>,
    /// PLAN-MULTI-RELAY 5: the other device's measured table (empty: not known, not told yet, or an older device).
    peer: Vec<Row>,
}

impl Chooser {
    pub fn new(current: &str) -> Self {
        Self {
            current: current.to_string(),
            slow_since: None,
            peer: Vec::new(),
        }
    }

    /// PLAN-MULTI-RELAY 5: what the other device measured about its relays (empty: nothing known).
    pub fn set_peer(&mut self, rows: Vec<Row>) {
        self.peer = rows;
    }

    fn peer_row(&self, address: &str) -> Option<&Row> {
        let key = same_key(address);
        self.peer.iter().find(|r| same_key(&r.address) == key)
    }

    /// Whether the other device is on `address`, as its table tells (no table: taken as there).
    pub fn peer_there(&self, address: &str) -> bool {
        self.peer.is_empty() || self.peer_row(address).is_some_and(|r| r.up)
    }

    /// Both sides' score for `address`: this device's own plus the other device's there (the lines go app to relay
    /// to the other device, so both halves count). A relay the other device has no score for yet counts as its worst
    /// known one; no table at all adds nothing. None until this device has a score of its own.
    pub fn score_both(&self, t: &Table, address: &str, now: Instant) -> Option<Duration> {
        let own = t.score_of(address, now)?;
        let worst = self.peer.iter().filter_map(|r| r.score_ms).max();
        let theirs = self
            .peer_row(address)
            .and_then(|r| r.score_ms)
            .or(worst)
            .map(Duration::from_millis)
            .unwrap_or_default();
        Some(own + theirs)
    }

    /// The relays best first for this session: as `Table::order`, by both sides' score; a relay the other device is
    /// not on comes after the usable ones (before the stalled and down ones, in case its table is behind).
    pub fn order(&self, t: &Table, now: Instant) -> Vec<String> {
        let mut keyed: Vec<(u8, u128, usize, String)> = t
            .order(now)
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let (rank, bucket) = if t.stalled(&a, now) {
                    (3, 0)
                } else if !self.peer_there(&a) {
                    (2, 0)
                } else {
                    match self.score_both(t, &a, now) {
                        Some(s) => (0, s.as_millis() / CLOSE.as_millis()),
                        None => (1, 0),
                    }
                };
                (rank, bucket, i, a)
            })
            .collect();
        keyed.sort();
        keyed.into_iter().map(|(_, _, _, a)| a).collect()
    }

    /// The relay the session is on.
    pub fn current(&self) -> &str {
        &self.current
    }

    /// Where the session should move now (None: it stays). `stalled`: the session itself found its relay stalled
    /// (its own ping went unanswered, or its relay session ended).
    /// PLAN-MULTI-RELAY 5: both sides' measurements count (`set_peer`), and a relay the other device is not on is
    /// taken only when nothing else is left.
    pub fn next(&mut self, t: &Table, now: Instant, stalled: bool) -> Option<String> {
        let cur = same_key(&self.current);
        let order = self.order(t, now);
        let usable = |a: &&String| same_key(a) != cur && !t.stalled(a, now);
        if stalled || t.stalled(&self.current, now) {
            return order.iter().find(usable).cloned();
        }
        let Some(best) = order
            .into_iter()
            .next()
            .filter(|b| same_key(b) != cur && !t.stalled(b, now) && self.peer_there(b))
        else {
            self.slow_since = None;
            return None;
        };
        if let (Some(c), Some(b)) = (
            self.score_both(t, &self.current, now),
            self.score_both(t, &best, now),
        ) && clearly_slow(c, b)
        {
            let since = *self.slow_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= SLOW_FOR {
                return Some(best);
            }
        } else {
            self.slow_since = None;
        }
        // PLAN-MULTI-RELAY 6: coming back needs the best to be better by more than CLOSE: two relays about as good
        // swap first place now and then, and the session must not swap with them (seen live, once a minute).
        let better = match (
            self.score_both(t, &self.current, now),
            self.score_both(t, &best, now),
        ) {
            (Some(c), Some(b)) => b + CLOSE < c,
            _ => true,
        };
        (better && t.good_for(&best, now) >= COME_BACK).then_some(best)
    }

    /// The session moved to `to`.
    pub fn moved(&mut self, to: &str) {
        self.current = to.to_string();
        self.slow_since = None;
    }
}

#[cfg(all(test, not(phone_core)))]
#[path = "relay_quality_tests.rs"]
mod tests;
