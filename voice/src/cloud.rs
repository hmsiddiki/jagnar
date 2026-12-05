//! Hearing online, with the user's own key (Settings, Voice, Listener): Groq (Whisper large-v3-turbo; free limits) or
//! Deepgram (Nova-3; a free credit). Only what is said after the wake word (or into the chat's microphone) is sent;
//! waiting for the name stays on this computer. The keys come from Jagnar over stdin ("keys" command), never on the
//! command line or in a file. A failure is reported, not hidden: Jagnar says why and how to switch.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

static KEYS: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

/// The keys Jagnar gave (an empty one: that provider is not set up).
pub fn set_keys(deepgram: &str, groq: &str) {
    *KEYS.lock().unwrap_or_else(|e| e.into_inner()) =
        (deepgram.trim().to_string(), groq.trim().to_string());
}

/// The key for a listener setting, None when it is a local listener or has no key.
pub fn key_for(listener: &str) -> Option<String> {
    let k = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    let key = match listener {
        "deepgram" => &k.0,
        "groq" => &k.1,
        _ => return None,
    };
    (!key.is_empty()).then(|| key.clone())
}

/// 16 kHz mono samples as a WAV file in memory.
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// What was said in `samples`, heard by `listener` ("deepgram" or "groq") with `key`. `lang`: the listening language
/// ("auto" or a code); `names`: the wake names, given as hints so they are spelt right.
pub fn hear(
    listener: &str,
    key: &str,
    samples: &[f32],
    rate: u32,
    lang: &str,
    names: &[String],
) -> Result<String, String> {
    let body = wav(samples, rate);
    match listener {
        "deepgram" => deepgram(key, body, lang, names),
        "groq" => groq(key, body, lang, names),
        other => Err(format!("unknown online listener {other}")),
    }
}

fn deepgram(key: &str, body: Vec<u8>, lang: &str, names: &[String]) -> Result<String, String> {
    let language = if lang.is_empty() || lang == "auto" {
        "multi"
    } else {
        lang
    };
    let mut url = format!(
        "https://api.deepgram.com/v1/listen?model=nova-3&smart_format=true&language={language}"
    );
    for n in names.iter().filter(|n| !n.trim().is_empty()) {
        url.push_str("&keyterm=");
        url.push_str(&enc(n.trim()));
    }
    let mut r = agent()
        .post(&url)
        .header("Authorization", &format!("Token {key}"))
        .header("Content-Type", "audio/wav")
        .send(&body[..])
        .map_err(|e| format!("Deepgram did not answer: {e}"))?;
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(format!("Deepgram said {status}: {}", short(&text)));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(v["results"]["channels"][0]["alternatives"][0]["transcript"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string())
}

fn groq(key: &str, body: Vec<u8>, lang: &str, names: &[String]) -> Result<String, String> {
    let boundary = "jagnar-voice-7f3a9c1e";
    let mut form: Vec<u8> = Vec::new();
    let mut field = |name: &str, value: &str| {
        form.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    field("model", "whisper-large-v3-turbo");
    field("response_format", "json");
    field("temperature", "0");
    if !lang.is_empty() && lang != "auto" {
        field("language", lang);
    }
    let hint: Vec<&str> = names
        .iter()
        .map(|n| n.trim())
        .filter(|n| !n.is_empty())
        .collect();
    if !hint.is_empty() {
        field("prompt", &hint.join(", "));
    }
    form.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
            .as_bytes(),
    );
    form.extend_from_slice(&body);
    form.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let mut r = agent()
        .post("https://api.groq.com/openai/v1/audio/transcriptions")
        .header("Authorization", &format!("Bearer {key}"))
        .header(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .send(&form[..])
        .map_err(|e| format!("Groq did not answer: {e}"))?;
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(format!("Groq said {status}: {}", short(&text)));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(v["text"].as_str().unwrap_or("").trim().to_string())
}

fn short(t: &str) -> String {
    t.chars().take(200).collect()
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_has_its_header_and_samples() {
        let w = wav(&[0.0, 1.0, -1.0], 16000);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(&w[44..46], &0i16.to_le_bytes());
        assert_eq!(&w[46..48], &32767i16.to_le_bytes());
    }

    #[test]
    fn keys_are_only_given_for_an_online_listener_that_has_one() {
        set_keys("dg", "");
        assert_eq!(key_for("deepgram").as_deref(), Some("dg"));
        assert_eq!(key_for("groq"), None);
        assert_eq!(key_for("simple"), None);
        assert_eq!(enc("Hey Jagnar"), "Hey%20Jagnar");
    }
}
