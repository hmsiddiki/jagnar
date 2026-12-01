//! O2-B: OpenRouter's own sign-in hands Jagnar a key (OAuth PKCE), so nobody makes, copies or pastes one. The shown
//! machine begins (keeps the verifier) and finishes (trades the code for the key and keeps it in its credential
//! store); the window between only opens the page in this computer's browser and catches the answer on the same
//! loopback address as the Jagnar sign-in.

use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const AUTH: &str = "https://openrouter.ai/auth";
const EXCHANGE: &str = "https://openrouter.ai/api/v1/auth/keys";
/// OpenRouter's code lasts 10 minutes.
const CODE_LIFE: Duration = Duration::from_secs(600);

struct Pending {
    state: String,
    verifier: String,
    at: Instant,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// The exchange address (`JAGNAR_OPENROUTER_EXCHANGE` in tests: a local stand-in).
fn exchange_url() -> String {
    std::env::var("JAGNAR_OPENROUTER_EXCHANGE").unwrap_or_else(|_| EXCHANGE.into())
}

/// Begins: the page to open and the state its answer must carry.
pub fn begin() -> Result<Value, String> {
    let verifier = crate::account::random(64)?;
    let state = crate::account::random(24)?;
    let url = format!(
        "{AUTH}?callback_url={}&code_challenge={}&code_challenge_method=S256&state={}&key_label={}",
        crate::account::enc(crate::account::REDIRECT),
        crate::account::enc(&crate::account::challenge(&verifier)),
        crate::account::enc(&state),
        crate::account::enc("Jagnar"),
    );
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(Pending {
        state: state.clone(),
        verifier,
        at: Instant::now(),
    });
    Ok(json!({"url": url, "state": state}))
}

/// Finishes: the code from the answer becomes a key, kept as OpenRouter's key on this machine.
pub fn finish(state: &str, code: &str) -> Result<(), String> {
    let p = PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .filter(|p| p.state == state)
        .ok_or("This OpenRouter sign-in was not begun here; start it again.")?;
    if p.at.elapsed() > CODE_LIFE {
        return Err("The OpenRouter sign-in took longer than 10 minutes; start it again.".into());
    }
    let key = trade(code, &p.verifier)?;
    crate::model_keys::set("openrouter", &key)
}

fn trade(code: &str, verifier: &str) -> Result<String, String> {
    let body = json!({"code": code, "code_verifier": verifier, "code_challenge_method": "S256"});
    let mut res = crate::account::agent()
        .post(&exchange_url())
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| format!("OpenRouter could not be reached: {e}"))?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    match v["key"].as_str().filter(|k| !k.trim().is_empty()) {
        Some(k) if (200..300).contains(&status) => Ok(k.trim().to_string()),
        _ => Err(format!(
            "OpenRouter did not give a key ({status}{}).",
            v["error"]["message"]
                .as_str()
                .or(v["message"].as_str())
                .map(|m| format!(": {m}"))
                .unwrap_or_default()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    /// A stand-in for OpenRouter's exchange: checks the verifier against the challenge and answers a key once.
    fn stand_in(challenge: String) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let v: Value = serde_json::from_slice(&body).unwrap();
            let ok = v["code"] == "c1"
                && crate::account::challenge(v["code_verifier"].as_str().unwrap()) == challenge;
            let answer = if ok {
                json!({"key": "sk-or-test"})
            } else {
                json!({"error": {"message": "Invalid code or code_verifier"}})
            };
            let text = answer.to_string();
            let _ = write!(
                s,
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                if ok { "200 OK" } else { "403 Forbidden" },
                text.len()
            );
        });
        format!("http://127.0.0.1:{port}/api/v1/auth/keys")
    }

    #[test]
    fn the_answer_is_traded_for_a_key_with_the_verifier_kept_here() {
        let b = begin().unwrap();
        let url = b["url"].as_str().unwrap();
        assert!(url.starts_with(
            "https://openrouter.ai/auth?callback_url=http%3A%2F%2F127.0.0.1%3A47213%2Fcallback"
        ));
        assert!(url.contains("code_challenge_method=S256"));
        let challenge = url
            .split("code_challenge=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_string();
        let verifier = PENDING
            .lock()
            .unwrap()
            .as_ref()
            .map(|p| p.verifier.clone())
            .unwrap();
        assert_eq!(crate::account::challenge(&verifier), challenge);
        // The right code with the verifier kept here: a key.
        let exchange = stand_in(challenge.clone());
        assert_eq!(
            trade_at(&exchange, "c1", &verifier),
            Ok("sk-or-test".to_string())
        );
        // Another code: OpenRouter's refusal, said.
        let exchange = stand_in(challenge);
        let e = trade_at(&exchange, "c2", &verifier).unwrap_err();
        assert!(e.contains("403") && e.contains("Invalid code"), "{e}");
        // A wrong state is refused before anything is sent.
        assert!(finish("not-it", "c1").is_err());
    }

    fn trade_at(url: &str, code: &str, verifier: &str) -> Result<String, String> {
        // SAFETY of the environment: only this test reads the variable, set and removed here.
        unsafe { std::env::set_var("JAGNAR_OPENROUTER_EXCHANGE", url) };
        let r = trade(code, verifier);
        unsafe { std::env::remove_var("JAGNAR_OPENROUTER_EXCHANGE") };
        r
    }
}
