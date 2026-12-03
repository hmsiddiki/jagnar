//! Email and SMS from a master (T2 notifications; docs/PLAN-TASKS.md): a task or reminder that asks for them is told
//! by the master that runs it, so it reaches the owner with the PC off. Set up once per machine:
//!
//! - Email: the owner's own mailbox, or any SMTP login (host, port, STARTTLS / TLS, user, from, to).
//! - SMS: Twilio (account SID, token, from number), or any gateway with an HTTP endpoint: its address, GET or POST, the
//!   field names for the number and the message, and any other fields it wants (api key, sender id, type …).
//!
//! What is set lives in the machine's settings (`sending`); passwords, tokens and fields marked secret live apart, in
//! the machine's secret store (a server build: a file only its user can read, in its data folder), and never go back
//! to the window: it only learns which ones are kept.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// The settings key the set-up is kept under.
pub const SETTING: &str = "sending";
const SMTP_PASSWORD: &str = "smtp_password";
const TWILIO_TOKEN: &str = "twilio_token";
const MAX_SMS: usize = 459;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sending {
    pub email: Email,
    pub sms: Sms,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Email {
    pub host: String,
    pub port: u16,
    /// "starttls" (usually port 587), "tls" (465) or "none".
    pub security: String,
    pub user: String,
    /// The sender; the login when empty.
    pub from: String,
    /// Where it goes: one address or several, comma-separated.
    pub to: String,
}

impl Default for Email {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 587,
            security: "starttls".into(),
            user: String::new(),
            from: String::new(),
            to: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sms {
    /// "" (none), "twilio" or "http".
    pub kind: String,
    /// The owner's number(s), comma-separated.
    pub to: String,
    pub twilio_sid: String,
    pub twilio_from: String,
    pub url: String,
    /// "GET" or "POST" (a form).
    pub method: String,
    pub number_key: String,
    pub message_key: String,
    /// Other fields the gateway wants; a secret one's value is kept in the secret store, not here.
    pub params: Vec<Param>,
}

impl Default for Sms {
    fn default() -> Self {
        Self {
            kind: String::new(),
            to: String::new(),
            twilio_sid: String::new(),
            twilio_from: String::new(),
            url: String::new(),
            method: "GET".into(),
            number_key: "number".into(),
            message_key: "message".into(),
            params: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Param {
    pub key: String,
    pub value: String,
    pub secret: bool,
}

fn param_secret(key: &str) -> String {
    format!("param:{key}")
}

impl Sending {
    pub fn email_ready(&self) -> bool {
        !self.email.host.trim().is_empty() && !self.email.to.trim().is_empty()
    }

    pub fn sms_ready(&self) -> bool {
        let s = &self.sms;
        !s.to.trim().is_empty()
            && match s.kind.as_str() {
                "twilio" => !s.twilio_sid.trim().is_empty() && !s.twilio_from.trim().is_empty(),
                "http" => {
                    !s.url.trim().is_empty()
                        && !s.number_key.trim().is_empty()
                        && !s.message_key.trim().is_empty()
                }
                _ => false,
            }
    }

    /// Tidied and checked before it is kept: secret fields lose their value here (it goes to the secret store).
    fn checked(mut self) -> Result<Self, String> {
        let e = &mut self.email;
        e.host = e.host.trim().to_string();
        e.security = match e.security.as_str() {
            "tls" | "none" => e.security.clone(),
            _ => "starttls".into(),
        };
        if e.port == 0 {
            e.port = if e.security == "tls" { 465 } else { 587 };
        }
        for a in list(&e.to).iter().chain(list(&e.from).iter()) {
            a.parse::<lettre::Address>()
                .map_err(|_| format!("\"{a}\" is not an email address."))?;
        }
        let s = &mut self.sms;
        if !matches!(s.kind.as_str(), "" | "twilio" | "http") {
            return Err("SMS is Twilio or a gateway's address.".into());
        }
        s.method = if s.method.eq_ignore_ascii_case("post") {
            "POST".into()
        } else {
            "GET".into()
        };
        if s.kind == "http" && !s.url.trim().is_empty() && !s.url.trim().starts_with("http") {
            return Err("The gateway's address starts with https:// (or http://).".into());
        }
        s.params.retain(|p| !p.key.trim().is_empty());
        for p in &mut s.params {
            p.key = p.key.trim().to_string();
            if p.secret {
                p.value.clear();
            }
        }
        Ok(self)
    }
}

fn list(s: &str) -> Vec<String> {
    s.split([',', ';'])
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

// --- Secrets ------------------------------------------------------------------------------------------------------

fn secret_key() -> String {
    if crate::model_keys::is_master() {
        "notify:master".into()
    } else {
        "notify:pc".into()
    }
}

fn load_secrets(dir: &Path) -> BTreeMap<String, String> {
    let text = if cfg!(feature = "desktop") {
        crate::secrets::store::read(&secret_key())
    } else {
        crate::secrets::file_store::read(dir, &secret_key(), None)
    };
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_secrets(dir: &Path, all: &BTreeMap<String, String>) -> Result<(), String> {
    let text = serde_json::to_string(all).map_err(|e| e.to_string())?;
    if cfg!(feature = "desktop") {
        crate::secrets::store::write(&secret_key(), &text)
    } else {
        crate::secrets::file_store::write(dir, &secret_key(), &text)
    }
}

// --- Kept set-up --------------------------------------------------------------------------------------------------

pub fn get(db: &crate::store::Db) -> Sending {
    crate::settings::get_all(db)
        .ok()
        .and_then(|all| all.get(SETTING).cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// What the window shows: the set-up, which secrets are kept (names only), and whether each way is ready.
pub fn shown(db: &crate::store::Db, dir: &Path) -> Value {
    let s = get(db);
    let kept: Vec<String> = load_secrets(dir).into_keys().collect();
    json!({"sending": s, "kept": kept, "emailReady": s.email_ready(), "smsReady": s.sms_ready()})
}

/// Keeps a new set-up. `secrets`: values typed now (name → value; an empty value keeps the one there); `forget`: names
/// to drop. Secret fields no longer listed are dropped too.
pub fn set(
    db: &crate::store::Db,
    dir: &Path,
    sending: Sending,
    secrets: &BTreeMap<String, String>,
    forget: &[String],
) -> Result<Value, String> {
    let s = sending.checked()?;
    let before = load_secrets(dir);
    let mut kept = before.clone();
    for (k, v) in secrets {
        if !v.is_empty() {
            kept.insert(k.clone(), v.clone());
        }
    }
    for f in forget {
        kept.remove(f);
    }
    let wanted: Vec<String> = s
        .sms
        .params
        .iter()
        .filter(|p| p.secret)
        .map(|p| param_secret(&p.key))
        .collect();
    kept.retain(|k, _| !k.starts_with("param:") || wanted.contains(k));
    // The secret store is written only when a secret changed.
    if kept != before {
        save_secrets(dir, &kept)?;
    }
    let mut values = serde_json::Map::new();
    values.insert(
        SETTING.into(),
        serde_json::to_value(&s).map_err(|e| e.to_string())?,
    );
    crate::settings::set_many(db, &values)?;
    Ok(shown(db, dir))
}

// --- Sending ------------------------------------------------------------------------------------------------------

/// Sends an email to the set-up's addresses.
pub fn email(
    db: &crate::store::Db,
    dir: &Path,
    subject: &str,
    body: &str,
) -> Result<String, String> {
    use lettre::message::header::ContentType;
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::{Message, SmtpTransport, Transport};

    let s = get(db);
    if !s.email_ready() {
        return Err(
            "Email is not set up on this machine (Settings, Notifications, Email and SMS).".into(),
        );
    }
    let e = &s.email;
    let from = if e.from.trim().is_empty() {
        e.user.trim()
    } else {
        e.from.trim()
    };
    let mut m = Message::builder()
        .from(
            from.parse()
                .map_err(|_| format!("\"{from}\" is not an email address to send from."))?,
        )
        .subject(subject);
    for to in list(&e.to) {
        m = m.to(to
            .parse()
            .map_err(|_| format!("\"{to}\" is not an email address."))?);
    }
    let message = m
        .header(ContentType::TEXT_PLAIN)
        .body(body.to_string())
        .map_err(|err| err.to_string())?;
    let builder = match e.security.as_str() {
        "tls" => SmtpTransport::relay(&e.host),
        "none" => Ok(SmtpTransport::builder_dangerous(&e.host)),
        _ => SmtpTransport::starttls_relay(&e.host),
    }
    .map_err(|err| format!("{}: {err}", e.host))?;
    let mut builder = builder.port(e.port).timeout(Some(Duration::from_secs(30)));
    if !e.user.trim().is_empty() {
        let password = load_secrets(dir).remove(SMTP_PASSWORD).unwrap_or_default();
        builder = builder.credentials(Credentials::new(e.user.trim().to_string(), password));
    }
    builder
        .build()
        .send(&message)
        .map_err(|err| format!("The mail server said: {err}"))?;
    Ok(format!("Emailed {}.", e.to.trim()))
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build(),
    )
}

/// The fields an HTTP gateway gets for one number: the number, the message, and the other fields (secret ones from
/// the secret store).
pub fn gateway_fields(
    s: &Sms,
    secrets: &BTreeMap<String, String>,
    number: &str,
    text: &str,
) -> Vec<(String, String)> {
    let mut f = vec![
        (s.number_key.trim().to_string(), number.to_string()),
        (s.message_key.trim().to_string(), text.to_string()),
    ];
    for p in &s.params {
        let v = if p.secret {
            secrets
                .get(&param_secret(&p.key))
                .cloned()
                .unwrap_or_default()
        } else {
            p.value.clone()
        };
        f.push((p.key.clone(), v));
    }
    f
}

/// Sends an SMS to the set-up's number(s). The answer says what each gateway answered.
pub fn sms(db: &crate::store::Db, dir: &Path, text: &str) -> Result<String, String> {
    let s = get(db);
    if !s.sms_ready() {
        return Err(
            "SMS is not set up on this machine (Settings, Notifications, Email and SMS).".into(),
        );
    }
    let text: String = text.chars().take(MAX_SMS).collect();
    let secrets = load_secrets(dir);
    let agent = http_agent();
    let mut said = Vec::new();
    for number in list(&s.sms.to) {
        let sent = match s.sms.kind.as_str() {
            "twilio" => {
                use base64::Engine;
                let sid = s.sms.twilio_sid.trim();
                let token = secrets.get(TWILIO_TOKEN).cloned().unwrap_or_default();
                let auth =
                    base64::engine::general_purpose::STANDARD.encode(format!("{sid}:{token}"));
                agent
                    .post(format!(
                        "https://api.twilio.com/2010-04-01/Accounts/{sid}/Messages.json"
                    ))
                    .header("Authorization", format!("Basic {auth}"))
                    .send_form([
                        ("To", number.as_str()),
                        ("From", s.sms.twilio_from.trim()),
                        ("Body", text.as_str()),
                    ])
            }
            _ => {
                let fields = gateway_fields(&s.sms, &secrets, &number, &text);
                if s.sms.method == "POST" {
                    agent
                        .post(s.sms.url.trim())
                        .send_form(fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                } else {
                    let mut req = agent.get(s.sms.url.trim());
                    for (k, v) in &fields {
                        req = req.query(k, v);
                    }
                    req.call()
                }
            }
        };
        let mut res = sent.map_err(|e| format!("The SMS service could not be reached: {e}"))?;
        let status = res.status().as_u16();
        let body: String = res
            .body_mut()
            .read_to_string()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        if !(200..300).contains(&status) {
            return Err(format!(
                "The SMS service refused it ({status}): {}",
                body.trim()
            ));
        }
        said.push(format!(
            "{number}: {}",
            if body.trim().is_empty() {
                "sent".into()
            } else {
                body.trim().to_string()
            }
        ));
    }
    Ok(format!("SMS sent. The service said: {}", said.join("; ")))
}

/// What a task or reminder asked for, sent: one report line per way (`{"job": "email", "ok": …, "text": …}`).
pub fn tell(
    db: &crate::store::Db,
    dir: &Path,
    ways: &[String],
    subject: &str,
    body: &str,
    short: &str,
) -> Vec<Value> {
    let mut out = Vec::new();
    if ways.iter().any(|w| w == "email") {
        let r = email(db, dir, subject, body);
        out.push(json!({"job": "email", "ok": r.is_ok(), "text": r.unwrap_or_else(|e| e)}));
    }
    if ways.iter().any(|w| w == "sms") {
        let r = sms(db, dir, short);
        out.push(json!({"job": "sms", "ok": r.is_ok(), "text": r.unwrap_or_else(|e| e)}));
    }
    out
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn gateway() -> Sms {
        Sms {
            kind: "http".into(),
            to: "8801700000000".into(),
            url: "https://sms.example.test/api".into(),
            params: vec![
                Param {
                    key: "api_key".into(),
                    value: "typed".into(),
                    secret: true,
                },
                Param {
                    key: "type".into(),
                    value: "text".into(),
                    secret: false,
                },
                Param {
                    key: " ".into(),
                    value: "dropped".into(),
                    secret: false,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn a_gateway_gets_its_own_field_names_and_secret_values_stay_apart() {
        let s = Sending {
            sms: gateway(),
            ..Default::default()
        }
        .checked()
        .unwrap();
        assert!(s.sms_ready());
        assert_eq!(s.sms.params.len(), 2, "a field with no name is dropped");
        assert_eq!(
            s.sms.params[0].value, "",
            "a secret field's value is not kept in the settings"
        );
        let mut secrets = BTreeMap::new();
        secrets.insert("param:api_key".to_string(), "KEY".to_string());
        let f = gateway_fields(&s.sms, &secrets, "8801700000000", "Reminder: tea");
        assert_eq!(
            f,
            vec![
                ("number".to_string(), "8801700000000".to_string()),
                ("message".to_string(), "Reminder: tea".to_string()),
                ("api_key".to_string(), "KEY".to_string()),
                ("type".to_string(), "text".to_string()),
            ]
        );
    }

    #[test]
    fn a_set_up_is_checked_before_it_is_kept() {
        let mut bad = Sending::default();
        bad.email.to = "not an address".into();
        assert!(bad.checked().is_err());
        let mut bad = Sending::default();
        bad.sms.kind = "pigeon".into();
        assert!(bad.checked().is_err());
        let mut bad = Sending {
            sms: gateway(),
            ..Default::default()
        };
        bad.sms.url = "sms.example.test".into();
        assert!(bad.checked().is_err());
        let mut tls = Sending::default();
        tls.email = Email {
            host: " smtp.example.test ".into(),
            port: 0,
            security: "tls".into(),
            to: "a@example.test, b@example.test".into(),
            ..Default::default()
        };
        let tls = tls.checked().unwrap();
        assert_eq!(
            (tls.email.host.as_str(), tls.email.port),
            ("smtp.example.test", 465)
        );
        assert!(tls.email_ready());
        assert!(!Sending::default().email_ready() && !Sending::default().sms_ready());
        let mut twilio = Sending::default();
        twilio.sms = Sms {
            kind: "twilio".into(),
            to: "+15550000000".into(),
            twilio_sid: "AC1".into(),
            twilio_from: "+15550000001".into(),
            ..Default::default()
        };
        assert!(twilio.checked().unwrap().sms_ready());
    }

    #[test]
    fn nothing_set_up_says_so_without_sending() {
        let db = crate::store::Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = tell(
            &db,
            dir.path(),
            &["email".into(), "sms".into(), "banner".into()],
            "s",
            "b",
            "x",
        );
        assert_eq!(out.len(), 2);
        assert!(
            out.iter()
                .all(|o| o["ok"] == false && o["text"].as_str().unwrap().contains("not set up"))
        );
    }

    fn keep(db: &crate::store::Db, s: &Sending) {
        let mut v = serde_json::Map::new();
        v.insert(SETTING.into(), serde_json::to_value(s).unwrap());
        crate::settings::set_many(db, &v).unwrap();
    }

    /// One-request stand-in: answers `answer` and gives back what it was sent.
    fn stand_in(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let h = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = c.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got);
                if let Some(end) = text.find("\r\n\r\n") {
                    let len: usize = text
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if got.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            c.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&got).to_string()
        });
        (addr, h)
    }

    /// A gateway like bulksmsbd's: GET with its own field names, then POST as a form; what it answers is reported.
    #[test]
    fn an_http_gateway_gets_the_number_message_and_fields() {
        let db = crate::store::Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"code\":\"202\"}\n";
        let (addr, got) = stand_in(ok);
        let mut s = Sending::default();
        s.sms = Sms {
            kind: "http".into(),
            to: "8801700000000".into(),
            url: format!("http://{addr}/api/smsapi"),
            params: vec![Param {
                key: "senderid".into(),
                value: "880000".into(),
                secret: false,
            }],
            ..Default::default()
        };
        keep(&db, &s);
        let said = sms(&db, dir.path(), "Reminder: tea & cake").unwrap();
        let req = got.join().unwrap();
        assert!(req.starts_with("GET /api/smsapi?"), "{req}");
        let line = req.lines().next().unwrap();
        assert!(
            line.contains("number=8801700000000") && line.contains("senderid=880000"),
            "{line}"
        );
        assert!(
            line.contains("message=Reminder") && line.contains("%26"),
            "the message is encoded: {line}"
        );
        assert!(said.contains("202"), "{said}");

        let refused = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 11\r\nConnection: close\r\n\r\nbad api key";
        let (addr, got) = stand_in(refused);
        s.sms.url = format!("http://{addr}/api/smsapi");
        s.sms.method = "POST".into();
        keep(&db, &s);
        let err = sms(&db, dir.path(), "hi").unwrap_err();
        let req = got.join().unwrap();
        assert!(req.starts_with("POST /api/smsapi"), "{req}");
        assert!(
            req.contains("number=8801700000000&message=hi&senderid=880000"),
            "{req}"
        );
        assert!(err.contains("401") && err.contains("bad api key"), "{err}");
    }

    /// The mailbox path, against a scripted SMTP server (no TLS here; the real one uses STARTTLS or TLS).
    #[test]
    fn an_email_goes_through_smtp() {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (c, _) = l.accept().unwrap();
            let mut w = c.try_clone().unwrap();
            let mut r = BufReader::new(c);
            let mut seen = String::new();
            w.write_all(b"220 test ready\r\n").unwrap();
            let mut data = false;
            let mut line = String::new();
            while r.read_line(&mut line).unwrap_or(0) > 0 {
                seen.push_str(&line);
                let up = line.to_ascii_uppercase();
                let reply: &[u8] = if data {
                    if line == ".\r\n" {
                        data = false;
                        b"250 queued\r\n"
                    } else {
                        b""
                    }
                } else if up.starts_with("EHLO") {
                    b"250-test\r\n250 8BITMIME\r\n"
                } else if up.starts_with("DATA") {
                    data = true;
                    b"354 go on\r\n"
                } else if up.starts_with("QUIT") {
                    w.write_all(b"221 bye\r\n").unwrap();
                    break;
                } else {
                    b"250 ok\r\n"
                };
                w.write_all(reply).unwrap();
                line.clear();
            }
            seen
        });
        let db = crate::store::Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut s = Sending::default();
        s.email = Email {
            host: "127.0.0.1".into(),
            port,
            security: "none".into(),
            from: "jagnar@example.test".into(),
            to: "owner@example.test".into(),
            ..Default::default()
        };
        keep(&db, &s);
        let said = email(&db, dir.path(), "Reminder: tea", "Time for tea.").unwrap();
        assert_eq!(said, "Emailed owner@example.test.");
        let seen = server.join().unwrap();
        assert!(seen.contains("MAIL FROM:<jagnar@example.test>"), "{seen}");
        assert!(seen.contains("RCPT TO:<owner@example.test>"), "{seen}");
        assert!(
            seen.contains("Subject: Reminder: tea") && seen.contains("Time for tea."),
            "{seen}"
        );
    }
}
