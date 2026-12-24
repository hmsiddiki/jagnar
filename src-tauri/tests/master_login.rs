//! PLAN-ACCOUNT-DEVICES 20: a server signed in with `jagnar-master login` reports the key of its own data folder, the
//! one `serve` then uses. (It made one in the temp folder, so the first approval card named keys it never used again.)
//! Server build only: `cargo test --no-default-features --test master_login`. The desktop build keeps the key in the
//! system's credential store, which a test must not touch.
#![cfg(not(feature = "desktop"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const EXE: &str = env!("CARGO_BIN_EXE_jagnar-master");

/// A site that knows one account and keeps the signing keys devices report.
fn site() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let keys = Arc::new(Mutex::new(Vec::new()));
    let seen = keys.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut r = BufReader::new(stream);
            let mut first = String::new();
            let _ = r.read_line(&mut first);
            let mut length = 0;
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = r.read_exact(&mut body);
            if first.starts_with("PUT") && first.contains("devices/me") {
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
                seen.lock()
                    .unwrap()
                    .push(v["signKey"].as_str().unwrap_or("").to_string());
            }
            let answer = r#"{"id":7,"name":"Test"}"#;
            let _ = write!(
                r.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, keys)
}

#[test]
fn login_reports_the_key_of_its_own_data_folder() {
    let home = tempfile::tempdir().unwrap();
    let temp = home.path().join("temp");
    std::fs::create_dir_all(&temp).unwrap();
    let (url, keys) = site();
    for data in ["one", "two", "one"] {
        // A relative folder, as on a server.
        let mut child = Command::new(EXE)
            .args(["login", "--password-stdin", "--data", data])
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("TMPDIR", &temp)
            .env("JAGNAR_ACCOUNT_SITE", &url)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"tester\npass word\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(home.path().join(data).join("device-key.json").is_file());
    }
    assert!(!temp.join("jagnar-data").exists());
    let keys = keys.lock().unwrap();
    assert_eq!(keys.len(), 3, "one report per sign-in");
    assert!(!keys[0].is_empty());
    assert_eq!(keys[0], keys[2], "the same folder is the same device");
    assert_ne!(keys[0], keys[1], "another folder is another device");
}
