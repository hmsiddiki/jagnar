//! The measuring stick for the built-in compression (PLAN-COMPRESS step 1): every Messages request that passes the
//! compression proxy leaves one line in `<data>/compress/usage.jsonl` with what the provider counted (input, cache
//! read, cache write, output tokens, read from the answer as it streams past, unchanged) and what the proxy did to the
//! request (bytes before and after, pictures, tools). A sum over a time range compares one setup with another.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// When the log passes this size it is moved aside (one older file kept).
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// What the proxy knows about a request before it is sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub model: String,
    /// The agent's own session id when the request names it (Claude Code puts it in `metadata.user_id`).
    pub session: String,
    pub bytes_before: usize,
    pub bytes_after: usize,
    pub images: usize,
    /// Pictures the proxy scaled down in this request, and the pixels that took off.
    pub images_shrunk: usize,
    pub pixels_saved: u64,
    /// Old pictures left out of the request for the first time on this request (a cold-cache cut), and the tokens
    /// that is estimated to save on each later request.
    pub images_cut: usize,
    pub cut_tokens_saved: u64,
    pub tools: usize,
}

impl Request {
    /// Reads model, session, pictures and tools from a Messages request body.
    pub fn of(body: &Value, bytes_before: usize, bytes_after: usize) -> Request {
        let user = body["metadata"]["user_id"].as_str().unwrap_or("");
        Request {
            model: body["model"].as_str().unwrap_or("").to_string(),
            session: session_of(user),
            bytes_before,
            bytes_after,
            images: count_images(&body["messages"]),
            images_shrunk: 0,
            pixels_saved: 0,
            images_cut: 0,
            cut_tokens_saved: 0,
            tools: body["tools"].as_array().map_or(0, Vec::len),
        }
    }
}

/// The session part of Claude Code's `metadata.user_id` (a JSON text with `session_id`, or an older
/// `user_<hash>_account_<id>_session_<uuid>` form); nothing else of it is kept.
pub(crate) fn session_of(user: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(user)
        && let Some(s) = v["session_id"].as_str()
    {
        return s.to_string();
    }
    user.rsplit_once("_session_")
        .map(|(_, s)| s.to_string())
        .unwrap_or_default()
}

fn count_images(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.iter().map(count_images).sum(),
        Value::Object(o) => {
            usize::from(o.get("type").and_then(Value::as_str) == Some("image"))
                + o.values().map(count_images).sum::<usize>()
        }
        _ => 0,
    }
}

/// The provider's counts, read from the answer as it passes (server-sent events or one JSON body).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counts {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub status: u16,
}

/// Reads usage out of answer bytes fed to it in any pieces; never changes them.
#[derive(Default)]
pub struct Scan {
    line: Vec<u8>,
    whole: Vec<u8>,
    sse: bool,
    pub counts: Counts,
}

impl Scan {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == b'\n' {
                let line = std::mem::take(&mut self.line);
                self.line_done(&line);
            } else {
                self.line.push(b);
            }
        }
        // A plain JSON answer (not streamed) is read whole at the end; kept only while small.
        if !self.sse && self.whole.len() < 4 * 1024 * 1024 {
            self.whole.extend_from_slice(bytes);
        }
    }

    fn line_done(&mut self, line: &[u8]) {
        let Some(data) = line.strip_prefix(b"data:") else {
            if line.starts_with(b"event:") {
                self.sse = true;
                self.whole.clear();
            }
            return;
        };
        self.sse = true;
        if let Ok(v) = serde_json::from_slice::<Value>(data) {
            match v["type"].as_str() {
                Some("message_start") => self.take(&v["message"]["usage"]),
                Some("message_delta") => self.take(&v["usage"]),
                _ => {}
            }
        }
    }

    /// Later numbers replace earlier ones (message_delta carries the final output count).
    fn take(&mut self, u: &Value) {
        let set = |field: &mut u64, key: &str| {
            if let Some(n) = u[key].as_u64() {
                *field = n;
            }
        };
        set(&mut self.counts.input, "input_tokens");
        set(&mut self.counts.cache_read, "cache_read_input_tokens");
        set(&mut self.counts.cache_write, "cache_creation_input_tokens");
        set(&mut self.counts.output, "output_tokens");
    }

    /// The counts once the answer has ended.
    pub fn finish(mut self) -> Counts {
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.line_done(&line);
        }
        if !self.sse
            && let Ok(v) = serde_json::from_slice::<Value>(&self.whole)
        {
            self.take(&v["usage"]);
        }
        self.counts
    }
}

fn log_file(data_dir: &Path) -> PathBuf {
    data_dir.join("compress").join("usage.jsonl")
}

/// Appends one request's line. Failing to write never touches the request.
pub fn record(data_dir: &Path, at: i64, r: &Request, c: &Counts) {
    let file = log_file(data_dir);
    let Some(dir) = file.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&file, dir.join("usage.1.jsonl"));
    }
    let line = json!({
        "at": at, "model": r.model, "session": r.session, "status": c.status,
        "bytesBefore": r.bytes_before, "bytesAfter": r.bytes_after, "images": r.images, "tools": r.tools,
        "imagesShrunk": r.images_shrunk, "pixelsSaved": r.pixels_saved,
        "imagesCut": r.images_cut, "cutTokensSaved": r.cut_tokens_saved,
        "input": c.input, "cacheRead": c.cache_read, "cacheWrite": c.cache_write, "output": c.output,
    });
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Sums the log between two times (seconds; `to` 0 means up to now), optionally for one session.
pub fn sum(data_dir: &Path, from: i64, to: i64, session: &str) -> Value {
    let dir = data_dir.join("compress");
    let mut text = std::fs::read_to_string(dir.join("usage.1.jsonl")).unwrap_or_default();
    text.push_str(&std::fs::read_to_string(log_file(data_dir)).unwrap_or_default());
    sum_text(&text, from, to, session)
}

fn sum_text(text: &str, from: i64, to: i64, session: &str) -> Value {
    let keys = [
        "input",
        "cacheRead",
        "cacheWrite",
        "output",
        "bytesBefore",
        "bytesAfter",
        "images",
        "imagesShrunk",
        "pixelsSaved",
        "imagesCut",
        "cutTokensSaved",
    ];
    let mut totals = [0u64; 11];
    let mut requests = 0u64;
    let mut sessions = std::collections::BTreeSet::new();
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let at = v["at"].as_i64().unwrap_or(0);
        if at < from || (to > 0 && at > to) {
            continue;
        }
        let s = v["session"].as_str().unwrap_or("");
        if !session.is_empty() && s != session {
            continue;
        }
        requests += 1;
        sessions.insert(s.to_string());
        for (t, k) in totals.iter_mut().zip(keys) {
            *t += v[k].as_u64().unwrap_or(0);
        }
    }
    let mut out = json!({"requests": requests, "sessions": sessions.len()});
    for (t, k) in totals.iter().zip(keys) {
        out[k] = json!(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":\
        {\"input_tokens\":12,\"cache_creation_input_tokens\":300,\"cache_read_input_tokens\":4000,\
        \"output_tokens\":1}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\"}\n\n\
        event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":57}}\n\n";

    #[test]
    fn reads_usage_from_a_stream_in_any_pieces() {
        for size in [1, 7, 64, STREAM.len()] {
            let mut scan = Scan::default();
            for piece in STREAM.as_bytes().chunks(size) {
                scan.feed(piece);
            }
            let c = scan.finish();
            assert_eq!(
                (c.input, c.cache_write, c.cache_read, c.output),
                (12, 300, 4000, 57),
                "pieces of {size}"
            );
        }
    }

    #[test]
    fn reads_usage_from_a_plain_answer() {
        let mut scan = Scan::default();
        scan.feed(br#"{"id":"m","usage":{"input_tokens":5,"output_tokens":9}}"#);
        let c = scan.finish();
        assert_eq!((c.input, c.output), (5, 9));
    }

    #[test]
    fn the_request_says_model_session_pictures_and_tools() {
        let body = json!({
            "model": "m1",
            "metadata": {"user_id": "{\"device_id\":\"d\",\"session_id\":\"abc-1\"}"},
            "tools": [{"name": "a"}, {"name": "b"}],
            "messages": [{"role": "user", "content": [
                {"type": "tool_result", "content": [{"type": "image", "source": {}}, {"type": "text", "text": "x"}]},
                {"type": "image", "source": {}}
            ]}]
        });
        let r = Request::of(&body, 100, 80);
        assert_eq!(r.model, "m1");
        assert_eq!(r.session, "abc-1");
        assert_eq!(
            (r.images, r.tools, r.bytes_before, r.bytes_after),
            (2, 2, 100, 80)
        );
        assert_eq!(session_of("user_h_account_a_session_s-9"), "s-9");
        assert_eq!(session_of(""), "");
    }

    #[test]
    fn lines_are_summed_by_time_and_session() {
        let dir = tempfile::tempdir().unwrap();
        let r = |s: &str| Request {
            session: s.into(),
            bytes_before: 10,
            bytes_after: 6,
            ..Default::default()
        };
        let c = Counts {
            input: 1,
            cache_read: 100,
            cache_write: 10,
            output: 5,
            status: 200,
        };
        record(dir.path(), 100, &r("a"), &c);
        record(dir.path(), 200, &r("b"), &c);
        record(dir.path(), 300, &r("a"), &c);
        let all = sum(dir.path(), 0, 0, "");
        assert_eq!(all["requests"], 3);
        assert_eq!(all["sessions"], 2);
        assert_eq!(all["cacheRead"], 300);
        assert_eq!(all["bytesBefore"], 30);
        let a = sum(dir.path(), 150, 0, "a");
        assert_eq!(a["requests"], 1);
        assert_eq!(sum(dir.path(), 0, 150, "")["requests"], 1);
    }

    /// Live: a real Claude Code request through the proxy leaves a usage line with the provider's numbers.
    /// `cargo test --lib compress_usage::tests::live -- --ignored --nocapture` (needs `claude` signed in).
    #[test]
    #[ignore]
    fn live_a_real_request_is_logged() {
        let dir = tempfile::tempdir().unwrap();
        let url =
            crate::compress_proxy::base_url(dir.path(), crate::compress_proxy::ANTHROPIC).unwrap();
        let out = std::process::Command::new("claude")
            .args([
                "-p",
                "Reply with the single word ok.",
                "--model",
                "claude-haiku-5-5",
            ])
            .env("ANTHROPIC_BASE_URL", &url)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let answer = String::from_utf8_lossy(&out.stdout);
        let total = sum(dir.path(), 0, 0, "");
        println!("answer: {answer}\nsum: {total}");
        assert!(answer.to_lowercase().contains("ok"));
        assert!(total["requests"].as_u64().unwrap() >= 1);
        assert!(total["input"].as_u64().unwrap() + total["cacheRead"].as_u64().unwrap() > 0);
        assert!(total["output"].as_u64().unwrap() > 0);
    }
}
