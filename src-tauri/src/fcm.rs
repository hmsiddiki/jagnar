//! Mobile step 11: the relay wakes paired phones through Firebase Cloud Messaging (HTTP v1). The relay holds the
//! Firebase service-account key (`jagnar-relay --fcm <file>`); masters never see it. A push carries no text from the
//! master: only which computer it is and an item id, so the phone fetches what happened over its sealed session.
//!
//! Signing in: a JWT signed with the service account's RSA key (RS256) is traded at Google's token address for an
//! access token, kept until shortly before it ends.

use base64::Engine;
use serde::Deserialize;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const FCM_BASE: &str = "https://fcm.googleapis.com";

/// The parts of a Firebase service-account key file the relay uses.
#[derive(Clone, Deserialize)]
pub struct ServiceAccount {
    pub project_id: String,
    pub client_email: String,
    pub private_key: String,
    #[serde(default)]
    pub token_uri: String,
}

impl std::fmt::Debug for ServiceAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key never goes to a log.
        f.debug_struct("ServiceAccount")
            .field("project_id", &self.project_id)
            .field("client_email", &self.client_email)
            .finish_non_exhaustive()
    }
}

impl ServiceAccount {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read the Firebase key {}: {e}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let a: Self = serde_json::from_str(text)
            .map_err(|_| "This is not a Firebase service-account key file.".to_string())?;
        if a.project_id.is_empty() || a.client_email.is_empty() || a.private_key.is_empty() {
            return Err(
                "The Firebase key file lacks project_id, client_email or private_key.".into(),
            );
        }
        // Checked now, so a bad key stops the relay at its start and not at the first push.
        key_pair(&a.private_key)?;
        Ok(a)
    }
}

/// What one push to one phone came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    Ok,
    /// The phone's token is no longer valid (app removed, data cleared): the master forgets it.
    Gone,
    /// Anything else (network, Firebase busy); the token stays.
    Failed(String),
}

/// Sends pushes; the relay's worker holds one. Tests use their own.
pub trait Pusher: Send {
    fn send(&mut self, token: &str, master: &str, item: &str) -> Sent;
}

fn b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn key_pair(pem: &str) -> Result<ring::rsa::KeyPair, String> {
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .map(str::trim)
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| "The Firebase private key is not readable.".to_string())?;
    ring::rsa::KeyPair::from_pkcs8(&der)
        .map_err(|_| "The Firebase private key is not an RSA key in PKCS#8 form.".to_string())
}

/// The signed request for an access token (RS256 JWT), good for an hour from `now` (unix seconds).
pub fn assertion(a: &ServiceAccount, now: u64) -> Result<String, String> {
    let header = b64url(br#"{"alg":"RS256","typ":"JWT"}"#);
    let aud = if a.token_uri.is_empty() {
        TOKEN_URI
    } else {
        &a.token_uri
    };
    let claims = serde_json::json!({
        "iss": a.client_email,
        "scope": SCOPE,
        "aud": aud,
        "iat": now,
        "exp": now + 3600,
    });
    let signed = format!("{header}.{}", b64url(claims.to_string().as_bytes()));
    let key = key_pair(&a.private_key)?;
    let mut sig = vec![0u8; key.public().modulus_len()];
    key.sign(
        &ring::signature::RSA_PKCS1_SHA256,
        &ring::rand::SystemRandom::new(),
        signed.as_bytes(),
        &mut sig,
    )
    .map_err(|_| "Could not sign with the Firebase key.".to_string())?;
    Ok(format!("{signed}.{}", b64url(&sig)))
}

/// The FCM v1 message for one phone: a fixed title and line (nothing from the master), and the computer and item in
/// the data so a tap opens the app there.
pub fn message(token: &str, master: &str, item: &str) -> serde_json::Value {
    serde_json::json!({
        "message": {
            "token": token,
            "notification": {
                "title": "Jagnar",
                "body": "Something needs you.",
            },
            "data": { "master": master, "item": item },
            "android": {
                "priority": "high",
                // One notification per computer: a newer push replaces the one still showing.
                "notification": { "tag": format!("jagnar-{master}") },
            },
        }
    })
}

/// How an FCM answer reads: 404 / UNREGISTERED and a token Firebase calls invalid mean the token is gone.
pub fn read_answer(status: u16, body: &str) -> Sent {
    if (200..300).contains(&status) {
        return Sent::Ok;
    }
    let gone = status == 404
        || body.contains("UNREGISTERED")
        || (status == 400
            && body.contains("registration token is not a valid FCM registration token"));
    if gone {
        Sent::Gone
    } else {
        Sent::Failed(format!("FCM answered {status}"))
    }
}

/// The relay's own Firebase sender.
pub struct Fcm {
    account: ServiceAccount,
    agent: ureq::Agent,
    token: Option<(String, Instant)>,
    /// Tests point it at a local server.
    base: String,
}

impl Fcm {
    pub fn new(account: ServiceAccount) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            account,
            agent,
            token: None,
            base: FCM_BASE.into(),
        }
    }

    fn access_token(&mut self) -> Result<String, String> {
        if let Some((t, until)) = &self.token
            && Instant::now() < *until
        {
            return Ok(t.clone());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let jwt = assertion(&self.account, now)?;
        let uri = if self.account.token_uri.is_empty() {
            TOKEN_URI.to_string()
        } else {
            self.account.token_uri.clone()
        };
        let mut res = self
            .agent
            .post(&uri)
            .send_form([
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", jwt.as_str()),
            ])
            .map_err(|e| format!("Google sign-in for FCM failed: {e}"))?;
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().unwrap_or_default();
        if status != 200 {
            return Err(format!("Google sign-in for FCM answered {status}"));
        }
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
            #[serde(default)]
            expires_in: u64,
        }
        let t: Token = serde_json::from_str(&text)
            .map_err(|_| "Google sign-in for FCM gave no token".to_string())?;
        // Taken again five minutes before it ends.
        let life = Duration::from_secs(t.expires_in.max(600) - 300);
        self.token = Some((t.access_token.clone(), Instant::now() + life));
        Ok(t.access_token)
    }
}

impl Pusher for Fcm {
    fn send(&mut self, token: &str, master: &str, item: &str) -> Sent {
        let access = match self.access_token() {
            Ok(a) => a,
            Err(e) => return Sent::Failed(e),
        };
        let url = format!(
            "{}/v1/projects/{}/messages:send",
            self.base, self.account.project_id
        );
        let body = message(token, master, item).to_string();
        match self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {access}"))
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
        {
            Ok(mut res) => {
                let status = res.status().as_u16();
                if status == 401 {
                    // The access token was refused: a new one next time.
                    self.token = None;
                }
                let text = res.body_mut().read_to_string().unwrap_or_default();
                read_answer(status, &text)
            }
            Err(e) => Sent::Failed(format!("FCM not reached: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_push_carries_no_text_from_the_master_only_its_id_and_the_item() {
        let m = message("tok", "m1", "item7");
        assert_eq!(m["message"]["token"], "tok");
        assert_eq!(m["message"]["data"]["master"], "m1");
        assert_eq!(m["message"]["data"]["item"], "item7");
        assert_eq!(m["message"]["notification"]["title"], "Jagnar");
        assert_eq!(m["message"]["notification"]["body"], "Something needs you.");
        assert_eq!(m["message"]["android"]["notification"]["tag"], "jagnar-m1");
    }

    #[test]
    fn a_token_firebase_no_longer_knows_is_gone_and_other_errors_keep_it() {
        assert_eq!(read_answer(200, "{}"), Sent::Ok);
        assert_eq!(read_answer(404, ""), Sent::Gone);
        assert_eq!(
            read_answer(
                400,
                r#"{"error":{"details":[{"errorCode":"UNREGISTERED"}]}}"#
            ),
            Sent::Gone
        );
        assert_eq!(
            read_answer(
                400,
                "The registration token is not a valid FCM registration token"
            ),
            Sent::Gone
        );
        assert!(matches!(read_answer(500, ""), Sent::Failed(_)));
        assert!(matches!(read_answer(429, ""), Sent::Failed(_)));
    }

    #[test]
    fn a_key_file_that_is_not_a_firebase_key_is_refused_at_once() {
        assert!(ServiceAccount::parse("{}").is_err());
        assert!(ServiceAccount::parse("not json").is_err());
        // A PEM shape with nothing usable in it (the marker built in parts, so no scan takes it for a real key).
        let marker = ["PRIVATE", "KEY"].join(" ");
        let pem = format!("-----BEGIN {marker}-----\nAAAA\n-----END {marker}-----\n");
        let bad = serde_json::json!({"project_id": "p", "client_email": "e@x", "private_key": pem});
        assert!(ServiceAccount::parse(&bad.to_string()).is_err());
    }

    /// Signs with a key made for the test by openssl (skipped where there is none) and checks the signature with its
    /// public half, and that the claims name the account, the FCM scope and Google's token address.
    #[test]
    fn the_sign_in_request_is_signed_with_the_accounts_key() {
        let dir = std::env::temp_dir().join(format!("jagnar-fcm-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let key = dir.join("k.pem");
        let made = std::process::Command::new("openssl")
            .args([
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
                "-out",
            ])
            .arg(&key)
            .output();
        let Ok(out) = made else {
            eprintln!("no openssl here; signing not checked");
            return;
        };
        if !out.status.success() {
            eprintln!("openssl failed; signing not checked");
            return;
        }
        let pem = std::fs::read_to_string(&key).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let a = ServiceAccount::parse(
            &serde_json::json!({"project_id": "p", "client_email": "relay@p.iam", "private_key": pem})
                .to_string(),
        )
        .unwrap();
        let jwt = assertion(&a, 1_000).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let dec = |s: &str| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(s)
                .unwrap()
        };
        let claims: serde_json::Value = serde_json::from_slice(&dec(parts[1])).unwrap();
        assert_eq!(claims["iss"], "relay@p.iam");
        assert_eq!(claims["scope"], SCOPE);
        assert_eq!(claims["aud"], TOKEN_URI);
        assert_eq!(claims["exp"], 4_600);
        let kp = key_pair(&a.private_key).unwrap();
        let public = ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            kp.public().as_ref().to_vec(),
        );
        let signed = format!("{}.{}", parts[0], parts[1]);
        assert!(public.verify(signed.as_bytes(), &dec(parts[2])).is_ok());
        assert!(public.verify(b"other", &dec(parts[2])).is_err());
    }
}
