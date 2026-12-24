//! PLAN-SEARCH 2: the weather at a place, from Open-Meteo (free, no key). The model names the place in its search ask
//! (`weather`); the place becomes a position, then the weather now and for the next days comes back as one result.

use crate::voice_search::Hit;
use serde_json::Value;
use std::time::Duration;

const PLACES: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";

struct Spot {
    name: String,
    latitude: f64,
    longitude: f64,
}

/// The weather at `place` ("Dhaka" or "Dhaka, Bangladesh"); None when no such place is known.
pub fn weather(place: &str) -> Result<Option<Hit>, String> {
    let place = place.trim();
    if place.is_empty() {
        return Ok(None);
    }
    let found = get(
        PLACES,
        &[
            ("name", place),
            ("count", "1"),
            ("language", "en"),
            ("format", "json"),
        ],
    )?;
    let Some(spot) = spot_of(&found) else {
        return Ok(None);
    };
    let v = get(
        FORECAST,
        &[
            ("latitude", &spot.latitude.to_string()),
            ("longitude", &spot.longitude.to_string()),
            ("timezone", "auto"),
            ("forecast_days", "6"),
            (
                "current",
                "temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m",
            ),
            (
                "daily",
                "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset",
            ),
        ],
    )?;
    in_words(&spot.name, &v)
        .map(Some)
        .ok_or_else(|| "The weather answer could not be read.".into())
}

fn get(url: &str, query: &[(&str, &str)]) -> Result<Value, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut r = agent
        .get(url)
        .query_pairs(query.iter().copied())
        .call()
        .map_err(|e| format!("The weather service could not be reached: {e}"))?;
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("The weather service answered {status}."));
    }
    let text = r
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("The weather answer broke off: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("The weather answer could not be read: {e}"))
}

fn spot_of(v: &Value) -> Option<Spot> {
    let r = v["results"].as_array()?.first()?;
    let name = r["name"].as_str()?;
    let country = r["country"].as_str().unwrap_or("");
    Some(Spot {
        name: if country.is_empty() || country == name {
            name.to_string()
        } else {
            format!("{name}, {country}")
        },
        latitude: r["latitude"].as_f64()?,
        longitude: r["longitude"].as_f64()?,
    })
}

/// Open-Meteo's answer in plain words: now, then each day.
fn in_words(place: &str, v: &Value) -> Option<Hit> {
    let now = &v["current"];
    let round = |v: &Value| v.as_f64().map(|n| n.round() as i64);
    let clock = |v: &Value| Some(v.as_str()?.split_once('T')?.1.to_string());
    let mut text = format!(
        "Now ({} there): {}°C, {}",
        clock(&now["time"])?,
        round(&now["temperature_2m"])?,
        sky(now["weather_code"].as_i64()?)
    );
    if let Some(n) = round(&now["apparent_temperature"]) {
        text.push_str(&format!(", feels like {n}°C"));
    }
    if let Some(n) = round(&now["relative_humidity_2m"]) {
        text.push_str(&format!(", humidity {n}%"));
    }
    if let Some(n) = round(&now["wind_speed_10m"]) {
        text.push_str(&format!(", wind {n} km/h"));
    }
    text.push('.');
    let daily = &v["daily"];
    for (i, day) in daily["time"].as_array()?.iter().enumerate() {
        let (Some(low), Some(high), Some(code)) = (
            round(&daily["temperature_2m_min"][i]),
            round(&daily["temperature_2m_max"][i]),
            daily["weather_code"][i].as_i64(),
        ) else {
            continue;
        };
        let date: jiff::civil::Date = day.as_str()?.parse().ok()?;
        let name = match i {
            0 => format!("Today ({})", date.strftime("%a %-d %b")),
            _ => date.strftime("%a %-d %b").to_string(),
        };
        text.push_str(&format!(" {name}: {low} to {high}°C, {}", sky(code)));
        if let Some(n) = round(&daily["precipitation_probability_max"][i]) {
            text.push_str(&format!(", chance of rain or snow {n}%"));
        }
        if i == 0
            && let (Some(up), Some(down)) =
                (clock(&daily["sunrise"][0]), clock(&daily["sunset"][0]))
        {
            text.push_str(&format!(", sunrise {up}, sunset {down}"));
        }
        text.push('.');
    }
    Some(Hit {
        title: format!("Weather in {place}"),
        url: "https://open-meteo.com/".into(),
        text,
    })
}

/// The WMO weather code in words.
fn sky(code: i64) -> &'static str {
    match code {
        0 => "clear sky",
        1 => "mostly clear",
        2 => "partly cloudy",
        3 => "cloudy",
        45 | 48 => "fog",
        51..=57 => "drizzle",
        61 | 80 => "light rain",
        63 | 81 => "rain",
        65 | 82 => "heavy rain",
        66 | 67 => "freezing rain",
        71 | 85 => "light snow",
        73 | 77 => "snow",
        75 | 86 => "heavy snow",
        95 => "thunderstorm",
        96 | 99 => "thunderstorm with hail",
        _ => "changing weather",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn forecast() -> Value {
        json!({
            "current": {"time": "2026-12-25T03:45", "temperature_2m": 16.2, "apparent_temperature": 16.9,
                "relative_humidity_2m": 87, "weather_code": 3, "wind_speed_10m": 4.2},
            "daily": {"time": ["2026-12-25", "2026-12-26"], "weather_code": [3, 63],
                "temperature_2m_max": [24.7, 24.9], "temperature_2m_min": [15.4, 15.3],
                "precipitation_probability_max": [0, null],
                "sunrise": ["2026-12-25T06:38", "2026-12-26T06:38"],
                "sunset": ["2026-12-25T17:18", "2026-12-26T17:19"]}
        })
    }

    #[test]
    fn the_first_place_found_is_named_with_its_country() {
        let v = json!({"results": [
            {"name": "Dhaka", "latitude": 23.71, "longitude": 90.41, "country": "Bangladesh"},
            {"name": "Dhāka", "latitude": 26.67, "longitude": 85.17, "country": "India"}
        ]});
        let s = spot_of(&v).unwrap();
        assert_eq!(
            (s.name.as_str(), s.latitude, s.longitude),
            ("Dhaka, Bangladesh", 23.71, 90.41)
        );
        let v = json!({"results": [{"name": "Singapore", "latitude": 1.3, "longitude": 103.8, "country": "Singapore"}]});
        assert_eq!(spot_of(&v).unwrap().name, "Singapore");
        assert!(spot_of(&json!({"generationtime_ms": 0.1})).is_none());
    }

    #[test]
    fn the_answer_is_plain_words_for_now_and_each_day() {
        let hit = in_words("Dhaka, Bangladesh", &forecast()).unwrap();
        assert_eq!(hit.title, "Weather in Dhaka, Bangladesh");
        assert_eq!(
            hit.text,
            "Now (03:45 there): 16°C, cloudy, feels like 17°C, humidity 87%, wind 4 km/h. \
             Today (Fri 25 Dec): 15 to 25°C, cloudy, chance of rain or snow 0%, sunrise 06:38, sunset 17:18. \
             Sat 26 Dec: 15 to 25°C, rain."
        );
        assert!(in_words("x", &json!({"error": true})).is_none());
    }

    /// By hand: `cargo test --lib live_weather -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks the real service"]
    fn live_weather() {
        println!("{:?}", weather("Dhaka, Bangladesh").unwrap().unwrap());
        assert_eq!(weather("Qzxvbnmtown").unwrap(), None);
    }
}
