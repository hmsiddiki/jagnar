//! PLAN-MULTI-RELAY 3: which relays a device links to, before anything was measured: the relays whose region is
//! nearest this computer's time zone first (Asia/Dhaka: Bangladesh, Europe/Berlin: Germany). The zone is a rough
//! place on the map (its city, or its continent for a zone not in the table) and each relay's country another; an
//! unknown zone keeps the list's order, a relay of an unknown country goes after the known ones. Step 4's measured
//! quality comes on top of this order.

use crate::relay_client::DEFAULT_RELAY;
use crate::relay_list::{RelayEntry, same_key};

/// How many relays besides the default a computer keeps its account side open on.
pub const COMPUTER_RELAYS: usize = 3;
/// The same for a phone (its best one beside the default).
pub const PHONE_RELAYS: usize = 1;

/// Time zones by their city (latitude, longitude).
const ZONES: &[(&str, f64, f64)] = &[
    ("Asia/Dhaka", 23.7, 90.4),
    ("Asia/Singapore", 1.35, 103.8),
    ("Asia/Kolkata", 22.6, 88.4),
    ("Asia/Calcutta", 22.6, 88.4),
    ("Asia/Karachi", 24.9, 67.0),
    ("Asia/Kathmandu", 27.7, 85.3),
    ("Asia/Colombo", 6.9, 79.9),
    ("Asia/Kuala_Lumpur", 3.1, 101.7),
    ("Asia/Jakarta", -6.2, 106.8),
    ("Asia/Bangkok", 13.7, 100.5),
    ("Asia/Ho_Chi_Minh", 10.8, 106.7),
    ("Asia/Manila", 14.6, 121.0),
    ("Asia/Shanghai", 31.2, 121.5),
    ("Asia/Hong_Kong", 22.3, 114.2),
    ("Asia/Taipei", 25.0, 121.5),
    ("Asia/Tokyo", 35.7, 139.7),
    ("Asia/Seoul", 37.6, 127.0),
    ("Asia/Dubai", 25.2, 55.3),
    ("Asia/Riyadh", 24.7, 46.7),
    ("Asia/Qatar", 25.3, 51.5),
    ("Asia/Tehran", 35.7, 51.4),
    ("Asia/Jerusalem", 31.8, 35.2),
    ("Asia/Yangon", 16.8, 96.2),
    ("Europe/Berlin", 52.5, 13.4),
    ("Europe/London", 51.5, -0.1),
    ("Europe/Paris", 48.9, 2.35),
    ("Europe/Amsterdam", 52.4, 4.9),
    ("Europe/Brussels", 50.85, 4.35),
    ("Europe/Zurich", 47.4, 8.5),
    ("Europe/Vienna", 48.2, 16.4),
    ("Europe/Rome", 41.9, 12.5),
    ("Europe/Madrid", 40.4, -3.7),
    ("Europe/Lisbon", 38.7, -9.1),
    ("Europe/Dublin", 53.35, -6.3),
    ("Europe/Stockholm", 59.3, 18.1),
    ("Europe/Oslo", 59.9, 10.75),
    ("Europe/Copenhagen", 55.7, 12.6),
    ("Europe/Helsinki", 60.2, 24.9),
    ("Europe/Warsaw", 52.2, 21.0),
    ("Europe/Prague", 50.1, 14.4),
    ("Europe/Budapest", 47.5, 19.0),
    ("Europe/Bucharest", 44.4, 26.1),
    ("Europe/Athens", 37.98, 23.7),
    ("Europe/Istanbul", 41.0, 29.0),
    ("Europe/Kyiv", 50.45, 30.5),
    ("Europe/Kiev", 50.45, 30.5),
    ("Europe/Moscow", 55.75, 37.6),
    ("America/New_York", 40.7, -74.0),
    ("America/Chicago", 41.9, -87.6),
    ("America/Denver", 39.7, -105.0),
    ("America/Los_Angeles", 34.05, -118.25),
    ("America/Toronto", 43.65, -79.4),
    ("America/Vancouver", 49.3, -123.1),
    ("America/Mexico_City", 19.4, -99.1),
    ("America/Sao_Paulo", -23.55, -46.6),
    ("America/Buenos_Aires", -34.6, -58.4),
    ("America/Argentina/Buenos_Aires", -34.6, -58.4),
    ("America/Bogota", 4.7, -74.1),
    ("America/Santiago", -33.45, -70.65),
    ("Africa/Cairo", 30.0, 31.2),
    ("Africa/Lagos", 6.5, 3.4),
    ("Africa/Johannesburg", -26.2, 28.0),
    ("Africa/Nairobi", -1.3, 36.8),
    ("Australia/Sydney", -33.9, 151.2),
    ("Australia/Melbourne", -37.8, 145.0),
    ("Australia/Perth", -31.95, 115.9),
    ("Pacific/Auckland", -36.85, 174.8),
];

/// A zone not in the table, by its first part.
const AREAS: &[(&str, f64, f64)] = &[
    ("Europe", 50.0, 10.0),
    ("Asia", 30.0, 90.0),
    ("America", 35.0, -90.0),
    ("Africa", 5.0, 20.0),
    ("Australia", -27.0, 135.0),
    ("Pacific", -20.0, 175.0),
    ("Atlantic", 40.0, -30.0),
    ("Indian", -10.0, 75.0),
];

/// Relay countries (ISO code) by a rough middle (or main city).
const COUNTRIES: &[(&str, f64, f64)] = &[
    ("SG", 1.35, 103.8),
    ("BD", 23.7, 90.4),
    ("DE", 51.0, 10.0),
    ("IN", 21.0, 78.0),
    ("PK", 30.0, 70.0),
    ("NP", 28.0, 84.0),
    ("LK", 7.8, 80.7),
    ("MM", 21.9, 95.9),
    ("MY", 3.1, 101.7),
    ("ID", -6.2, 106.8),
    ("TH", 13.7, 100.5),
    ("VN", 16.0, 107.0),
    ("PH", 13.0, 122.0),
    ("CN", 35.0, 105.0),
    ("HK", 22.3, 114.2),
    ("TW", 23.7, 121.0),
    ("JP", 36.0, 138.0),
    ("KR", 36.5, 127.8),
    ("AE", 24.0, 54.0),
    ("SA", 24.0, 45.0),
    ("QA", 25.3, 51.2),
    ("IR", 32.0, 53.0),
    ("IL", 31.0, 35.0),
    ("TR", 39.0, 35.0),
    ("GB", 54.0, -2.0),
    ("IE", 53.0, -8.0),
    ("FR", 46.0, 2.0),
    ("NL", 52.1, 5.3),
    ("BE", 50.5, 4.5),
    ("LU", 49.8, 6.1),
    ("CH", 46.8, 8.2),
    ("AT", 47.5, 14.5),
    ("IT", 42.8, 12.8),
    ("ES", 40.0, -4.0),
    ("PT", 39.5, -8.0),
    ("DK", 56.0, 10.0),
    ("SE", 62.0, 15.0),
    ("NO", 61.0, 8.0),
    ("FI", 61.0, 26.0),
    ("PL", 52.0, 19.0),
    ("CZ", 49.8, 15.5),
    ("HU", 47.0, 19.0),
    ("RO", 46.0, 25.0),
    ("GR", 39.0, 22.0),
    ("UA", 49.0, 32.0),
    ("RU", 56.0, 38.0),
    ("US", 39.0, -98.0),
    ("CA", 50.0, -95.0),
    ("MX", 23.0, -102.0),
    ("BR", -14.0, -51.0),
    ("AR", -34.0, -64.0),
    ("CL", -35.0, -71.0),
    ("CO", 4.0, -72.0),
    ("ZA", -30.0, 25.0),
    ("NG", 9.0, 8.0),
    ("EG", 26.8, 30.8),
    ("KE", 0.0, 38.0),
    ("AU", -25.0, 134.0),
    ("NZ", -41.0, 174.0),
];

/// Where a time zone lies, roughly; None for an unknown one (UTC, Etc/…).
pub fn zone_point(zone: &str) -> Option<(f64, f64)> {
    let zone = zone.trim();
    if let Some(&(_, lat, lon)) = ZONES.iter().find(|(z, ..)| *z == zone) {
        return Some((lat, lon));
    }
    let area = zone.split('/').next()?;
    if !zone.contains('/') {
        return None;
    }
    AREAS
        .iter()
        .find(|(a, ..)| *a == area)
        .map(|&(_, lat, lon)| (lat, lon))
}

fn country_point(code: &str) -> Option<(f64, f64)> {
    let code = code.trim().to_ascii_uppercase();
    COUNTRIES
        .iter()
        .find(|(c, ..)| *c == code)
        .map(|&(_, lat, lon)| (lat, lon))
}

/// Great-circle distance in kilometres.
fn km((a_lat, a_lon): (f64, f64), (b_lat, b_lon): (f64, f64)) -> f64 {
    let (p1, p2) = (a_lat.to_radians(), b_lat.to_radians());
    let dp = p2 - p1;
    let dl = (b_lon - a_lon).to_radians();
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * 6371.0 * h.sqrt().min(1.0).asin()
}

/// This computer's IANA time zone (Asia/Dhaka), when it can be told: TZ, then /etc/localtime's link, then
/// /etc/timezone. None on Windows (its zone names are not IANA ones) and when nothing says.
pub fn local_zone() -> Option<String> {
    let from_path = |p: &str| p.split_once("zoneinfo/").map(|(_, z)| z.to_string());
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim().trim_start_matches(':');
        if tz.starts_with('/') {
            if let Some(z) = from_path(tz) {
                return Some(z);
            }
        } else if tz.contains('/') {
            return Some(tz.to_string());
        }
    }
    #[cfg(unix)]
    {
        if let Ok(target) = std::fs::read_link("/etc/localtime")
            && let Some(z) = from_path(&target.to_string_lossy())
        {
            return Some(z);
        }
        if let Ok(t) = std::fs::read_to_string("/etc/timezone") {
            let t = t.trim();
            if t.contains('/') {
                return Some(t.to_string());
            }
        }
    }
    None
}

/// `list` nearest `zone` first (a stable order: equal distances and an unknown zone keep the list's order; relays of
/// an unknown country go last).
pub fn by_nearness(list: &[RelayEntry], zone: Option<&str>) -> Vec<RelayEntry> {
    let mut out = list.to_vec();
    let Some(here) = zone.and_then(zone_point) else {
        return out;
    };
    let far =
        |r: &RelayEntry| country_point(&r.region.country).map_or(f64::INFINITY, |p| km(here, p));
    out.sort_by(|a, b| far(a).total_cmp(&far(b)));
    out
}

/// The relays a device links to, nearest first: `primary` (the relay it was set to, relay.json's) and Jagnar's own
/// relay always, then the nearest others until `others` relays besides the default are kept. `primary` takes its
/// name and region from the list when it is there.
pub fn choose(
    list: &[RelayEntry],
    primary: &str,
    zone: Option<&str>,
    others: usize,
) -> Vec<RelayEntry> {
    // An empty relay.json box is Jagnar's own relay.
    let primary =
        &crate::relay_client::check_relay_url(primary).unwrap_or_else(|_| primary.to_string());
    let (pk, dk) = (same_key(primary), same_key(DEFAULT_RELAY));
    let mut kept: Vec<RelayEntry> = vec![
        list.iter()
            .find(|r| same_key(&r.address) == pk)
            .cloned()
            .unwrap_or_else(|| RelayEntry {
                address: primary.to_string(),
                name: "Your relay".into(),
                region: Default::default(),
                stopped: false,
            }),
    ];
    let besides_default =
        |kept: &[RelayEntry]| kept.iter().filter(|r| same_key(&r.address) != dk).count();
    for r in by_nearness(list, zone) {
        let key = same_key(&r.address);
        if r.stopped || kept.iter().any(|k| same_key(&k.address) == key) {
            continue;
        }
        if key == dk || besides_default(&kept) < others {
            kept.push(r);
        }
    }
    by_nearness(&kept, zone)
}

#[cfg(test)]
#[path = "relay_pick_tests.rs"]
mod tests;
