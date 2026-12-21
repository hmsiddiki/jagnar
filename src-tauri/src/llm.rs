//! Talking to language models for Jagnar's own agent (Milestone 24): Ollama on this machine or the network, and any
//! OpenAI-compatible API (llama.cpp's server, LM Studio, OmniRoute, OpenRouter and others). Messages are kept in the
//! OpenAI chat format and converted for Ollama.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Ollama's own API (`/api/chat`), which lets Jagnar set the context size.
    Ollama,
    /// Any OpenAI-compatible API (`/chat/completions`).
    Openai,
    /// OpenRouter: OpenAI-compatible, with prices and free models in its model list.
    Openrouter,
}

/// A place models are reached: its id is the first part of a model id (`ollama/qwen2.5-coder:3b`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub id: String,
    pub kind: Kind,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The owner said this provider's key is on a paid plan (owner 2026-12-03): its free-tier models cost money
    /// then, so none is marked free.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paid: bool,
}

/// The context size Jagnar asks Ollama for (its own default is small for an agent).
pub const OLLAMA_CONTEXT: u32 = 16384;

fn is_local_host(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);
    let host = rest.split('/').next().unwrap_or("");
    let host = if host.starts_with('[') {
        host.split(']').next().unwrap_or("").trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

impl Endpoint {
    /// Checks the endpoint: a short id of letters, digits and dashes, and an http(s) address. A key is never sent over
    /// plain http to another machine.
    pub fn check(&self) -> Result<(), String> {
        let id_ok = !self.id.is_empty()
            && self.id.len() <= 32
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !id_ok {
            return Err(format!(
                "A model provider's id must be letters, digits or dashes: {}",
                self.id
            ));
        }
        let url = self.url.trim();
        let ok = (url.starts_with("http://") || url.starts_with("https://"))
            && url.len() <= 300
            && !url.chars().any(|c| c.is_whitespace() || c.is_control());
        if !ok {
            return Err(format!(
                "The address must start with http:// or https://: {url}"
            ));
        }
        if self.key.as_deref().is_some_and(|k| !k.is_empty())
            && url.starts_with("http://")
            && !is_local_host(url)
        {
            return Err(format!(
                "{} has a key but its address is not https; the key would travel unencrypted.",
                self.id
            ));
        }
        Ok(())
    }

    /// Models on this machine cost nothing and send nothing away.
    pub fn is_local(&self) -> bool {
        is_local_host(&self.url)
    }

    fn base(&self) -> &str {
        self.url.trim().trim_end_matches('/')
    }
}

/// A short random id for tool calls and messages.
pub fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// A tool the model asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// What the provider says the request cost (OpenRouter tells it; others are free or unknown).
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailKind {
    /// Rate limited or overloaded: try another model now, this one again later.
    Busy,
    /// The model cannot be used (not found, no tools, no credits, refused key): skip it.
    Unusable,
    /// The provider could not be reached.
    Down,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub kind: FailKind,
    pub reason: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

fn fail(kind: FailKind, reason: impl Into<String>) -> Failure {
    Failure {
        kind,
        reason: reason.into(),
    }
}

fn http(timeout: Duration) -> ureq::Agent {
    http_idle(timeout, None)
}

/// `http`, and with `idle` set, the answer must start within it (the rest is watched by `idle_lines`).
fn http_idle(timeout: Duration, idle: Option<Duration>) -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(timeout))
            .timeout_recv_response(idle)
            .build(),
    )
}

/// What a stream that went silent fails with (`idle_lines`).
const SILENT: &str = "too slow: no word for";

/// The lines of a streamed answer, read on their own thread so that `idle` without a new line ends the wait (the
/// voice: a model that keeps writing, thinking included, may take its time; one that goes quiet is left).
fn idle_lines(
    res: ureq::http::Response<ureq::Body>,
    idle: Duration,
) -> impl Iterator<Item = std::io::Result<String>> {
    use std::io::BufRead;
    let (tx, rx) = std::sync::mpsc::sync_channel::<std::io::Result<String>>(256);
    std::thread::spawn(move || {
        let reader = std::io::BufReader::new(
            res.into_body()
                .into_with_config()
                .limit(50 * 1024 * 1024)
                .reader(),
        );
        for line in reader.lines() {
            let stop = line.is_err();
            if tx.send(line).is_err() || stop {
                break;
            }
        }
    });
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        match rx.recv_timeout(idle) {
            Ok(line) => Some(line),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                done = true;
                Some(Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("{SILENT} {} s", idle.as_secs()),
                )))
            }
        }
    })
}

pub(crate) fn post(
    ep: &Endpoint,
    path: &str,
    body: &Value,
    timeout: Duration,
) -> Result<Value, Failure> {
    with_keys(ep, |ep| {
        let res = send(ep, path, body, timeout)?;
        json_answer(ep, res)
    })
}

/// PLAN-ASSISTANT 2: per provider, which of its keys (model_keys::keys order) answers now; a key that hit its limit
/// or was refused moves this on, so later requests start with the key that worked.
static KEY_AT: std::sync::Mutex<Option<std::collections::HashMap<String, usize>>> =
    std::sync::Mutex::new(None);

/// A failure another key may not have: a limit (429) or a refused key.
fn key_trouble(f: &Failure) -> bool {
    let r = f.reason.to_lowercase();
    r.starts_with("429")
        || r.starts_with("401")
        || r.starts_with("403")
        || r.contains("api key")
        || r.contains("api_key")
        || r.contains("quota")
        || r.contains("rate limit")
}

/// One request with the provider's keys in turn: the remembered one first, the next ones on a limit or a refused key.
fn with_keys<T>(
    ep: &Endpoint,
    mut call: impl FnMut(&Endpoint) -> Result<T, Failure>,
) -> Result<T, Failure> {
    // An endpoint without a key (Ollama, a local server) or one given a key of its own is asked as it is.
    if ep.key.is_none() || ep.kind == Kind::Ollama {
        return call(ep);
    }
    let at = KEY_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Default::default)
        .get(&ep.id)
        .copied()
        .unwrap_or(0);
    // Most providers have one key: the store is only read again when the remembered one is not the first, or failed.
    let mut keys: Option<Vec<String>> = None;
    let first = if at == 0 {
        call(ep)
    } else {
        let k = keys.get_or_insert_with(|| crate::model_keys::keys(&ep.id));
        match k.get(at) {
            Some(key) => call(&Endpoint {
                key: Some(key.clone()),
                ..ep.clone()
            }),
            None => call(ep),
        }
    };
    if !matches!(&first, Err(f) if key_trouble(f)) {
        return first;
    }
    let keys = keys.unwrap_or_else(|| crate::model_keys::keys(&ep.id));
    // A key given for a check (not one of the kept keys) is never swapped for a kept one.
    if at == 0 && !keys.iter().any(|k| ep.key.as_deref() == Some(k.as_str())) {
        return first;
    }
    let (answer, used) = rotate(&keys, at.min(keys.len().saturating_sub(1)), first, |key| {
        call(&Endpoint {
            key: Some(key.to_string()),
            ..ep.clone()
        })
    });
    if let Some(i) = used {
        KEY_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(Default::default)
            .insert(ep.id.clone(), i);
    }
    answer
}

/// Given the answer of key `at`, tries the other keys in order after it (round) while the failure is key trouble:
/// the answer, and the key that answered when it was not `at`.
fn rotate<T>(
    keys: &[String],
    at: usize,
    first: Result<T, Failure>,
    mut call: impl FnMut(&str) -> Result<T, Failure>,
) -> (Result<T, Failure>, Option<usize>) {
    let mut answer = first;
    if keys.len() < 2 {
        return (answer, None);
    }
    for step in 1..keys.len() {
        match &answer {
            Err(f) if key_trouble(f) => {}
            _ => return (answer, (step > 1).then(|| (at + step - 1) % keys.len())),
        }
        answer = call(&keys[(at + step) % keys.len()]);
    }
    let last = (at + keys.len() - 1) % keys.len();
    match &answer {
        Ok(_) => (answer, Some(last)),
        Err(_) => (answer, None),
    }
}

fn send(
    ep: &Endpoint,
    path: &str,
    body: &Value,
    timeout: Duration,
) -> Result<ureq::http::Response<ureq::Body>, Failure> {
    send_idle(ep, path, body, timeout, None)
}

fn send_idle(
    ep: &Endpoint,
    path: &str,
    body: &Value,
    timeout: Duration,
    idle: Option<Duration>,
) -> Result<ureq::http::Response<ureq::Body>, Failure> {
    let url = format!("{}{path}", ep.base());
    let mut req = http_idle(timeout, idle)
        .post(&url)
        .header("Content-Type", "application/json");
    if let Some(k) = ep.key.as_deref().filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {k}"));
    }
    if ep.kind == Kind::Openrouter {
        req = req
            .header("HTTP-Referer", "https://jagnar.com")
            .header("X-Title", "Jagnar");
    }
    req.send(body.to_string()).map_err(|e| {
        fail(
            FailKind::Down,
            format!("{} could not be reached: {e}", ep.id),
        )
    })
}

/// A whole JSON answer (or an error answer) read and checked.
fn json_answer(ep: &Endpoint, mut res: ureq::http::Response<ureq::Body>) -> Result<Value, Failure> {
    let status = res.status().as_u16();
    let text = res
        .body_mut()
        .with_config()
        .limit(20 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| fail(FailKind::Down, format!("{}: {e}", ep.id)))?;
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    let message = error_text(&v).unwrap_or_else(|| text.chars().take(300).collect());
    match status {
        200..=299 => match error_text(&v) {
            // OpenRouter sometimes answers 200 with an error inside.
            Some(m) if v.get("choices").is_none() && v.get("message").is_none() => Err(classify(
                v["error"]["code"].as_u64().unwrap_or(500) as u16,
                &m,
            )),
            _ => Ok(v),
        },
        _ => Err(classify(status, &message)),
    }
}

fn error_text(v: &Value) -> Option<String> {
    match &v["error"] {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("message").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

/// Sorts an error answer into what the brain should do about it.
pub fn classify(status: u16, message: &str) -> Failure {
    let lower = message.to_lowercase();
    let kind = if status == 429
        || status == 503
        || status == 529
        || lower.contains("rate limit")
        || lower.contains("overloaded")
    {
        FailKind::Busy
    } else if (400..500).contains(&status) {
        FailKind::Unusable
    } else {
        FailKind::Busy
    };
    // o1 (Mac drive): OpenRouter's free daily limit, said plainly instead of its long text with a sales link.
    if lower.contains("free-models-per-day") {
        return fail(kind, DAILY_LIMIT.to_string());
    }
    fail(kind, format!("{status}: {}", message.trim()))
}

/// o1: what an OpenRouter key without credits says once its free requests for the day are used.
pub const DAILY_LIMIT: &str = "OpenRouter's free daily limit is used up (without credits it allows about 50 free requests a day); it starts \
     again tomorrow";

/// o1: "model: reason" lines with the same reason said once, with all their models ("a, b: reason").
pub fn grouped(problems: &[String]) -> String {
    let mut groups: Vec<(Vec<&str>, &str)> = Vec::new();
    for p in problems {
        let (model, reason) = p.split_once(": ").unwrap_or(("", p.as_str()));
        match groups.iter_mut().find(|(_, r)| *r == reason) {
            Some((models, _)) if !model.is_empty() => models.push(model),
            Some(_) => {}
            None => groups.push((
                if model.is_empty() {
                    vec![]
                } else {
                    vec![model]
                },
                reason,
            )),
        }
    }
    groups
        .iter()
        .map(|(models, reason)| match models.is_empty() {
            true => reason.to_string(),
            false => format!("{}: {reason}", models.join(", ")),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn to_ollama(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| {
            let mut m = m.clone();
            if let Some(calls) = m.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for c in calls.iter_mut() {
                    let args = &c["function"]["arguments"];
                    if let Some(s) = args.as_str() {
                        c["function"]["arguments"] =
                            serde_json::from_str(s).unwrap_or_else(|_| json!({}));
                    }
                }
            }
            m
        })
        .collect()
}

/// Reads a streamed answer and puts it together in the shape of a whole one, passing text on as it arrives.
/// Ollama sends JSON lines; OpenAI-compatible servers send "data: {...}" events. A server that ignores the stream
/// request and answers in one piece works too.
pub(crate) fn streamed(
    ep: &Endpoint,
    path: &str,
    body: &Value,
    timeout: Duration,
    on_text: &mut dyn FnMut(&str),
) -> Result<Value, Failure> {
    streamed_idle(ep, path, body, timeout, None, on_text)
}

/// `streamed`, given up when nothing arrives for `idle` (the answer's start included), however long it runs in all.
pub(crate) fn streamed_idle(
    ep: &Endpoint,
    path: &str,
    body: &Value,
    timeout: Duration,
    idle: Option<Duration>,
    on_text: &mut dyn FnMut(&str),
) -> Result<Value, Failure> {
    // A limit or a refused key answers before any text: the next key is tried then (PLAN-ASSISTANT 2).
    with_keys(ep, |ep| {
        streamed_once(ep, path, body, timeout, idle, &mut *on_text)
    })
}

fn streamed_once(
    ep: &Endpoint,
    path: &str,
    body: &Value,
    timeout: Duration,
    idle: Option<Duration>,
    on_text: &mut dyn FnMut(&str),
) -> Result<Value, Failure> {
    use std::io::BufRead;
    let res = send_idle(ep, path, body, timeout, idle).map_err(|f| match idle {
        Some(d) if f.reason.contains("imeout") || f.reason.contains("imed out") => fail(
            FailKind::Busy,
            format!("{}: {SILENT} {} s", ep.id, d.as_secs()),
        ),
        _ => f,
    })?;
    let status = res.status().as_u16();
    let kind = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    let whole = kind.contains("application/json") && !kind.contains("ndjson");
    if !(200..300).contains(&status) || whole {
        return json_answer(ep, res);
    }
    let mut lines: Box<dyn Iterator<Item = std::io::Result<String>>> = match idle {
        Some(d) => Box::new(idle_lines(res, d)),
        None => Box::new(
            std::io::BufReader::new(
                res.into_body()
                    .into_with_config()
                    .limit(50 * 1024 * 1024)
                    .reader(),
            )
            .lines(),
        ),
    };
    let broken = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::TimedOut && e.to_string().starts_with(SILENT) {
            return fail(FailKind::Busy, format!("{}: {e}", ep.id));
        }
        fail(
            FailKind::Down,
            format!("{}: the answer broke off ({e})", ep.id),
        )
    };
    let mut text = String::new();
    let mut calls: Vec<Value> = Vec::new();
    if ep.kind == Kind::Ollama {
        let mut last = Value::Null;
        for line in lines.by_ref() {
            let line = line.map_err(broken)?;
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if let Some(m) = error_text(&v) {
                return Err(classify(500, &m));
            }
            if let Some(t) = v["message"]["content"].as_str().filter(|t| !t.is_empty()) {
                text.push_str(t);
                on_text(t);
            }
            if let Some(c) = v["message"]["tool_calls"].as_array() {
                calls.extend(c.iter().cloned());
            }
            if v["done"].as_bool() == Some(true) {
                last = v;
                break;
            }
        }
        return Ok(json!({
            "message": {"content": text, "tool_calls": calls},
            "prompt_eval_count": last["prompt_eval_count"],
            "eval_count": last["eval_count"],
        }));
    }
    let mut usage = Value::Null;
    for line in lines.by_ref() {
        let line = line.map_err(broken)?;
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            continue; // Blank lines and keep-alive comments.
        };
        if data == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if let Some(m) = error_text(&v) {
            return Err(classify(
                v["error"]["code"].as_u64().unwrap_or(500) as u16,
                &m,
            ));
        }
        if !v["usage"].is_null() {
            usage = v["usage"].clone();
        }
        let delta = &v["choices"][0]["delta"];
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            text.push_str(t);
            on_text(t);
        }
        for (n, part) in delta["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let i = part["index"].as_u64().map(|i| i as usize).unwrap_or(n);
            while calls.len() <= i {
                calls.push(json!({"id": "", "function": {"name": "", "arguments": ""}}));
            }
            let call = &mut calls[i];
            if let Some(id) = part["id"].as_str().filter(|s| !s.is_empty()) {
                call["id"] = json!(id);
            }
            if let Some(name) = part["function"]["name"].as_str().filter(|s| !s.is_empty()) {
                call["function"]["name"] = json!(name);
            }
            match &part["function"]["arguments"] {
                Value::String(s) => {
                    let joined = format!(
                        "{}{s}",
                        call["function"]["arguments"].as_str().unwrap_or("")
                    );
                    call["function"]["arguments"] = json!(joined);
                }
                Value::Object(_) => {
                    call["function"]["arguments"] = part["function"]["arguments"].clone()
                }
                _ => {}
            }
        }
    }
    if text.is_empty() && calls.is_empty() {
        return Err(fail(FailKind::Busy, format!("{}: an empty answer", ep.id)));
    }
    Ok(json!({
        "choices": [{"message": {"role": "assistant", "content": text, "tool_calls": calls}}],
        "usage": usage,
    }))
}

fn without_empty_tools(mut body: Value) -> Value {
    if body["tools"].as_array().is_some_and(|t| t.is_empty())
        && let Some(o) = body.as_object_mut()
    {
        o.remove("tools");
        o.remove("tool_choice");
    }
    body
}

/// One step of a conversation: the model's answer to the messages so far, with the tools it may use. Text is passed
/// to `on_text` as it is written.
pub fn chat(
    ep: &Endpoint,
    model: &str,
    messages: &[Value],
    tools: &Value,
    known_tools: &[&str],
    on_text: &mut dyn FnMut(&str),
) -> Result<Reply, Failure> {
    chat_think(
        ep,
        model,
        messages,
        tools,
        known_tools,
        on_text,
        Think::Default,
        None,
    )
}

/// How long a model may think before it answers (OpenAI-style providers; NVIDIA's Nemotron think by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Think {
    /// The model's own default.
    Default,
    /// No thinking: fastest, but wrong on questions that need a step of reasoning (measured on Nemotron 3.5 Lightning).
    Off,
    /// Thinking on, cut off after this many tokens (NVIDIA's `reasoning_budget`), so a voice turn stays quick.
    Budget(u32),
    /// Brief thinking ("reasoning_effort": "low") and room for the answer after it (Cloudflare's gpt-oss stops at 256
    /// tokens by default, thinking included).
    Low,
}

/// The request fields for `think`; servers that refuse them are asked again without them.
pub fn thinking_fields(body: &mut Value, think: Think) {
    match think {
        Think::Default => {}
        Think::Off => body["chat_template_kwargs"] = json!({ "enable_thinking": false }),
        Think::Budget(n) => {
            body["chat_template_kwargs"] =
                json!({ "enable_thinking": true, "reasoning_budget": n });
            body["reasoning_budget"] = json!(n);
        }
        Think::Low => {
            body["reasoning_effort"] = json!("low");
            body["max_tokens"] = json!(2048);
        }
    }
}

/// `chat`, with `think` saying how long the model may think before answering (OpenAI-style providers).
#[allow(clippy::too_many_arguments)]
pub fn chat_think(
    ep: &Endpoint,
    model: &str,
    messages: &[Value],
    tools: &Value,
    known_tools: &[&str],
    on_text: &mut dyn FnMut(&str),
    think: Think,
    idle: Option<Duration>,
) -> Result<Reply, Failure> {
    // Small local models can be slow, especially the first time they load.
    let timeout = Duration::from_secs(if ep.is_local() { 600 } else { 240 });
    match ep.kind {
        Kind::Ollama => {
            let body = json!({
                "model": model,
                "messages": to_ollama(messages),
                "tools": tools,
                "stream": true,
                "keep_alive": "15m",
                "options": { "num_ctx": OLLAMA_CONTEXT },
            });
            // No tools (a decision or a review): leave the field out; some servers refuse an empty list.
            let body = without_empty_tools(body);
            let v = streamed_idle(ep, "/api/chat", &body, timeout, idle, on_text)?;
            let msg = &v["message"];
            let text = msg["content"].as_str().unwrap_or("").to_string();
            let mut calls: Vec<ToolCall> = msg["tool_calls"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .enumerate()
                        .map(|(i, c)| ToolCall {
                            id: format!("call_{}_{i}", crate::llm::short_id()),
                            name: c["function"]["name"].as_str().unwrap_or("").to_string(),
                            input: arguments(&c["function"]["arguments"]),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let text = if calls.is_empty() {
                let (rest, found) = calls_in_text(&text, known_tools);
                calls = found;
                rest
            } else {
                text
            };
            Ok(Reply {
                text,
                calls,
                input_tokens: v["prompt_eval_count"].as_i64().unwrap_or(0),
                output_tokens: v["eval_count"].as_i64().unwrap_or(0),
                cost_usd: 0.0,
            })
        }
        Kind::Openai | Kind::Openrouter => {
            let mut body = json!({
                "model": model,
                "messages": messages,
                "tools": tools,
                "tool_choice": "auto",
                "stream": true,
                "stream_options": { "include_usage": true },
            });
            if ep.kind == Kind::Openrouter {
                body["usage"] = json!({ "include": true });
            }
            let body = without_empty_tools(body);
            let v = if think != Think::Default {
                let mut quick = body.clone();
                thinking_fields(&mut quick, think);
                match streamed_idle(ep, "/chat/completions", &quick, timeout, idle, on_text) {
                    Err(f) if f.reason.starts_with("400") || f.reason.starts_with("422") => {
                        streamed_idle(ep, "/chat/completions", &body, timeout, idle, on_text)?
                    }
                    other => other?,
                }
            } else {
                streamed_idle(ep, "/chat/completions", &body, timeout, idle, on_text)?
            };
            let msg = &v["choices"][0]["message"];
            if msg.is_null() {
                return Err(fail(FailKind::Busy, format!("{}: an empty answer", ep.id)));
            }
            let text = msg["content"].as_str().unwrap_or("").to_string();
            let mut calls: Vec<ToolCall> = msg["tool_calls"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .enumerate()
                        .map(|(i, c)| ToolCall {
                            id: c["id"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("call_{}_{i}", crate::llm::short_id())),
                            name: c["function"]["name"].as_str().unwrap_or("").to_string(),
                            input: arguments(&c["function"]["arguments"]),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let text = if calls.is_empty() {
                let (rest, found) = calls_in_text(&text, known_tools);
                calls = found;
                rest
            } else {
                text
            };
            let usage = &v["usage"];
            Ok(Reply {
                text,
                calls,
                input_tokens: usage["prompt_tokens"].as_i64().unwrap_or(0),
                output_tokens: usage["completion_tokens"].as_i64().unwrap_or(0),
                cost_usd: usage["cost"].as_f64().unwrap_or(0.0),
            })
        }
    }
}

/// Tool arguments arrive as an object (Ollama) or as JSON text (OpenAI).
fn arguments(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({ "_unparsed": s })),
        Value::Object(_) => v.clone(),
        _ => json!({}),
    }
}

/// Small models often write a tool call as JSON in their text instead of using the tool interface:
/// `{"name": "Read", "arguments": {"file_path": "a.txt"}}`, sometimes inside a code fence or `<tool_call>` tags.
/// Returns the text without those calls, and the calls (unknown tools included; the agent refuses those).
pub fn calls_in_text(text: &str, _known: &[&str]) -> (String, Vec<ToolCall>) {
    let mut calls = Vec::new();
    let mut keep = String::new();
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut stream = serde_json::Deserializer::from_str(&text[i..]).into_iter::<Value>();
            if let Some(Ok(v)) = stream.next() {
                let end = i + stream.byte_offset();
                let name = v["name"].as_str().unwrap_or("");
                let args = if v["arguments"].is_object() {
                    v["arguments"].clone()
                } else if v["parameters"].is_object() {
                    v["parameters"].clone()
                } else if let Some(s) = v["arguments"].as_str() {
                    serde_json::from_str(s).unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                // Shaped like a tool call: a call, even to a tool that does not exist (the agent then says which
                // tools there are, and the brain counts it as a broken call) rather than a final answer.
                if !name.is_empty() && args.is_object() {
                    calls.push(ToolCall {
                        id: format!("call_{}_{}", crate::llm::short_id(), calls.len()),
                        name: name.to_string(),
                        input: args,
                    });
                    i = end;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        keep.push(ch);
        i += ch.len_utf8();
    }
    if calls.is_empty() {
        return (text.to_string(), calls);
    }
    // What is left of the wrappers around the calls.
    let mut rest = keep;
    for wrapper in ["<tool_call>", "</tool_call>", "```json", "```"] {
        rest = rest.replace(wrapper, "");
    }
    (rest.trim().to_string(), calls)
}

/// A model a provider offers.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    /// `endpoint/model`, the id sessions use.
    pub id: String,
    pub endpoint: String,
    pub name: String,
    /// Runs on this machine.
    pub local: bool,
    /// Costs nothing (local, or a free model).
    pub free: bool,
    /// Can use tools (an agent needs them); unknown counts as yes.
    pub tools: bool,
    /// Context size in tokens, when known.
    pub context: u32,
    /// Size on disk in bytes (local models).
    pub size: u64,
}

/// How much more memory (GB) an Ollama model needs to answer now: nothing when it is already loaded, else its size
/// plus room for the conversation (Jagnar asks for an OLLAMA_CONTEXT-token context). None when Ollama cannot tell.
pub fn ollama_need_gb(ep: &Endpoint, model: &str) -> Option<f64> {
    let loaded = get(ep, "/api/ps").ok()?;
    let is = |m: &Value| m["name"] == model || m["model"] == model;
    if loaded["models"]
        .as_array()
        .is_some_and(|l| l.iter().any(is))
    {
        return Some(0.0);
    }
    let tags = get(ep, "/api/tags").ok()?;
    let size = tags["models"].as_array()?.iter().find(|m| is(m))?["size"].as_f64()?;
    Some(size / 1e9 * 1.1 + 0.6)
}

/// Whether an Ollama model answers quickly now: loaded, and (nearly) all of it on the graphics card. A model not yet
/// loaded, or loaded mostly into the processor's memory, takes a minute or more for one screen look (owner
/// 2026-12-21: qwen2.5-coder:3b took 43 s to load and 48 s to answer the voice's first step).
pub fn ollama_on_card(ep: &Endpoint, model: &str) -> bool {
    get(ep, "/api/ps").is_ok_and(|ps| on_card(&ps, model))
}

/// `ollama_on_card` on Ollama's /api/ps answer.
pub fn on_card(ps: &Value, model: &str) -> bool {
    ps["models"].as_array().is_some_and(|l| {
        l.iter().any(|m| {
            let size = m["size"].as_f64().unwrap_or(0.0);
            let card = m["size_vram"].as_f64().unwrap_or(0.0);
            (m["name"] == model || m["model"] == model) && size > 0.0 && card >= size * 0.9
        })
    })
}

fn get(ep: &Endpoint, path: &str) -> Result<Value, String> {
    get_url(ep, &format!("{}{path}", ep.base()))
}

fn get_url(ep: &Endpoint, url: &str) -> Result<Value, String> {
    let mut req = http(Duration::from_secs(20)).get(url);
    if let Some(k) = ep.key.as_deref().filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {k}"));
    }
    let mut res = req
        .call()
        .map_err(|e| format!("{} could not be reached: {e}", ep.id))?;
    let status = res.status().as_u16();
    let text = res
        .body_mut()
        .with_config()
        .limit(30 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "{}: {status} {}",
            ep.id,
            text.chars().take(200).collect::<String>()
        ));
    }
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", ep.id))
}

/// Models a provider's free tier covers (2026-12-03 research, docs/IDEAS: free providers): Groq's and NVIDIA NIM's
/// models are free within their limits; Google's Gemini API only its Flash, Flash-Lite and Gemma text models (its
/// image, video, Pro and audio models are paid or not chat).
pub fn free_tier(url: &str, name: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    match host.as_str() {
        "api.groq.com" | "integrate.api.nvidia.com" => true,
        // Workers AI: 10,000 neurons a day free (reset 00:00 UTC); its large models need a paid plan.
        "api.cloudflare.com" => {
            is_cloudflare(url)
                && !["kimi", "glm-5", "deepseek-v4", "inkling"]
                    .iter()
                    .any(|w| n.contains(w))
        }
        "generativelanguage.googleapis.com" => {
            (n.contains("flash") || n.contains("gemma"))
                && ![
                    "image",
                    "pro",
                    "tts",
                    "live",
                    "audio",
                    "embedding",
                    "veo",
                    "imagen",
                    "transcribe",
                ]
                .iter()
                .any(|w| n.contains(w))
        }
        _ => false,
    }
}

/// Whether an address is Cloudflare Workers AI's OpenAI-style one (`https://api.cloudflare.com/client/v4/accounts/<id>/ai/v1`).
pub fn is_cloudflare(url: &str) -> bool {
    host_of(url) == "api.cloudflare.com" && url.trim_end_matches('/').ends_with("/ai/v1")
}

/// The Workers AI address saved in Settings, Models ("" when none, or its account ID is not filled in).
pub fn cloudflare_saved_url(settings: &serde_json::Map<String, Value>) -> String {
    settings
        .get("brain")
        .and_then(|b| b["providers"].as_array())
        .and_then(|l| l.iter().find(|p| p["id"] == "cloudflare"))
        .and_then(|p| p["url"].as_str())
        .filter(|u| is_cloudflare(u) && !u.contains("/ACCOUNT_ID/"))
        .unwrap_or("")
        .to_string()
}

/// Where Cloudflare Workers AI lists its text models (it has no /models on the ai/v1 address).
fn cloudflare_models_url(base: &str) -> Option<String> {
    if !is_cloudflare(base) {
        return None;
    }
    let root = base.trim_end_matches('/').trim_end_matches("/v1");
    Some(format!(
        "{root}/models/search?task=Text%20Generation&per_page=200"
    ))
}

/// Cloudflare's model search (`{"result": [{"name": "@cf/...", "properties": [...]}]}`) in the OpenAI list's shape.
fn cloudflare_models(v: &Value) -> Value {
    let data: Vec<Value> = v["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?;
            let prop = |k: &str| {
                m["properties"].as_array().and_then(|p| {
                    p.iter()
                        .find(|x| x["property_id"] == k)
                        .map(|x| x["value"].clone())
                })
            };
            let context = prop("context_window")
                .and_then(|c| c.as_u64().or_else(|| c.as_str()?.parse().ok()))
                .unwrap_or(0);
            let tools = prop("function_calling")
                .map(|t| t == true || t == "true")
                .unwrap_or(false);
            let mut out = json!({ "id": name, "context_length": context });
            if tools {
                out["supported_parameters"] = json!(["tools"]);
            } else {
                out["supported_parameters"] = json!([]);
            }
            Some(out)
        })
        .collect();
    json!({ "data": data })
}

fn host_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// The models a provider offers. OpenRouter's list is limited to free models that can use tools, unless `all`.
pub fn list_models(ep: &Endpoint, all: bool) -> Result<Vec<ModelInfo>, String> {
    ep.check()?;
    // A router running here (OmniRoute) passes requests on to models in the cloud: those are not on this computer.
    let local = ep.is_local() && crate::local_servers::program_for(ep) != Some("omniroute");
    let mut out = Vec::new();
    match ep.kind {
        Kind::Ollama => {
            let v = get(ep, "/api/tags")?;
            for m in v["models"].as_array().cloned().unwrap_or_default() {
                let name = m["name"].as_str().unwrap_or("").to_string();
                if name.is_empty() {
                    continue;
                }
                // Ollama tells which models can use tools.
                let show = post(
                    ep,
                    "/api/show",
                    &json!({ "model": name }),
                    Duration::from_secs(20),
                )
                .ok();
                let tools = show
                    .as_ref()
                    .and_then(|s| s["capabilities"].as_array())
                    .map(|c| c.iter().any(|x| x == "tools"))
                    .unwrap_or(true);
                let context = show
                    .as_ref()
                    .and_then(|s| s["model_info"].as_object())
                    .and_then(|o| {
                        o.iter()
                            .find(|(k, _)| k.ends_with(".context_length"))
                            .and_then(|(_, v)| v.as_u64())
                    })
                    .map(|c| (c as u32).min(OLLAMA_CONTEXT))
                    .unwrap_or(OLLAMA_CONTEXT);
                out.push(ModelInfo {
                    id: format!("{}/{name}", ep.id),
                    endpoint: ep.id.clone(),
                    name,
                    local,
                    free: true,
                    tools,
                    context,
                    size: m["size"].as_u64().unwrap_or(0),
                });
            }
        }
        Kind::Openai | Kind::Openrouter => {
            // Cloudflare Workers AI has no /models on its OpenAI address: its own search lists the text models.
            let v = match cloudflare_models_url(ep.base()) {
                Some(url) => cloudflare_models(&get_url(ep, &url)?),
                None => get(ep, "/models")?,
            };
            // OmniRoute here: only the models it marks available, plus its routes and combos.
            let available = if crate::local_servers::program_for(ep) == Some("omniroute") && !all {
                crate::local_servers::omniroute_available(ep)
            } else {
                None
            };
            for m in v["data"].as_array().cloned().unwrap_or_default() {
                let name = m["id"].as_str().unwrap_or("").to_string();
                if name.is_empty() || !chat_model(&m) {
                    continue;
                }
                if let Some(ok) = &available
                    && !(ok.contains(&name) || m["owned_by"] == "combo" || name.starts_with("auto"))
                {
                    continue;
                }
                let price = |k: &str| {
                    m["pricing"][k]
                        .as_str()
                        .and_then(|s| s.parse::<f64>().ok())
                        .or_else(|| m["pricing"][k].as_f64())
                };
                let free = ep.is_local()
                    || (!ep.paid && free_tier(&ep.url, &name))
                    || name.ends_with(":free")
                    || (price("prompt") == Some(0.0) && price("completion") == Some(0.0));
                let tools = m["supported_parameters"]
                    .as_array()
                    .map(|p| p.iter().any(|x| x == "tools"))
                    .unwrap_or(true);
                if ep.kind == Kind::Openrouter && !all && !(free && tools) {
                    continue;
                }
                out.push(ModelInfo {
                    id: format!("{}/{name}", ep.id),
                    endpoint: ep.id.clone(),
                    name,
                    local,
                    free,
                    tools,
                    context: m["context_length"].as_u64().unwrap_or(0) as u32,
                    size: 0,
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Whether a listed model answers chat (routers such as OmniRoute also list image, audio and embedding models).
pub fn chat_model(m: &Value) -> bool {
    const OTHER: [&str; 10] = [
        "image",
        "embedding",
        "embeddings",
        "audio",
        "tts",
        "stt",
        "video",
        "rerank",
        "moderation",
        "transcription",
    ];
    let kind = m["type"].as_str().unwrap_or("").to_lowercase();
    if OTHER.contains(&kind.as_str()) {
        return false;
    }
    match m["capabilities"].as_array() {
        Some(c) if !c.is_empty() => c
            .iter()
            .any(|x| x.as_str().is_some_and(|s| s.eq_ignore_ascii_case("chat"))),
        _ => true,
    }
}

/// How a key check's tiny request went, in a sentence: Ok when the key works (a limit still means a working key), Err
/// when the key or the provider is the trouble.
pub fn key_verdict(model: &str, answer: Result<f64, Failure>) -> Result<String, String> {
    match answer {
        Ok(secs) => Ok(format!("The key works: {model} answered in {secs:.1} s.")),
        Err(f) => {
            let r = f.reason.to_lowercase();
            if r.starts_with("401")
                || r.starts_with("403")
                || r.contains("api key")
                || r.contains("api_key")
            {
                Err(format!("The key was refused ({}).", f.reason))
            } else if f.kind == FailKind::Busy
                && (r.starts_with("429") || r.contains("rate limit") || r.contains("quota"))
            {
                Ok(format!(
                    "The key works, but it is at its limit now ({}).",
                    f.reason
                ))
            } else if f.kind == FailKind::Down {
                Err(f.reason)
            } else {
                Err(format!("{model} did not answer ({}).", f.reason))
            }
        }
    }
}

/// One tiny real request with the key (a few tokens): a model list alone does not prove a key, since some providers
/// (NVIDIA) show their list to anyone.
fn tiny_call(ep: &Endpoint, model: &str) -> Result<f64, Failure> {
    let start = std::time::Instant::now();
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": "Say OK." }],
        "max_tokens": 8,
        "stream": false,
    });
    let res = send(ep, "/chat/completions", &body, Duration::from_secs(45))?;
    json_answer(ep, res)?;
    Ok(start.elapsed().as_secs_f64())
}

/// The order a key check tries listed models in: names that say they chat (instruct, chat, nemotron, llama) before
/// the rest, code-completion and base models (starcoder, base, embed) last; otherwise as listed.
pub fn key_check_order(mut names: Vec<String>) -> Vec<String> {
    let rank = |n: &str| {
        let n = n.to_lowercase();
        if ["starcoder", "-base", "embed", "reward", "guard", "-code-"]
            .iter()
            .any(|w| n.contains(w))
        {
            2
        } else if n.contains("vision") {
            1
        } else if ["instruct", "chat", "nemotron", "llama"]
            .iter()
            .any(|w| n.contains(w))
        {
            0
        } else {
            1
        }
    };
    names.sort_by_key(|n| rank(n));
    names
}

/// A failure that says the model is gone, does not chat or first wants its licence agreed to (Cloudflare's Llama 3.2
/// Vision answers 403 "Model Agreement ... submit the prompt 'agree'"), or is only reached another way (Google lists
/// antigravity-preview, which answers 400 "This model only supports Interactions API."); none says the key is bad.
fn model_missing(f: &Failure) -> bool {
    let r = f.reason.to_lowercase();
    r.starts_with("404")
        || r.contains("not found")
        || r.contains("does not exist")
        || r.contains("model agreement")
        || (r.starts_with("400")
            && (r.contains("only supports")
                || r.contains("not supported")
                || r.contains("unsupported")))
}

/// The model a provider's key is best checked with when no model is chosen: the one Jagnar itself uses there
/// (Gemini Flash-Lite at Google AI Studio, which reads the screen), when the provider lists it.
fn key_check_first(ep: &Endpoint, mut names: Vec<String>) -> Vec<String> {
    let google = ep.id == "gemini" || ep.url.contains("generativelanguage.googleapis.com");
    if google
        && let Some(i) = names
            .iter()
            .position(|n| n == crate::screen_loop::LOOK_MODEL)
    {
        let m = names.remove(i);
        names.insert(0, m);
    }
    names
}

/// Checks a provider's key and says so in a sentence. OpenRouter also tells how many free requests are left today.
/// With a key, other providers get one tiny real request (with `model`, else the first chat model they list).
pub fn check_key(ep: &Endpoint, model: Option<&str>) -> Result<String, String> {
    ep.check()?;
    let has_key = ep.key.as_deref().is_some_and(|k| !k.is_empty());
    if ep.kind == Kind::Openai && has_key {
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            return key_verdict(m, tiny_call(ep, m));
        }
        // No model chosen: the listed models most likely to chat first; a model that is gone or does not chat
        // (NVIDIA lists code-completion models such as starcoder2, 404 at /chat/completions) hands on to the next.
        let names = key_check_first(
            ep,
            key_check_order(list_models(ep, true)?.into_iter().map(|m| m.name).collect()),
        );
        let mut last = None;
        for name in names.iter().take(3) {
            let answer = tiny_call(ep, name);
            if answer.as_ref().is_err_and(model_missing) {
                last = Some((name.clone(), answer));
                continue;
            }
            return key_verdict(name, answer);
        }
        return match last {
            Some((name, answer)) => key_verdict(&name, answer),
            None => Err(format!("{} offers no models to try the key with.", ep.id)),
        };
    }
    if ep.kind == Kind::Openai && !ep.is_local() {
        return Err("No key saved.".into());
    }
    if ep.kind == Kind::Openrouter {
        if ep.key.as_deref().is_none_or(str::is_empty) {
            return Err("Save the key first.".into());
        }
        let v = get(ep, "/key")?;
        let d = &v["data"];
        let mut out = String::from("The key works.");
        let free = &d["free_model_daily_requests"];
        if let (Some(left), Some(limit)) = (free["remaining"].as_i64(), free["limit"].as_i64()) {
            out.push_str(&format!(" Free requests left today: {left} of {limit}."));
        }
        if d["is_free_tier"].as_bool() == Some(true) {
            out.push_str(
                " No credit bought yet: 50 free requests a day (1,000 after buying $10 once).",
            );
        }
        return Ok(out);
    }
    let n = list_models(ep, true)?.len();
    Ok(format!(
        "It answers: {n} model{} offered.",
        if n == 1 { "" } else { "s" }
    ))
}

/// Downloads a model into Ollama, telling progress as it goes (status, bytes done, bytes in all).
pub fn ollama_pull(
    ep: &Endpoint,
    model: &str,
    mut progress: impl FnMut(&str, u64, u64),
) -> Result<(), String> {
    ep.check()?;
    if ep.kind != Kind::Ollama {
        return Err("Only Ollama downloads models.".into());
    }
    let ok = !model.is_empty()
        && model.len() <= 100
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/".contains(c));
    if !ok {
        return Err(format!("{model} is not a model name."));
    }
    let url = format!("{}/api/pull", ep.base());
    let mut res = http(Duration::from_secs(6 * 3600))
        .post(&url)
        .header("Content-Type", "application/json")
        .send(json!({"model": model, "stream": true}).to_string())
        .map_err(|e| format!("Ollama could not be reached: {e}"))?;
    let status = res.status().as_u16();
    let reader = std::io::BufReader::new(res.body_mut().as_reader());
    use std::io::BufRead;
    let mut last = String::new();
    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(e) = error_text(&v) {
            return Err(e);
        }
        last = v["status"].as_str().unwrap_or("").to_string();
        progress(
            &last,
            v["completed"].as_u64().unwrap_or(0),
            v["total"].as_u64().unwrap_or(0),
        );
    }
    if !(200..300).contains(&status) {
        return Err(format!("Ollama answered {status}."));
    }
    if last != "success" {
        return Err(format!("The download stopped ({last})."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A local server streaming `events` server-sent lines, `gap` apart, after the answer's start.
    fn slow_stream(events: usize, gap: Duration) -> Endpoint {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = [0u8; 65536];
            let _ = c.read(&mut buf);
            let _ = c.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
            );
            for _ in 0..events {
                let _ = c.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n");
                let _ = c.flush();
                std::thread::sleep(gap);
            }
            let _ = c.write_all(b"data: [DONE]\n\n");
            std::thread::sleep(Duration::from_secs(5));
        });
        Endpoint {
            id: "fake".into(),
            kind: Kind::Openai,
            url: format!("http://127.0.0.1:{port}"),
            key: None,
            paid: false,
        }
    }

    /// The voice waits for a model that keeps writing, however long, and leaves one that goes quiet (owner
    /// 2026-12-21: 20 s of silence, not 20 s in all).
    #[test]
    fn silence_ends_the_wait_not_length() {
        let body = json!({"model": "x", "messages": [], "stream": true});
        let idle = Some(Duration::from_millis(800));
        let writing = slow_stream(5, Duration::from_millis(400));
        let v = streamed_idle(
            &writing,
            "/chat/completions",
            &body,
            Duration::from_secs(30),
            idle,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(v["choices"][0]["message"]["content"], "aaaaa");
        let quiet = slow_stream(1, Duration::from_secs(4));
        let started = std::time::Instant::now();
        let f = streamed_idle(
            &quiet,
            "/chat/completions",
            &body,
            Duration::from_secs(30),
            idle,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(f.kind, FailKind::Busy);
        assert!(f.reason.contains("too slow: no word for"), "{}", f.reason);
    }

    /// A local model reads the screen quickly only when loaded and (nearly) all on the graphics card.
    #[test]
    fn a_model_on_the_card_is_seen() {
        let ps = json!({"models": [
            {"name": "qwen3:4b", "model": "qwen3:4b", "size": 4_000_000_000u64, "size_vram": 4_000_000_000u64},
            {"name": "qwen2.5-coder:3b", "model": "qwen2.5-coder:3b", "size": 3_000_000_000u64, "size_vram": 900_000_000u64}
        ]});
        assert!(on_card(&ps, "qwen3:4b"));
        assert!(!on_card(&ps, "qwen2.5-coder:3b"));
        assert!(!on_card(&ps, "llama3:8b"));
        assert!(!on_card(&json!({}), "qwen3:4b"));
    }

    /// The key check says plainly whether the key works: a refused key fails, a limit still counts as a working key.
    #[test]
    fn key_check_words() {
        let m = "meta/llama-3.1-8b-instruct";
        assert_eq!(
            key_verdict(m, Ok(0.84)).unwrap(),
            format!("The key works: {m} answered in 0.8 s.")
        );
        let refused = key_verdict(m, Err(classify(401, "Unauthorized"))).unwrap_err();
        assert!(refused.starts_with("The key was refused"), "{refused}");
        let forbidden = key_verdict(m, Err(classify(403, "Forbidden"))).unwrap_err();
        assert!(forbidden.starts_with("The key was refused"), "{forbidden}");
        let limit = key_verdict(m, Err(classify(429, "Too Many Requests"))).unwrap();
        assert!(limit.contains("at its limit"), "{limit}");
        let down = key_verdict(
            m,
            Err(fail(FailKind::Down, "nvidia could not be reached: timeout")),
        )
        .unwrap_err();
        assert!(down.contains("could not be reached"), "{down}");
        let gone = key_verdict(m, Err(classify(404, "model not found"))).unwrap_err();
        assert!(gone.contains("did not answer"), "{gone}");
    }

    /// A key check tries chat models first: NVIDIA lists starcoder2 first (alphabetically), which 404s on chat.
    #[test]
    fn key_check_tries_chat_models_first() {
        let names = [
            "bigcode/starcoder2-15b",
            "google/gemma-2-9b",
            "meta/llama-3.1-8b-instruct",
            "nvidia/embed-qa-4",
        ];
        let order = key_check_order(names.iter().map(|s| s.to_string()).collect());
        assert_eq!(
            order,
            [
                "meta/llama-3.1-8b-instruct",
                "google/gemma-2-9b",
                "bigcode/starcoder2-15b",
                "nvidia/embed-qa-4"
            ]
        );
        assert!(model_missing(&classify(404, "404 page not found")));
        assert!(!model_missing(&classify(401, "Unauthorized")));
        // Cloudflare lists Llama 3.2 Vision, which wants its licence agreed to first: a text model goes before it,
        // and its refusal hands on to the next model instead of calling the key refused.
        let cf = [
            "@cf/meta/llama-3.2-11b-vision-instruct",
            "@cf/meta/llama-3.1-8b-instruct",
        ];
        assert_eq!(
            key_check_order(cf.iter().map(|s| s.to_string()).collect()),
            [
                "@cf/meta/llama-3.1-8b-instruct",
                "@cf/meta/llama-3.2-11b-vision-instruct"
            ]
        );
        assert!(model_missing(&classify(
            403,
            r#"{"errors":[{"message":"AiError: Model Agreement: Prior to using this model, you must submit the prompt 'agree'."}]}"#
        )));
        // Google lists antigravity-preview first by name; it only answers through another API (400): the next model is
        // tried, and Gemini Flash-Lite (the screen reader) is tried first when listed.
        assert!(model_missing(&classify(
            400,
            r#"[{ "error": { "code": 400, "message": "This model only supports Interactions API.", "status": "INVALID_ARGUMENT" } }]"#
        )));
        assert!(!model_missing(&classify(
            400,
            "API key not valid. Please pass a valid API key."
        )));
        let google = Endpoint {
            id: "gemini".into(),
            kind: Kind::Openai,
            url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            key: None,
            paid: false,
        };
        let listed = [
            "models/antigravity-preview-05-2026",
            "models/gemini-2.5-pro",
            crate::screen_loop::LOOK_MODEL,
        ];
        let order = key_check_first(
            &google,
            key_check_order(listed.iter().map(|s| s.to_string()).collect()),
        );
        assert_eq!(order[0], crate::screen_loop::LOOK_MODEL);
    }

    /// A provider that needs a key says so without asking it anything.
    #[test]
    fn key_check_without_a_key() {
        let ep = Endpoint {
            id: "nvidia".into(),
            kind: Kind::Openai,
            url: "https://integrate.api.nvidia.com/v1".into(),
            key: None,
            paid: false,
        };
        assert_eq!(check_key(&ep, None).unwrap_err(), "No key saved.");
    }

    /// Groq, NVIDIA NIM and Gemini connect directly (owner 2026-12-02); their free tiers mark the right models free.
    #[test]
    fn direct_free_providers_mark_what_their_free_tier_covers() {
        assert!(free_tier(
            "https://api.groq.com/openai/v1",
            "openai/gpt-oss-120b"
        ));
        assert!(free_tier(
            "https://integrate.api.nvidia.com/v1",
            "deepseek-ai/deepseek-v4-pro"
        ));
        let g = "https://generativelanguage.googleapis.com/v1beta/openai";
        assert!(free_tier(g, "models/gemini-3.8-flash"));
        assert!(free_tier(g, "models/gemini-3.5-flash-lite"));
        assert!(free_tier(g, "models/gemma-4-31b-it"));
        assert!(!free_tier(g, "models/gemini-3.1-pro-preview"));
        assert!(!free_tier(g, "models/gemini-3.1-flash-image"));
        assert!(!free_tier(g, "models/gemini-3.8-flash-tts"));
        assert!(!free_tier("https://api.openai.com/v1", "gpt-5"));
    }

    /// Cloudflare Workers AI (PLAN-VOICE-HANDS 11): its small models are free within 10,000 neurons a day, the large
    /// ones need a paid plan; its text models are listed through its own search, not /models.
    #[test]
    fn cloudflare_free_models_and_list() {
        let cf = "https://api.cloudflare.com/client/v4/accounts/abc123/ai/v1";
        assert!(is_cloudflare(cf));
        assert!(!is_cloudflare(
            "https://api.cloudflare.com/client/v4/accounts/abc123"
        ));
        assert!(free_tier(cf, "@cf/meta/llama-3.1-8b-instruct-fp8-fast"));
        assert!(free_tier(cf, "@cf/zai-org/glm-4.7-flash"));
        assert!(!free_tier(cf, "@cf/moonshotai/kimi-k2.6"));
        assert!(!free_tier(cf, "@cf/zai-org/glm-5.1"));
        assert!(!free_tier(cf, "@cf/deepseek-ai/deepseek-v4-flash"));
        assert_eq!(
            cloudflare_models_url(cf).as_deref(),
            Some(
                "https://api.cloudflare.com/client/v4/accounts/abc123/ai/models/search?task=Text%20Generation&per_page=200"
            )
        );
        assert_eq!(
            cloudflare_models_url("https://api.groq.com/openai/v1"),
            None
        );
        let saved = |url: &str| {
            let v = json!({ "brain": { "providers": [ { "id": "cloudflare", "url": url } ] } });
            cloudflare_saved_url(v.as_object().unwrap())
        };
        assert_eq!(saved(cf), cf);
        assert_eq!(
            saved("https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/v1"),
            ""
        );
        assert_eq!(cloudflare_saved_url(&serde_json::Map::new()), "");
        let found = json!({ "result": [
            { "name": "@cf/qwen/qwen3-30b-a3b-fp8", "properties": [
                { "property_id": "context_window", "value": "32768" },
                { "property_id": "function_calling", "value": "true" } ] },
            { "name": "@cf/meta/llama-3.1-8b-instruct-fp8-fast", "properties": [] } ] });
        let v = cloudflare_models(&found);
        assert_eq!(v["data"][0]["id"], "@cf/qwen/qwen3-30b-a3b-fp8");
        assert_eq!(v["data"][0]["context_length"], 32768);
        assert_eq!(v["data"][0]["supported_parameters"][0], "tools");
        assert_eq!(v["data"][1]["context_length"], 0);
    }

    fn limited() -> Failure {
        classify(429, "Resource has been exhausted (e.g. check quota).")
    }

    /// PLAN-ASSISTANT 2: the first key at its limit, the second answers and is remembered.
    #[test]
    fn a_key_at_its_limit_hands_the_request_to_the_next() {
        let keys: Vec<String> = ["k1", "k2", "k3"].map(String::from).to_vec();
        let mut asked = Vec::new();
        let (a, used) = rotate(&keys, 0, Err::<String, _>(limited()), |k| {
            asked.push(k.to_string());
            Ok(format!("answer by {k}"))
        });
        assert_eq!(a.unwrap(), "answer by k2");
        assert_eq!(used, Some(1));
        assert_eq!(asked, ["k2"]);
        // Starting from the remembered third key, round to the first.
        let (a, used) = rotate(&keys, 2, Err::<String, _>(limited()), |k| {
            if k == "k1" {
                Ok("by k1".into())
            } else {
                Err(limited())
            }
        });
        assert_eq!(a.unwrap(), "by k1");
        assert_eq!(used, Some(0));
    }

    #[test]
    fn a_refused_key_hands_over_but_other_failures_do_not() {
        let keys: Vec<String> = ["k1", "k2"].map(String::from).to_vec();
        let refused = classify(400, "API key not valid. Please pass a valid API key.");
        let (a, used) = rotate(&keys, 0, Err::<String, _>(refused), |_| Ok("k2".into()));
        assert_eq!((a.unwrap().as_str(), used), ("k2", Some(1)));
        let mut asked = 0;
        let (a, used) = rotate(
            &keys,
            0,
            Err::<String, _>(classify(404, "model not found")),
            |_| {
                asked += 1;
                Ok("k2".into())
            },
        );
        assert!(a.is_err());
        assert_eq!((asked, used), (0, None));
        // The first key answers: nothing else is asked.
        let (a, used) = rotate(&keys, 0, Ok::<_, Failure>("k1".to_string()), |_| {
            panic!("asked")
        });
        assert_eq!((a.unwrap().as_str(), used), ("k1", None));
    }

    #[test]
    fn every_key_at_its_limit_gives_the_last_failure() {
        let keys: Vec<String> = ["k1", "k2"].map(String::from).to_vec();
        let (a, used) = rotate(&keys, 0, Err::<String, _>(limited()), |_| Err(limited()));
        assert!(a.unwrap_err().reason.starts_with("429"));
        assert_eq!(used, None);
        // One key only: its answer as it is.
        let (a, used) = rotate(&keys[..1], 0, Err::<String, _>(limited()), |_| {
            panic!("asked")
        });
        assert!(a.is_err() && used.is_none());
    }

    const KNOWN: &[&str] = &["Read", "Edit", "Bash"];

    #[test]
    fn leaves_out_models_that_do_not_chat() {
        assert!(chat_model(&json!({"id": "antigravity/claude-sonnet-4-6"})));
        assert!(chat_model(
            &json!({"id": "x", "capabilities": ["chat", "tools"]})
        ));
        assert!(!chat_model(
            &json!({"id": "aihorde/AAM XL", "type": "image"})
        ));
        assert!(!chat_model(&json!({"id": "e5", "type": "embedding"})));
        assert!(!chat_model(
            &json!({"id": "flux", "capabilities": ["image"]})
        ));
    }

    #[test]
    fn finds_tool_calls_written_as_text() {
        let (rest, calls) = calls_in_text(
            "Let me look.\n```json\n{\"name\": \"Read\", \"arguments\": {\"file_path\": \"a.txt\"}}\n```",
            KNOWN,
        );
        assert_eq!(rest, "Let me look.");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "Read");
        assert_eq!(calls[0].input["file_path"], "a.txt");

        let (_, calls) = calls_in_text(
            "<tool_call>{\"name\":\"Bash\",\"parameters\":{\"command\":\"ls\"}}</tool_call>",
            KNOWN,
        );
        assert_eq!(calls[0].input["command"], "ls");

        // Unknown tools and plain JSON in an answer stay text.
        let text = "The config is {\"name\": \"app\"} and {\"a\": 1}. Ünïcode ok.";
        let (rest, calls) = calls_in_text(text, KNOWN);
        assert!(calls.is_empty());
        assert_eq!(rest, text);

        // A call to a tool that does not exist is still a call (refused later), not the answer.
        let (_, calls) = calls_in_text(
            "{\"name\": \"Append\", \"arguments\": {\"file_path\": \"notes.txt\", \"content\": \"x\"}}",
            KNOWN,
        );
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "Append");
    }

    /// o1 (Mac drive): the free daily limit said plainly, and a reason shared by several models said once.
    #[test]
    fn says_the_daily_limit_plainly_and_once() {
        let f = classify(
            429,
            "Rate limit exceeded: free-models-per-day. Add 10 credits to unlock 1000 free model requests per day",
        );
        assert_eq!(f.kind, FailKind::Busy);
        assert_eq!(f.reason, DAILY_LIMIT);
        let problems = vec![
            format!("openrouter/a:free: {DAILY_LIMIT}"),
            format!("openrouter/b:free: {DAILY_LIMIT}"),
            "ollama/c: 500: boom".to_string(),
        ];
        assert_eq!(
            grouped(&problems),
            format!("openrouter/a:free, openrouter/b:free: {DAILY_LIMIT} · ollama/c: 500: boom")
        );
    }

    #[test]
    fn sorts_failures() {
        assert_eq!(classify(429, "slow down").kind, FailKind::Busy);
        assert_eq!(classify(503, "x").kind, FailKind::Busy);
        assert_eq!(classify(500, "x").kind, FailKind::Busy);
        assert_eq!(
            classify(400, "model does not support tools").kind,
            FailKind::Unusable
        );
        assert_eq!(classify(402, "no credits").kind, FailKind::Unusable);
        assert_eq!(classify(404, "not found").kind, FailKind::Unusable);
    }

    #[test]
    fn checks_endpoints() {
        let ep = |url: &str, key: Option<&str>| Endpoint {
            id: "x".into(),
            kind: Kind::Openai,
            url: url.into(),
            key: key.map(str::to_string),
            paid: false,
        };
        assert!(ep("http://127.0.0.1:11434", None).check().is_ok());
        assert!(ep("http://localhost:20128/v1", Some("k")).check().is_ok());
        assert!(
            ep("https://openrouter.ai/api/v1", Some("k"))
                .check()
                .is_ok()
        );
        assert!(ep("http://192.168.1.5:11434", None).check().is_ok());
        assert!(ep("http://example.com/v1", Some("k")).check().is_err());
        assert!(ep("ftp://x", None).check().is_err());
        assert!(ep("http://127.0.0.1:11434", None).is_local());
        assert!(ep("http://[::1]:8080/v1", None).is_local());
        assert!(!ep("http://192.168.1.5:11434", None).is_local());
    }

    #[test]
    fn converts_tool_calls_for_ollama() {
        let m = vec![json!({"role": "assistant", "content": "", "tool_calls": [
            {"id": "c1", "type": "function", "function": {"name": "Read", "arguments": "{\"file_path\":\"a\"}"}}
        ]})];
        let o = to_ollama(&m);
        assert_eq!(
            o[0]["tool_calls"][0]["function"]["arguments"]["file_path"],
            "a"
        );
    }
}
