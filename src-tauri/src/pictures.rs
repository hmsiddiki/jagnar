//! Pictures from a prompt through the user's Cloudflare Workers AI account (PLAN-VOICE-HANDS 12): FLUX.1 schnell by
//! default, about 58 of the 10,000 free neurons a day per 1024x1024 picture (4 tiles at 4.8 and 4 steps at 9.6), so
//! about 170 a day when nothing else uses the allowance. Talking through Cloudflare shares the same allowance.
//! Gemini API pictures need billing (checked 2026-12-21); the free Gemini app in a browser stays the on-screen route.

use base64::Engine;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The picture model used when none is given.
pub const DEFAULT_MODEL: &str = "@cf/black-forest-labs/flux-1-schnell";

/// Steps for FLUX.1 schnell (its most is 8; 4 is its own default and the measured cost above).
const STEPS: u32 = 4;

/// The Workers AI run address for a model, from the saved OpenAI-style address (`.../accounts/<id>/ai/v1`).
pub fn run_url(ai_v1: &str, model: &str) -> Option<String> {
    if !crate::llm::is_cloudflare(ai_v1) {
        return None;
    }
    let root = ai_v1.trim_end_matches('/').trim_end_matches("/v1");
    Some(format!("{root}/run/{model}"))
}

/// A picture for `prompt`: the image's bytes (JPEG from FLUX.1 schnell) and the seconds it took.
pub fn make(ai_v1: &str, key: &str, prompt: &str, model: &str) -> Result<(Vec<u8>, f64), String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("Say what the picture should show.".into());
    }
    let model = if model.trim().is_empty() {
        DEFAULT_MODEL
    } else {
        model.trim()
    };
    let url = run_url(ai_v1, model).ok_or(NOT_SET_UP)?;
    let started = std::time::Instant::now();
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build(),
    );
    let mut res = agent
        .post(&url)
        .header("Authorization", &format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .send(json!({ "prompt": prompt, "steps": STEPS }).to_string())
        .map_err(|e| format!("Cloudflare could not be reached: {e}"))?;
    let status = res.status().as_u16();
    let text = res
        .body_mut()
        .with_config()
        .limit(40 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(failure_words(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("Cloudflare's answer: {e}"))?;
    let image = v["result"]["image"]
        .as_str()
        .ok_or("Cloudflare answered without a picture.")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(image)
        .map_err(|e| format!("Cloudflare's picture: {e}"))?;
    Ok((bytes, started.elapsed().as_secs_f64()))
}

const NOT_SET_UP: &str = "Pictures need a Cloudflare account in Jagnar: add the account ID and a Workers AI token in Settings, Models, Cloudflare Workers AI.";

/// Why a picture failed, in plain words; the day's free allowance used up says when it comes back and that talking
/// shares it.
pub fn failure_words(status: u16, body: &str) -> String {
    let b = body.to_lowercase();
    if status == 429
        || b.contains("daily free allocation")
        || b.contains("neurons")
        || b.contains("\"code\":4006")
    {
        return format!(
            "Today's free Cloudflare allowance (10,000 neurons) is used up; it comes back at 00:00 UTC, {}. Talking through Cloudflare uses the same allowance.",
            {
                let now = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC);
                until_reset(now.hour() as u32, now.minute() as u32)
            }
        );
    }
    if status == 401 || status == 403 {
        return "Cloudflare refused the token: make a new Workers AI token and save it in Settings, Models, Cloudflare Workers AI.".into();
    }
    let said = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["errors"][0]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.chars().take(200).collect());
    format!("Cloudflare could not make the picture ({status}): {said}")
}

/// "in 3 h 20 min" until the next 00:00 UTC.
fn until_reset(hour: u32, minute: u32) -> String {
    let left = 24 * 60 - (hour * 60 + minute);
    match (left / 60, left % 60) {
        (0, m) => format!("in {m} min"),
        (h, 0) => format!("in {h} h"),
        (h, m) => format!("in {h} h {m} min"),
    }
}

/// Saves a picture in the project's `pictures` folder (made when missing) under a name from its prompt and the time.
pub fn save(project: &Path, prompt: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = project.join("pictures");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!(
        "{}-{}.jpg",
        slug(prompt, "picture"),
        jiff::Zoned::now().strftime("%Y%m%d-%H%M%S")
    ));
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// A short file name from the prompt's first words (letters and digits, joined by dashes).
/// A file name from the first words of a text; `or` when it has none.
pub fn slug(prompt: &str, or: &str) -> String {
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(6)
        .map(|w| w.to_lowercase())
        .collect();
    let s = words.join("-");
    if s.is_empty() {
        or.into()
    } else {
        s.chars().take(48).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_address_comes_from_the_saved_account_address() {
        assert_eq!(
            run_url(
                "https://api.cloudflare.com/client/v4/accounts/acc1/ai/v1",
                DEFAULT_MODEL
            )
            .as_deref(),
            Some(
                "https://api.cloudflare.com/client/v4/accounts/acc1/ai/run/@cf/black-forest-labs/flux-1-schnell"
            )
        );
        assert_eq!(
            run_url("https://api.groq.com/openai/v1", DEFAULT_MODEL),
            None
        );
        assert!(
            make("https://api.groq.com/openai/v1", "k", "a cat", "")
                .unwrap_err()
                .contains("Settings, Models, Cloudflare Workers AI")
        );
        assert!(make("x", "k", "  ", "").unwrap_err().contains("Say what"));
    }

    #[test]
    fn allowance_used_up_says_when_it_returns_and_that_talking_shares_it() {
        let used = failure_words(
            429,
            r#"{"errors":[{"message":"AiError: you have used up your daily free allocation of 10,000 neurons","code":4006}]}"#,
        );
        assert!(used.starts_with("Today's free Cloudflare allowance (10,000 neurons) is used up"));
        assert!(used.contains("00:00 UTC"));
        assert!(used.contains("Talking through Cloudflare uses the same allowance."));
        assert!(failure_words(401, "").contains("refused the token"));
        assert_eq!(
            failure_words(400, r#"{"errors":[{"message":"Bad input"}]}"#),
            "Cloudflare could not make the picture (400): Bad input"
        );
    }

    #[test]
    fn time_until_the_daily_reset() {
        assert_eq!(until_reset(20, 40), "in 3 h 20 min");
        assert_eq!(until_reset(23, 15), "in 45 min");
        assert_eq!(until_reset(0, 0), "in 24 h");
    }

    #[test]
    fn saved_in_the_project_pictures_folder_named_from_the_prompt() {
        let dir = std::env::temp_dir().join(format!("jagnar-pictures-{}", std::process::id()));
        let p = save(&dir, "A jaguar, at a laptop!", b"jpg").unwrap();
        assert_eq!(p.parent().unwrap(), dir.join("pictures"));
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name.starts_with("a-jaguar-at-a-laptop-") && name.ends_with(".jpg"),
            "{name}"
        );
        assert_eq!(std::fs::read(&p).unwrap(), b"jpg");
        assert_eq!(slug("!!!", "picture"), "picture");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Live, on request only: JAGNAR_TEST_CF_URL (the ai/v1 address) and JAGNAR_TEST_CF_KEY.
    #[test]
    #[ignore]
    fn live_picture_from_cloudflare() {
        let url = std::env::var("JAGNAR_TEST_CF_URL").unwrap();
        let key = std::env::var("JAGNAR_TEST_CF_KEY").unwrap();
        let (bytes, secs) = make(
            &url,
            &key,
            "a small red robot waving, flat illustration",
            "",
        )
        .unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xD8]), "a JPEG");
        let out = std::env::var("JAGNAR_TEST_CF_OUT")
            .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into());
        let p = save(Path::new(&out), "a small red robot waving", &bytes).unwrap();
        println!("saved {} in {secs:.1} s", p.display());
    }
}
