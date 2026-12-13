//! O3 part 2: Jagnar's compression for Claude Code (and any agent that speaks the Anthropic Messages API). A small
//! HTTP proxy on 127.0.0.1, started the first time a session needs it and ending with the process that started it (so
//! a closed terminal can never break other sessions, unlike a separate proxy). A session gets its address in
//! `ANTHROPIC_BASE_URL`; the real address (the provider, or the user's own proxy) is part of the path, so one proxy
//! serves every session. `POST /v1/messages` (and `count_tokens`) have their `tool_result` blocks compressed by
//! [`crate::compress`]; everything else, and every answer, passes through unchanged and streamed as it comes.
//!
//! Compression is deterministic, so the same conversation always reaches the provider as the same bytes and its prompt
//! cache keeps hitting from request to request.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

/// The default upstream: Anthropic's API.
pub const ANTHROPIC: &str = "https://api.anthropic.com";

static PORT: OnceLock<Option<u16>> = OnceLock::new();

/// The address to give a session (as `ANTHROPIC_BASE_URL`) so its requests go through the compression to `upstream`.
/// Starts the proxy on first use; None when it could not start (the session then goes direct).
pub fn base_url(data_dir: &Path, upstream: &str) -> Option<String> {
    let port = (*PORT.get_or_init(|| start(data_dir.to_path_buf()).ok()))?;
    Some(format!(
        "http://127.0.0.1:{port}/u/{}",
        hex(upstream.trim_end_matches('/'))
    ))
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// Where a request goes: the upstream from the path, and the rest of the path. Only http(s) upstreams are taken.
fn route(target: &str) -> Option<(String, String)> {
    let rest = target.strip_prefix("/u/")?;
    let (code, path) = rest.split_once('/').unwrap_or((rest, ""));
    let upstream = unhex(code)?;
    if !(upstream.starts_with("https://") || upstream.starts_with("http://")) {
        return None;
    }
    Some((upstream, format!("/{path}")))
}

fn start(data_dir: PathBuf) -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::Builder::new()
        .name("compress-proxy".into())
        .spawn(move || accept(listener, data_dir))?;
    Ok(port)
}

/// Serves every connection to `listener`, each on its own thread.
fn accept(listener: TcpListener, data_dir: PathBuf) {
    for conn in listener.incoming().flatten() {
        let dir = data_dir.clone();
        let _ = std::thread::Builder::new()
            .name("compress-proxy-conn".into())
            .spawn(move || {
                let _ = serve(conn, &dir);
            });
    }
}

/// Measuring only (tests): requests are logged but sent as they came, to measure another compressor behind the same
/// log.
#[cfg(test)]
static MEASURE_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One client connection, request after request (keep-alive).
fn serve(conn: TcpStream, data_dir: &Path) -> std::io::Result<()> {
    let mut out = conn.try_clone()?;
    let mut input = BufReader::new(conn);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut parts = line.split_whitespace();
        let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
            return Ok(());
        };
        let (method, target) = (method.to_string(), target.to_string());
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let mut h = String::new();
            if input.read_line(&mut h)? == 0 {
                return Ok(());
            }
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let header = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        let mut body = Vec::new();
        if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
            read_chunked(&mut input, &mut body)?;
        } else if let Some(n) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
            body.resize(n, 0);
            input.read_exact(&mut body)?;
        }
        let close = header("connection").is_some_and(|v| v.eq_ignore_ascii_case("close"));
        let Some((upstream, path)) = route(&target) else {
            write_simple(&mut out, 400, "Not a Jagnar compression address.")?;
            return Ok(());
        };
        let mut usage = None;
        if method == "POST" && path.starts_with("/v1/messages") {
            let before = body.len();
            let (rewritten, read, pictures) = rewrite_read(&body, data_dir);
            body = rewritten;
            // count_tokens is a question about a request, not a request: not logged.
            if !path.starts_with("/v1/messages/count_tokens")
                && let Some(v) = read
            {
                let mut r = crate::compress_usage::Request::of(&v, before, body.len());
                r.images_shrunk = pictures.shrunk;
                r.pixels_saved = pictures.pixels_saved;
                usage = Some(r);
            }
        }
        let mut scan = crate::compress_usage::Scan::default();
        let status = forward(
            &agent,
            &mut out,
            &method,
            &format!("{upstream}{path}"),
            &headers,
            body,
            &mut scan,
        );
        if let Some(r) = usage {
            let mut counts = scan.finish();
            counts.status = *status.as_ref().unwrap_or(&0);
            crate::compress_usage::record(data_dir, crate::store::now(), &r, &counts);
        }
        status?;
        if close {
            return Ok(());
        }
    }
}

fn read_chunked(input: &mut impl BufRead, body: &mut Vec<u8>) -> std::io::Result<()> {
    loop {
        let mut size = String::new();
        input.read_line(&mut size)?;
        let n =
            usize::from_str_radix(size.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
        if n == 0 {
            let mut end = String::new();
            input.read_line(&mut end)?;
            return Ok(());
        }
        let start = body.len();
        body.resize(start + n, 0);
        input.read_exact(&mut body[start..])?;
        let mut crlf = [0u8; 2];
        input.read_exact(&mut crlf)?;
    }
}

fn write_simple(out: &mut impl Write, status: u16, text: &str) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status} X\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    )?;
    out.flush()
}

/// Sends the request on and streams the answer back as it comes (server-sent events included), chunked; `scan` sees
/// every answer byte on the way (the usage log). Answers the status sent back.
fn forward(
    agent: &ureq::Agent,
    out: &mut impl Write,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Vec<u8>,
    scan: &mut crate::compress_usage::Scan,
) -> std::io::Result<u16> {
    const HOP: [&str; 6] = [
        "host",
        "content-length",
        "connection",
        "transfer-encoding",
        "accept-encoding",
        "keep-alive",
    ];
    let mut req = ureq::http::Request::builder().method(method).uri(url);
    for (k, v) in headers {
        if !HOP.iter().any(|h| k.eq_ignore_ascii_case(h)) {
            req = req.header(k, v);
        }
    }
    req = req.header("accept-encoding", "identity");
    let Ok(req) = req.body(body) else {
        return write_simple(out, 400, "The request could not be passed on.").map(|_| 400);
    };
    let resp = match agent.run(req) {
        Ok(r) => r,
        Err(e) => {
            return write_simple(
                out,
                502,
                &format!("Jagnar's compression proxy could not reach {url}: {e}"),
            )
            .map(|_| 502);
        }
    };
    let status = resp.status();
    write!(
        out,
        "HTTP/1.1 {} {}\r\n",
        status.as_u16(),
        status.canonical_reason().unwrap_or("")
    )?;
    for (k, v) in resp.headers() {
        let name = k.as_str();
        if [
            "content-length",
            "transfer-encoding",
            "connection",
            "content-encoding",
        ]
        .contains(&name)
        {
            continue;
        }
        out.write_all(name.as_bytes())?;
        out.write_all(b": ")?;
        out.write_all(v.as_bytes())?;
        out.write_all(b"\r\n")?;
    }
    out.write_all(b"transfer-encoding: chunked\r\nconnection: keep-alive\r\n\r\n")?;
    out.flush()?;
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        scan.feed(&buf[..n]);
        write!(out, "{n:x}\r\n")?;
        out.write_all(&buf[..n])?;
        out.write_all(b"\r\n")?;
        out.flush()?;
    }
    out.write_all(b"0\r\n\r\n")?;
    out.flush()?;
    Ok(status.as_u16())
}

/// A Messages request with its tool results compressed (originals kept for `jagnar_retrieve`). Anything that is not
/// such a request is sent on as it came.
pub fn rewrite(body: &[u8], data_dir: &Path) -> Vec<u8> {
    rewrite_read(body, data_dir).0
}

/// [`rewrite`], also answering the request as read (after compression), when it was JSON, and what shrinking its
/// pictures did.
fn rewrite_read(body: &[u8], data_dir: &Path) -> (Vec<u8>, Option<Value>, ShrinkStats) {
    let Ok(mut v) = serde_json::from_slice::<Value>(body) else {
        return (body.to_vec(), None, ShrinkStats::default());
    };
    #[cfg(test)]
    if MEASURE_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
        return (body.to_vec(), Some(v), ShrinkStats::default());
    }
    let store = crate::compress::Store::new(data_dir);
    let tools = compact_tools(&mut v);
    let pictures = shrink_images(&mut v);
    if !(compress_messages(&mut v, Some(&store)) | tools | (pictures.shrunk > 0)) {
        return (body.to_vec(), Some(v), pictures);
    }
    match serde_json::to_vec(&v) {
        Ok(b) => (b, Some(v), pictures),
        Err(_) => (body.to_vec(), None, ShrinkStats::default()),
    }
}

/// The longest side a picture keeps going to the provider; longer ones are scaled down to it.
pub const MAX_IMAGE_SIDE: u32 = 1200;
/// JPEG pictures are written again at this fixed quality.
const JPEG_QUALITY: u8 = 85;
/// Results kept by the picture's hash; past this many the table starts over.
const SHRUNK_KEPT: usize = 64;
/// A picture that decodes to more than this many bytes is left alone (never decoded).
const DECODE_LIMIT: u64 = 256 * 1024 * 1024;

/// What shrinking pictures did to one request.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShrinkStats {
    pub shrunk: usize,
    pub pixels_saved: u64,
}

/// One picture's result: the new base64 data and the pixels saved, or None when it is left as it is.
type Shrunk = Option<(String, u64)>;

fn shrunk_cache() -> &'static std::sync::Mutex<HashMap<[u8; 32], Shrunk>> {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<[u8; 32], Shrunk>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Scales a PNG or JPEG down to [`MAX_IMAGE_SIDE`] on its longest side. A pure function of the bytes (fixed filter,
/// fixed encoder settings, nothing that varies), so the same picture is the same bytes in every request. None when
/// it is not over the cap, is another type, or cannot be decoded.
fn shrink_bytes(media: &str, bytes: &[u8]) -> Option<(Vec<u8>, u64)> {
    use image::{ImageFormat, ImageReader, Limits};
    let format = match media {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        _ => return None,
    };
    let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODE_LIMIT);
    reader.limits(limits);
    let (w, h) = reader.into_dimensions().ok()?;
    if w.max(h) <= MAX_IMAGE_SIDE {
        return None;
    }
    let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODE_LIMIT);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let scale = f64::from(MAX_IMAGE_SIDE) / f64::from(w.max(h));
    let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
    let (nw, nh) = if w >= h {
        (MAX_IMAGE_SIDE, side(h))
    } else {
        (side(w), MAX_IMAGE_SIDE)
    };
    let small = img.resize_exact(nw, nh, image::imageops::FilterType::Lanczos3);
    let mut out = Vec::new();
    match format {
        ImageFormat::Png => small
            .write_with_encoder(image::codecs::png::PngEncoder::new_with_quality(
                &mut out,
                image::codecs::png::CompressionType::Default,
                image::codecs::png::FilterType::Adaptive,
            ))
            .ok()?,
        _ => small
            .to_rgb8()
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut out,
                JPEG_QUALITY,
            ))
            .ok()?,
    }
    let saved = (u64::from(w) * u64::from(h)).saturating_sub(u64::from(nw) * u64::from(nh));
    Some((out, saved))
}

/// One image block's base64 source, rewritten when its picture is over the cap.
fn shrink_block(block: &mut Value, stats: &mut ShrinkStats) {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let src = &mut block["source"];
    if src["type"] != "base64" {
        return;
    }
    let (Some(media), Some(data)) = (src["media_type"].as_str(), src["data"].as_str()) else {
        return;
    };
    let key: [u8; 32] = Sha256::new()
        .chain_update(media.as_bytes())
        .chain_update([0])
        .chain_update(data.as_bytes())
        .finalize()
        .into();
    let cached = shrunk_cache()
        .lock()
        .ok()
        .and_then(|c| c.get(&key).cloned());
    let result = match cached {
        Some(r) => r,
        None => {
            let b64 = base64::engine::general_purpose::STANDARD;
            let r = b64
                .decode(data)
                .ok()
                .and_then(|bytes| shrink_bytes(media, &bytes))
                .map(|(out, saved)| (b64.encode(out), saved));
            if let Ok(mut c) = shrunk_cache().lock() {
                if c.len() >= SHRUNK_KEPT {
                    c.clear();
                }
                c.insert(key, r.clone());
            }
            r
        }
    };
    if let Some((new, saved)) = result {
        src["data"] = Value::String(new);
        stats.shrunk += 1;
        stats.pixels_saved += saved;
    }
}

/// Shrinks every over-cap picture in the request's messages (pasted into a user message or inside a tool result).
pub fn shrink_images(v: &mut Value) -> ShrinkStats {
    let mut stats = ShrinkStats::default();
    let Some(messages) = v.get_mut("messages").and_then(Value::as_array_mut) else {
        return stats;
    };
    for m in messages {
        let Some(blocks) = m.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        for block in blocks {
            if block["type"] == "image" {
                shrink_block(block, &mut stats);
            } else if block["type"] == "tool_result"
                && let Some(parts) = block.get_mut("content").and_then(Value::as_array_mut)
            {
                for p in parts.iter_mut().filter(|p| p["type"] == "image") {
                    shrink_block(p, &mut stats);
                }
            }
        }
    }
    stats
}

/// JSON Schema keys that are machine metadata only (which draft, an id, a comment for people). Dropping them changes
/// neither which inputs are valid nor what the model learns about a tool; titles, examples and descriptions stay.
const SCHEMA_META: [&str; 3] = ["$schema", "$id", "$comment"];

/// Drops [`SCHEMA_META`] from the request's tool definitions (each tool's `input_schema`, nested schemas too); says
/// whether anything changed. Deterministic, so the tools part of the prompt cache keeps hitting.
pub fn compact_tools(v: &mut Value) -> bool {
    let mut changed = false;
    for tool in v
        .get_mut("tools")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(schema) = tool.get_mut("input_schema") {
            changed |= compact_schema(schema);
        }
    }
    changed
}

/// One schema: its own metadata keys dropped, then only the keywords that hold schemas are walked (property names,
/// enum and default values are data and never touched).
fn compact_schema(s: &mut Value) -> bool {
    let Some(obj) = s.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    for k in SCHEMA_META {
        changed |= obj.remove(k).is_some();
    }
    for (k, child) in obj.iter_mut() {
        match k.as_str() {
            "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas" => {
                for sub in child
                    .as_object_mut()
                    .into_iter()
                    .flat_map(|m| m.values_mut())
                {
                    changed |= compact_schema(sub);
                }
            }
            "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                for sub in child.as_array_mut().into_iter().flatten() {
                    changed |= compact_schema(sub);
                }
            }
            "items"
            | "additionalProperties"
            | "not"
            | "if"
            | "then"
            | "else"
            | "contains"
            | "propertyNames"
            | "additionalItems"
            | "unevaluatedItems"
            | "unevaluatedProperties" => {
                if let Some(list) = child.as_array_mut() {
                    for sub in list {
                        changed |= compact_schema(sub);
                    }
                } else {
                    changed |= compact_schema(child);
                }
            }
            _ => {}
        }
    }
    changed
}

/// A tool result's text when it is plain text (a string, or one text part); None for images and mixed parts.
fn plain_text(content: &Value) -> Option<&str> {
    if let Some(t) = content.as_str() {
        return Some(t);
    }
    match content.as_array().map(Vec::as_slice) {
        Some([p]) if p["type"] == "text" => p["text"].as_str(),
        _ => None,
    }
}

/// Where an earlier result came from, for the line that stands in for its repeat.
fn source_of(tool: &str, command: &str, path: &str) -> String {
    let clip = |s: &str| {
        let s = s.trim();
        if s.chars().count() > 100 {
            format!("{}...", s.chars().take(100).collect::<String>())
        } else {
            s.to_string()
        }
    };
    let tool = if tool.is_empty() { "tool" } else { tool };
    if !command.trim().is_empty() {
        format!("{tool} `{}`", clip(command))
    } else if !path.is_empty() {
        format!("{tool} of {path}")
    } else {
        tool.to_string()
    }
}

/// Compresses the `tool_result` blocks of a Messages request in place; says whether anything changed.
///
/// Cross-turn repeats: a command or search output identical, character for character, to an earlier result in the
/// same request is sent once; the later copy becomes one line pointing at the earlier one, which is still in the
/// conversation above it. Decided on this request's messages alone, so a repeat is only ever shortened while its
/// first copy is there. Code read from files is never shortened this way (the agent edits by its exact text).
pub fn compress_messages(v: &mut Value, store: Option<&crate::compress::Store>) -> bool {
    let Some(messages) = v.get_mut("messages").and_then(Value::as_array_mut) else {
        return false;
    };
    // Which tool each result answers, for the router (a Read keeps code whole).
    let mut tools: HashMap<String, (String, String, String)> = HashMap::new();
    for m in messages.iter() {
        for block in m["content"].as_array().into_iter().flatten() {
            if block["type"] == "tool_use"
                && let Some(id) = block["id"].as_str()
            {
                let input = &block["input"];
                tools.insert(
                    id.to_string(),
                    (
                        block["name"].as_str().unwrap_or("").to_string(),
                        input["command"].as_str().unwrap_or("").to_string(),
                        input["file_path"].as_str().unwrap_or("").to_string(),
                    ),
                );
            }
        }
    }
    let mut changed = false;
    // First copies of long outputs: (content id, length) -> where it came from.
    let mut seen: HashMap<(String, usize), String> = HashMap::new();
    let mut repeats = Repeats::default();
    for m in messages.iter_mut() {
        let Some(blocks) = m.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        for block in blocks.iter_mut() {
            if block["type"] != "tool_result" {
                continue;
            }
            let (tool, command, path) = block["tool_use_id"]
                .as_str()
                .and_then(|id| tools.get(id))
                .cloned()
                .unwrap_or_default();
            // Jagnar's own retrieval answers are what was asked for: never cut again.
            if tool.ends_with(crate::compress::RETRIEVE_TOOL) {
                continue;
            }
            let hint = crate::compress::Hint {
                tool: &tool,
                command: &command,
                path: &path,
            };
            if let Some(text) = plain_text(&block["content"])
                && text.len() >= crate::compress::MIN_CHARS
                && crate::compress::kind_of(text, &hint) != crate::compress::Kind::Code
            {
                let key = (crate::compress::id_of(text), text.len());
                if let Some(first) = seen.get(&key) {
                    block["content"] = Value::String(format!(
                        "[This output is the same, character for character, as the earlier {first} result above \
                         ({} characters); not repeated here.]",
                        text.len()
                    ));
                    changed = true;
                    continue;
                }
                seen.insert(key, source_of(&tool, &command, &path));
            }
            let label = source_of(&tool, &command, &path);
            let mut finish = |text: &str| -> Option<String> {
                let c = crate::compress::compress(text, &hint, store);
                let mut out = (c.after < c.before).then_some(c.text);
                let now = out.as_deref().unwrap_or(text);
                // Code is never the shortened side; it is still a source later output may repeat.
                let code = crate::compress::kind_of(text, &hint) == crate::compress::Kind::Code;
                if !code && let Some(folded) = repeats.fold(now) {
                    out = Some(folded);
                }
                let read = crate::compress::is_file_read(&hint);
                repeats.add(&label, out.as_deref().unwrap_or(text), read);
                out
            };
            let content = &mut block["content"];
            if let Some(text) = content.as_str() {
                if let Some(t) = finish(text) {
                    *content = Value::String(t);
                    changed = true;
                }
            } else if let Some(parts) = content.as_array_mut() {
                for p in parts.iter_mut() {
                    if p["type"] == "text"
                        && let Some(text) = p["text"].as_str()
                        && let Some(t) = finish(text)
                    {
                        p["text"] = Value::String(t);
                        changed = true;
                    }
                }
            }
        }
    }
    changed
}

/// PLAN-COMPRESS step 3: runs of lines a tool output repeats from an earlier result in the same request (a rebuild
/// showing the same warnings, a test run passing the same tests). Only a later output is shortened and only by what
/// came before it, so the conversation's earlier part stays the same bytes from request to request.
#[derive(Default)]
struct Repeats {
    /// Each earlier result: where it came from, the number its first line is called by (a file read's own line
    /// number, else 1), its lines.
    sources: Vec<(String, usize, Vec<String>)>,
    /// The first place each run of [`REPEAT_LINES`] lines was seen: (source, first line).
    windows: HashMap<u64, (usize, usize)>,
}

/// A repeated run counts from this many lines in a row ...
const REPEAT_LINES: usize = 6;
/// ... holding at least this many characters.
const REPEAT_CHARS: usize = 300;

fn window_hash(lines: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.hash(&mut h);
    h.finish()
}

impl Repeats {
    /// Remembers a result as it is sent; a file read is remembered without its line numbers.
    fn add(&mut self, label: &str, text: &str, read: bool) {
        let plain = if read {
            crate::compress::strip_line_numbers(text)
        } else {
            None
        };
        let first = plain.as_ref().map_or(1, |(_, n)| *n as usize);
        let lines: Vec<String> = plain
            .as_ref()
            .map_or(text, |(p, _)| p.as_str())
            .lines()
            .map(str::to_string)
            .collect();
        let at = self.sources.len();
        if lines.len() >= REPEAT_LINES {
            for j in 0..=lines.len() - REPEAT_LINES {
                self.windows
                    .entry(window_hash(&lines[j..j + REPEAT_LINES]))
                    .or_insert((at, j));
            }
        }
        self.sources.push((label.to_string(), first, lines));
    }

    /// The text with every long run already seen in an earlier result replaced by one line naming it; None when
    /// nothing repeats.
    fn fold(&self, text: &str) -> Option<String> {
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() < REPEAT_LINES {
            return None;
        }
        let owned: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        let mut out: Vec<String> = Vec::new();
        let mut changed = false;
        let mut i = 0;
        while i < lines.len() {
            if i + REPEAT_LINES <= lines.len()
                && let Some(&(s, j)) = self.windows.get(&window_hash(&owned[i..i + REPEAT_LINES]))
            {
                let (label, first, src) = &self.sources[s];
                let mut k = 0;
                while i + k < lines.len() && j + k < src.len() && src[j + k] == lines[i + k] {
                    k += 1;
                }
                let chars: usize = lines[i..i + k].iter().map(|l| l.len() + 1).sum();
                if k >= REPEAT_LINES && chars >= REPEAT_CHARS {
                    out.push(format!(
                        "[{k} lines here are the same as lines {}-{} of the earlier {label} result above; not \
                         repeated.]",
                        first + j,
                        first + j + k - 1
                    ));
                    changed = true;
                    i += k;
                    continue;
                }
            }
            out.push(owned[i].clone());
            i += 1;
        }
        if !changed {
            return None;
        }
        let mut joined = out.join("\n");
        if text.ends_with('\n') {
            joined.push('\n');
        }
        Some(joined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_upstream_travels_in_the_path() {
        let url = format!("http://127.0.0.1:1/u/{}", hex("https://api.anthropic.com"));
        let target = format!(
            "{}/v1/messages?beta=true",
            url.trim_start_matches("http://127.0.0.1:1")
        );
        assert_eq!(
            route(&target),
            Some((
                "https://api.anthropic.com".into(),
                "/v1/messages?beta=true".into()
            ))
        );
        assert_eq!(route("/v1/messages"), None);
        assert_eq!(route(&format!("/u/{}/x", hex("file:///etc"))), None);
    }

    #[test]
    fn tool_results_are_compressed_and_code_reads_are_not() {
        let log: String = (0..400)
            .map(|i| format!("12:00:{i:03} INFO step {i} ok\n"))
            .collect();
        let code = "fn main() {}\n".repeat(400);
        let mut v = serde_json::json!({"model": "m", "messages": [
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "cat log"}},
                {"type": "tool_use", "id": "b", "name": "Read", "input": {"file_path": "/p/main.rs"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "a", "content": log},
                {"type": "tool_result", "tool_use_id": "b", "content": [{"type": "text", "text": code}]}
            ]}
        ]});
        assert!(compress_messages(&mut v, None));
        let out = v["messages"][1]["content"][0]["content"].as_str().unwrap();
        assert!(out.len() * 5 < log.len(), "{}", out.len());
        assert_eq!(v["messages"][1]["content"][1]["content"][0]["text"], code);
        // The same request again gives the same bytes (the prompt cache keeps hitting).
        let mut again: Value = serde_json::from_str(&v.to_string()).unwrap();
        compress_messages(&mut again, None);
        assert_eq!(again, v);
        // Not a Messages request: sent as it came.
        assert_eq!(rewrite(b"not json", Path::new(".")), b"not json".to_vec());
    }

    #[test]
    fn a_repeated_output_is_sent_once_and_code_reads_are_never_deduplicated() {
        let out: String = (0..300)
            .map(|i| format!("src/m{i}.js:3:export function f{i}() {{\n"))
            .collect();
        let code = "fn main() {}\n".repeat(400);
        let mut v = serde_json::json!({"model": "m", "messages": [
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "grep -rn export src"}},
                {"type": "tool_use", "id": "r1", "name": "Read", "input": {"file_path": "/p/main.rs"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "a", "content": out.clone()},
                {"type": "tool_result", "tool_use_id": "r1", "content": code.clone()}
            ]},
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": "b", "name": "Bash", "input": {"command": "grep -rn export src"}},
                {"type": "tool_use", "id": "r2", "name": "Read", "input": {"file_path": "/p/main.rs"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "b", "content": [{"type": "text", "text": out.clone()}]},
                {"type": "tool_result", "tool_use_id": "r2", "content": code.clone()}
            ]}
        ]});
        assert!(compress_messages(&mut v, None));
        let first = v["messages"][1]["content"][0]["content"]
            .as_str()
            .unwrap()
            .to_string();
        let again = v["messages"][3]["content"][0]["content"].as_str().unwrap();
        // The first copy is there (compressed as usual); the repeat points at it.
        assert!(first.contains("src/m0.js"), "{first}");
        assert!(
            again.contains("same, character for character")
                && again.contains("grep -rn export src"),
            "{again}"
        );
        assert!(again.len() < 200);
        // Code stays whole both times.
        assert_eq!(v["messages"][1]["content"][1]["content"], code);
        assert_eq!(v["messages"][3]["content"][1]["content"], code);
        // Deterministic: the same request gives the same bytes again.
        let mut twice: Value = serde_json::from_str(&v.to_string()).unwrap();
        let before = twice.clone();
        compress_messages(&mut twice, None);
        assert_eq!(twice, before);
        // A different output is not taken for a repeat.
        let mut w = serde_json::json!({"model": "m", "messages": [
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "npm test"}},
                {"type": "tool_use", "id": "b", "name": "Bash", "input": {"command": "npm test"}}]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "a", "content": format!("{out}# 1 failed\n")},
                {"type": "tool_result", "tool_use_id": "b", "content": format!("{out}# 0 failed\n")}]}
        ]});
        compress_messages(&mut w, None);
        let second = w["messages"][1]["content"][1]["content"].as_str().unwrap();
        assert!(
            !second.contains("character for character") && second.contains("# 0 failed"),
            "{second}"
        );
    }

    #[test]
    fn tool_definitions_lose_only_schema_metadata() {
        let mut v = serde_json::json!({"model": "m", "messages": [], "tools": [
            {"name": "Bash", "description": "Runs a command.", "input_schema": {
                "$schema": "http://json-schema.org/draft-07/schema#",
                "type": "object",
                "title": "BashInput",
                "properties": {
                    "$id": {"type": "string", "description": "a property really named $id"},
                    "command": {"type": "string", "description": "The command", "examples": ["ls"]},
                    "mode": {"enum": [{"$comment": "data, not a schema"}], "default": {"$schema": "kept"}},
                    "list": {"type": "array", "items": {"$comment": "x", "type": "string"}},
                    "either": {"anyOf": [{"$id": "#a", "type": "string"}, {"type": "number"}]}
                },
                "required": ["command"],
                "additionalProperties": false
            }}
        ]});
        assert!(compact_tools(&mut v));
        let s = &v["tools"][0]["input_schema"];
        assert!(s.get("$schema").is_none());
        // Kept: titles, examples, descriptions, property names, enum and default values, constraints.
        assert_eq!(s["title"], "BashInput");
        assert_eq!(s["properties"]["command"]["examples"][0], "ls");
        assert_eq!(
            s["properties"]["$id"]["description"],
            "a property really named $id"
        );
        assert_eq!(
            s["properties"]["mode"]["enum"][0]["$comment"],
            "data, not a schema"
        );
        assert_eq!(s["properties"]["mode"]["default"]["$schema"], "kept");
        assert_eq!(s["required"][0], "command");
        assert_eq!(s["additionalProperties"], false);
        // Nested schemas lose theirs too.
        assert!(s["properties"]["list"]["items"].get("$comment").is_none());
        assert!(s["properties"]["either"]["anyOf"][0].get("$id").is_none());
        // Nothing left to drop: unchanged, and the bytes stay the same request after request.
        let once = v.clone();
        assert!(!compact_tools(&mut v));
        assert_eq!(v, once);
    }

    /// The proxy end to end on this machine: a fake upstream answers a streamed reply; the tool result reached it
    /// compressed, and the reply came back whole.
    #[test]
    fn passes_a_request_through_compressed_and_streams_the_answer() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_port = upstream.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            let (conn, _) = upstream.accept().unwrap();
            let mut r = BufReader::new(conn.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                if l.trim().is_empty() {
                    break;
                }
                if let Some(n) = l.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            *seen2.lock().unwrap() = String::from_utf8(body).unwrap();
            let mut w = conn;
            let reply = "event: message_start\ndata: {\"ok\":true}\n\n";
            write!(w, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n{reply}", reply.len()).unwrap();
        });
        let d = tempfile::tempdir().unwrap();
        let base = base_url(d.path(), &format!("http://127.0.0.1:{up_port}")).unwrap();
        let log: String = (0..400)
            .map(|i| format!("12:00:{i:03} INFO step {i} ok\n"))
            .collect();
        let req = serde_json::json!({"model": "m", "messages": [
            {"role": "assistant", "content": [{"type": "tool_use", "id": "a", "name": "Bash", "input": {}}]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "a", "content": log}]}
        ]});
        let resp = ureq::post(&format!("{base}/v1/messages"))
            .header("content-type", "application/json")
            .send(req.to_string())
            .unwrap();
        let text = resp.into_body().read_to_string().unwrap();
        assert!(text.contains("event: message_start"), "{text}");
        let got: Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
        let sent = got["messages"][1]["content"][0]["content"]
            .as_str()
            .unwrap();
        assert!(sent.len() * 5 < log.len());
        assert!(
            sent.contains(crate::compress::RETRIEVE_TOOL),
            "originals kept: the note offers retrieval"
        );
    }

    /// A conversation of tool calls, each answered in the next message: (tool, input, output).
    fn turns(calls: &[(&str, Value, String)]) -> Value {
        let mut messages = Vec::new();
        for (i, (tool, input, output)) in calls.iter().enumerate() {
            let id = format!("t{i}");
            messages.push(serde_json::json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": id, "name": tool, "input": input}]}));
            messages.push(serde_json::json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": id, "content": output}]}));
        }
        serde_json::json!({"model": "m", "messages": messages})
    }

    fn warnings() -> String {
        (0..8)
            .map(|i| {
                format!(
                    "warning: unused variable `value_{i}` at src/lib.rs:{}:9 (prefix it with _)\n",
                    10 + i
                )
            })
            .collect()
    }

    #[test]
    fn a_rebuild_repeating_earlier_warnings_points_at_them() {
        let build = serde_json::json!({"command": "cargo build"});
        let first = format!(
            "   Compiling app v0.1.0\n{}    Finished dev profile\n",
            warnings()
        );
        let second = format!(
            "   Compiling app v0.1.0\n{}error[E0308]: mismatched types at src/x.rs:9\n",
            warnings()
        );
        let mut v = turns(&[
            ("Bash", build.clone(), first.clone()),
            ("Bash", build, second),
        ]);
        assert!(compress_messages(&mut v, None));
        // The earlier output is sent as it came; the later one keeps only what is new.
        assert_eq!(v["messages"][1]["content"][0]["content"], first);
        let later = v["messages"][3]["content"][0]["content"].as_str().unwrap();
        assert!(
            later.contains("[9 lines here are the same as lines 1-9 of the earlier Bash `cargo build` result above"),
            "{later}"
        );
        assert!(
            later.contains("error[E0308]") && !later.contains("value_3"),
            "{later}"
        );
    }

    #[test]
    fn a_code_read_is_never_shortened_but_a_later_log_may_point_at_it() {
        let code: Vec<String> = (1..=20)
            .map(|i| format!("    let value_{i} = compute_something_long(input, {i});"))
            .collect();
        let numbered = |from: usize| -> String {
            code[from - 1..]
                .iter()
                .enumerate()
                .map(|(k, l)| format!("{:>6}\t{l}\n", from + k))
                .collect()
        };
        let read = serde_json::json!({"file_path": "/p/main.rs"});
        let log = format!(
            "running 1 test\n{}\ntest result: FAILED\n",
            code[2..14].join("\n")
        );
        let mut v = turns(&[
            ("Read", read.clone(), numbered(1)),
            ("Read", read, numbered(5)),
            (
                "Bash",
                serde_json::json!({"command": "cargo test 2>&1"}),
                log,
            ),
        ]);
        assert!(compress_messages(&mut v, None));
        assert_eq!(v["messages"][1]["content"][0]["content"], numbered(1));
        assert_eq!(v["messages"][3]["content"][0]["content"], numbered(5));
        let later = v["messages"][5]["content"][0]["content"].as_str().unwrap();
        // Named by the file's own line numbers.
        assert!(
            later.contains("[12 lines here are the same as lines 3-14 of the earlier Read of /p/main.rs result above"),
            "{later}"
        );
        assert!(later.starts_with("running 1 test\n") && later.ends_with("test result: FAILED\n"));
    }

    #[test]
    fn short_repeats_are_not_folded() {
        // Five long lines: under the line count.
        let five: String = (0..5)
            .map(|i| format!("{i} {}\n", "x".repeat(100)))
            .collect();
        // Eight short lines: under the character count.
        let eight: String = (0..8).map(|i| format!("ok {i} short\n")).collect();
        for block in [five, eight] {
            let cmd = serde_json::json!({"command": "make"});
            let mut v = turns(&[
                ("Bash", cmd.clone(), format!("start\n{block}end one\n")),
                ("Bash", cmd, format!("again\n{block}end two\n")),
            ]);
            compress_messages(&mut v, None);
            assert_eq!(
                v["messages"][3]["content"][0]["content"],
                format!("again\n{block}end two\n")
            );
        }
    }

    #[test]
    fn a_new_turn_leaves_earlier_messages_the_same_bytes() {
        let build = serde_json::json!({"command": "cargo build"});
        let mut calls = vec![
            (
                "Bash",
                build.clone(),
                format!("{}    Finished\n", warnings()),
            ),
            ("Bash", build.clone(), format!("{}error: one\n", warnings())),
        ];
        let mut before = turns(&calls);
        compress_messages(&mut before, None);
        // Determinism: the same request gives the same bytes, and compressing what was sent changes nothing.
        let mut same = turns(&calls);
        compress_messages(&mut same, None);
        assert_eq!(same.to_string(), before.to_string());
        let mut twice = before.clone();
        compress_messages(&mut twice, None);
        assert_eq!(twice.to_string(), before.to_string());
        calls.push(("Bash", build, format!("{}error: two\n", warnings())));
        let mut after = turns(&calls);
        compress_messages(&mut after, None);
        let n = before["messages"].as_array().unwrap().len();
        for i in 0..n {
            assert_eq!(
                after["messages"][i].to_string(),
                before["messages"][i].to_string(),
                "message {i}"
            );
        }
        let last = after["messages"][n + 1]["content"][0]["content"]
            .as_str()
            .unwrap();
        assert!(
            last.contains("lines 1-8 of the earlier") && last.contains("error: two"),
            "{last}"
        );
    }

    /// Pictures in tool results are sent as they came, however many: measured 2026-12-09 against Headroom, leaving old
    /// ones out in batches rewrote the whole cached conversation each time (11-26k tokens at the write price) to save
    /// about 2k tokens a request at the read price, a loss in any session under a few hundred requests.
    #[test]
    fn pictures_in_tool_results_are_never_left_out() {
        let image = serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}});
        let mut messages = Vec::new();
        for i in 0..12 {
            let id = format!("s{i}");
            messages.push(serde_json::json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": id, "name": "screen_look", "input": {}}]}));
            messages.push(serde_json::json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": id, "content": [{"type": "text", "text": "look"}, image.clone()]}]}));
        }
        let mut v = serde_json::json!({"model": "m", "messages": messages});
        let sent = v.clone();
        assert!(!compress_messages(&mut v, None));
        assert_eq!(v, sent);
    }

    fn picture(w: u32, h: u32, jpeg: bool) -> Value {
        use base64::Engine;
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([
                (x * 7 % 256) as u8,
                (y * 3 % 256) as u8,
                ((x + y) % 256) as u8,
            ])
        });
        let mut out = Vec::new();
        let fmt = if jpeg {
            image::ImageFormat::Jpeg
        } else {
            image::ImageFormat::Png
        };
        img.write_to(&mut std::io::Cursor::new(&mut out), fmt)
            .unwrap();
        let media = if jpeg { "image/jpeg" } else { "image/png" };
        serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": media,
            "data": base64::engine::general_purpose::STANDARD.encode(out)}})
    }

    fn request_with(image: Value) -> Value {
        serde_json::json!({"model": "m", "messages": [
            {"role": "user", "content": [{"type": "text", "text": "look"}, image.clone()]},
            {"role": "assistant", "content": [{"type": "tool_use", "id": "t", "name": "screen_look", "input": {}}]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": [image]}]}]})
    }

    fn size_of(block: &Value) -> (u32, u32) {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(block["source"]["data"].as_str().unwrap())
            .unwrap();
        image::load_from_memory(&bytes)
            .map(|i| (i.width(), i.height()))
            .unwrap()
    }

    #[test]
    fn an_over_cap_png_comes_out_at_the_cap_with_its_aspect_ratio() {
        let mut v = request_with(picture(2400, 1500, false));
        let stats = shrink_images(&mut v);
        assert_eq!(stats.shrunk, 2);
        assert_eq!(stats.pixels_saved, 2 * (2400 * 1500 - 1200 * 750));
        assert_eq!(size_of(&v["messages"][0]["content"][1]), (1200, 750));
        assert_eq!(
            size_of(&v["messages"][2]["content"][0]["content"][0]),
            (1200, 750)
        );
        assert_eq!(
            v["messages"][0]["content"][1]["source"]["media_type"],
            "image/png"
        );
    }

    #[test]
    fn a_tall_over_cap_jpeg_stays_a_jpeg_at_the_cap() {
        let mut v = request_with(picture(900, 1800, true));
        assert_eq!(shrink_images(&mut v).shrunk, 2);
        let b = &v["messages"][0]["content"][1];
        assert_eq!(b["source"]["media_type"], "image/jpeg");
        assert_eq!(size_of(b), (600, 1200));
    }

    #[test]
    fn an_under_cap_picture_is_untouched() {
        for jpeg in [false, true] {
            let mut v = request_with(picture(1200, 800, jpeg));
            let sent = v.clone();
            assert_eq!(shrink_images(&mut v), ShrinkStats::default());
            assert_eq!(v, sent);
        }
    }

    #[test]
    fn the_same_picture_gives_byte_identical_bodies() {
        let dir = std::env::temp_dir().join(format!("jagnar-shrink-{}", std::process::id()));
        let body = serde_json::to_vec(&request_with(picture(1800, 1300, false))).unwrap();
        let a = rewrite(&body, &dir);
        let b = rewrite(&body, &dir);
        assert_eq!(a, b);
        assert!(a.len() < body.len());
        // Encoded afresh (nothing cached) it is still the same bytes.
        let mut x = serde_json::from_slice::<Value>(&body).unwrap();
        let mut y = x.clone();
        shrink_images(&mut x);
        shrunk_cache().lock().unwrap().clear();
        shrink_images(&mut y);
        assert_eq!(x, y);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_or_other_picture_passes_untouched() {
        let broken = serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}});
        let gif = serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": "image/gif", "data": "R0lGODlh"}});
        let url = serde_json::json!({"type": "image", "source": {"type": "url", "url": "https://x/y.png"}});
        for image in [broken, gif, url] {
            let mut v = request_with(image);
            let sent = v.clone();
            assert_eq!(shrink_images(&mut v), ShrinkStats::default());
            assert_eq!(v, sent);
        }
    }

    /// PLAN-COMPRESS step 5's measuring proxy: serves on JAGNAR_MEASURE_PORT until stopped, logging to
    /// JAGNAR_MEASURE_DIR/compress/usage.jsonl; with JAGNAR_MEASURE_ONLY=1 it compresses nothing (another compressor in
    /// front of it is measured by the same log).
    #[test]
    #[ignore]
    fn measure_serve() {
        let port: u16 = std::env::var("JAGNAR_MEASURE_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let dir = PathBuf::from(std::env::var("JAGNAR_MEASURE_DIR").unwrap());
        if std::env::var("JAGNAR_MEASURE_ONLY").is_ok_and(|v| v == "1") {
            MEASURE_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        accept(TcpListener::bind(("127.0.0.1", port)).unwrap(), dir);
    }
}
