//! The voice's thinking, fast (S2/S3): one Claude Code session kept running for the voice (the quick model, no tools,
//! no MCP servers, in a folder of its own), asked line by line in stream-json. A cold start costs several seconds;
//! a warm answer's first words come in about a second. The session starts when the user wakes the voice, so it is
//! ready by the time they finish talking, and ends after ten quiet minutes (or after many turns, to stay small).
//! The answer is read as it is written: the sentences of its "say" are handed to the speaker one by one.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// A session quiet this long is ended (its memory goes back).
const IDLE: Duration = Duration::from_secs(600);
/// A session this many answers old is started again (each answer adds to what it carries).
const MAX_TURNS: u32 = 24;
/// The longest one answer may take.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);
/// A screen step's answer (a look and one step) normally takes 2-6 s (live 2026-12-04).
const SCREEN_ANSWER_LIMIT: Duration = Duration::from_secs(30);

/// Who a warm session is for: the voice's talk (the quick model), or the screen loop (V3, a model that reads
/// screenshots; it may be a stronger one). Each has a session of its own, so one never ends the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seat {
    Voice,
    Screen,
}

impl Seat {
    fn folder(self) -> &'static str {
        match self {
            Seat::Voice => "think",
            Seat::Screen => "think-screen",
        }
    }
}

/// A screen session is started again after this many looks: each look carries pictures, and the loop gives the
/// whole story in every prompt, so a fresh session loses nothing.
const SCREEN_TURNS: u32 = 6;

struct Warm {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    system: String,
    model: String,
    turns: u32,
    last: Instant,
}

impl Drop for Warm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn slot(seat: Seat) -> &'static Mutex<Option<Warm>> {
    static VOICE: OnceLock<Mutex<Option<Warm>>> = OnceLock::new();
    static SCREEN: OnceLock<Mutex<Option<Warm>>> = OnceLock::new();
    let cell = match seat {
        Seat::Voice => &VOICE,
        Seat::Screen => &SCREEN,
    };
    cell.get_or_init(|| {
        // One watcher per seat for the whole run: a quiet session is ended.
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let mut g = slot(seat).lock().unwrap_or_else(|e| e.into_inner());
                if g.as_ref().is_some_and(|w| w.last.elapsed() >= IDLE) {
                    *g = None;
                }
            }
        });
        Mutex::new(None)
    })
}

/// Whether the warm path can be used here (Claude Code is installed).
pub fn possible() -> bool {
    crate::agent::find_claude().is_some()
}

fn spawn(data: &Path, seat: Seat, system: &str, model: &str) -> Result<Warm, String> {
    let program = crate::agent::find_claude().ok_or("Claude Code is not installed.")?;
    let dir = crate::voice::home(data).join(seat.folder());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    c.current_dir(&dir)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--model",
            model,
            "--tools",
            "",
            "--strict-mcp-config",
        ])
        .arg("--system-prompt")
        .arg(system)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // What Claude Code says on its error stream, kept beside the session (the last start only) for a hang or a failure.
        .stderr(
            std::fs::File::create(dir.join("errors.log"))
                .map(Stdio::from)
                .unwrap_or_else(|_| Stdio::null()),
        );
    if seat == Seat::Screen {
        // A step is a short JSON object; a runaway answer (made-up tool calls) ends soon instead of at the time limit.
        c.env("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "2048");
    }
    crate::voice::no_window(&mut c);
    let mut child = c
        .spawn()
        .map_err(|e| format!("Claude Code did not start: {e}"))?;
    let stdin = child.stdin.take().ok_or("Claude Code took no input.")?;
    let stdout = child.stdout.take().ok_or("Claude Code gave no output.")?;
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    Ok(Warm {
        child,
        stdin,
        lines,
        system: system.to_string(),
        model: model.to_string(),
        turns: 0,
        last: Instant::now(),
    })
}

/// The session for `system` and `model`, started (again) when there is none, it ended, it was for another system
/// prompt or model, or it has grown old (`max_turns` answers).
fn ensure<'a>(
    g: &'a mut Option<Warm>,
    data: &Path,
    seat: Seat,
    system: &str,
    model: &str,
    max_turns: u32,
) -> Result<&'a mut Warm, String> {
    let fresh = match g.as_mut() {
        Some(w) => {
            w.system != system
                || w.model != model
                || w.turns >= max_turns
                || !matches!(w.child.try_wait(), Ok(None))
        }
        None => true,
    };
    if fresh {
        *g = None;
        *g = Some(spawn(data, seat, system, model)?);
    }
    let w = g.as_mut().unwrap();
    w.last = Instant::now();
    Ok(w)
}

/// Starts the session now (the user woke the voice), so the answer does not wait for it. Errors are left for the
/// answer to report. `model` is the Claude model the voice talks with (`voice::claude_talk_model`).
pub fn warm_up(data: &Path, system: &str, model: &str) {
    let mut g = slot(Seat::Voice).lock().unwrap_or_else(|e| e.into_inner());
    let _ = ensure(&mut g, data, Seat::Voice, system, model, MAX_TURNS);
}

/// Starts the screen loop's session now (a job is starting), with its model.
pub fn warm_screen(data: &Path, system: &str, model: &str) {
    let mut g = slot(Seat::Screen).lock().unwrap_or_else(|e| e.into_inner());
    let _ = ensure(&mut g, data, Seat::Screen, system, model, SCREEN_TURNS);
}

/// One answer: `prompt` to the warm session; `on_text` gets the whole text written so far each time more comes.
/// Gives the finished text.
pub fn answer(
    data: &Path,
    system: &str,
    model: &str,
    prompt: &str,
    on_text: impl FnMut(&str),
) -> Result<String, String> {
    let content = json!([{"type": "text", "text": prompt}]);
    answer_with(data, Seat::Voice, system, model, &content, on_text)
}

/// One answer for the screen loop (V3): the text and the screens' pictures (PNG in base64) to its own warm session.
pub fn answer_screen(
    data: &Path,
    system: &str,
    model: &str,
    prompt: &str,
    pictures: &[String],
) -> Result<String, String> {
    let mut content = vec![json!({"type": "text", "text": prompt})];
    for png in pictures {
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": png}}));
    }
    answer_with(
        data,
        Seat::Screen,
        system,
        model,
        &Value::Array(content),
        |_| {},
    )
}

/// `answer_screen` with the whole text so far given to `on_text` while it is written.
pub fn answer_screen_streamed(
    data: &Path,
    system: &str,
    model: &str,
    prompt: &str,
    pictures: &[String],
    on_text: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let mut content = vec![json!({"type": "text", "text": prompt})];
    for png in pictures {
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": png}}));
    }
    answer_with(
        data,
        Seat::Screen,
        system,
        model,
        &Value::Array(content),
        on_text,
    )
}

/// Text that is a made-up tool call rather than an answer (the sessions have no tools).
pub fn made_up_tool_call(text: &str) -> bool {
    [
        "<invoke",
        "<function_calls",
        "<parameter name=",
        "<tool_use",
    ]
    .iter()
    .any(|m| text.contains(m))
}

/// One answer from a seat's warm session: `content` is the user message's content blocks.
fn answer_with(
    data: &Path,
    seat: Seat,
    system: &str,
    model: &str,
    content: &Value,
    mut on_text: impl FnMut(&str),
) -> Result<String, String> {
    let max_turns = if seat == Seat::Screen {
        SCREEN_TURNS
    } else {
        MAX_TURNS
    };
    let mut g = slot(seat).lock().unwrap_or_else(|e| e.into_inner());
    let w = ensure(&mut g, data, seat, system, model, max_turns)?;
    // Lines left from an answer that was given up on belong to nothing now.
    while w.lines.try_recv().is_ok() {}
    let line = json!({"type": "user", "message": {"role": "user", "content": content}});
    if writeln!(w.stdin, "{line}")
        .and_then(|()| w.stdin.flush())
        .is_err()
    {
        *g = None;
        return Err("Claude Code stopped; ask again.".into());
    }
    w.turns += 1;
    // The screen's answers come in a few seconds; one that hangs is given up sooner, so the loop's retry comes soon.
    let deadline = Instant::now()
        + if seat == Seat::Screen {
            SCREEN_ANSWER_LIMIT
        } else {
            ANSWER_LIMIT
        };
    let mut text = String::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = match w.lines.recv_timeout(left) {
            Ok(l) => l,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                *g = None;
                let so_far: String = text.trim().chars().take(160).collect();
                return Err(if so_far.is_empty() {
                    "Claude Code took too long to answer.".into()
                } else {
                    format!("Claude Code took too long to answer (it wrote: {so_far})")
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                *g = None;
                return Err("Claude Code stopped; ask again.".into());
            }
        };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("stream_event") => {
                if v["event"]["delta"]["type"] == "text_delta"
                    && let Some(t) = v["event"]["delta"]["text"].as_str()
                {
                    text.push_str(t);
                    // The screen's session often writes a made-up tool call before (or around) its JSON step (live
                    // 2026-12-04); the loop reads the step past it. Only a runaway one is cut off.
                    if seat == Seat::Screen && made_up_tool_call(&text) && text.len() > 4000 {
                        *g = None;
                        return Ok(text);
                    }
                    on_text(&text);
                }
            }
            Some("result") => {
                w.last = Instant::now();
                if v["is_error"].as_bool() == Some(true) {
                    let why = v["result"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(300)
                        .collect::<String>();
                    return Err(if why.is_empty() {
                        "Claude Code gave no answer.".into()
                    } else {
                        why
                    });
                }
                let full = v["result"].as_str().map(str::to_string).unwrap_or(text);
                return if full.trim().is_empty() {
                    Err("Claude Code gave no answer.".into())
                } else {
                    Ok(full)
                };
            }
            _ => {}
        }
    }
}

/// M3: the "tone" of an answer being written, when it came before "say" and is complete (`{"do":"answer",
/// "tone":"warm","say":...`); "" otherwise (spoken plain).
pub fn tone_so_far(text: &str) -> String {
    let Some(at) = text.find("\"tone\"") else {
        return String::new();
    };
    if text.find("\"say\"").is_some_and(|say| say < at) {
        return String::new();
    }
    let after = text[at + 6..].trim_start();
    let Some(body) = after
        .strip_prefix(':')
        .map(str::trim_start)
        .and_then(|a| a.strip_prefix('"'))
    else {
        return String::new();
    };
    match body.find('"') {
        Some(end) if body[..end].chars().all(|c| c.is_ascii_alphabetic()) => {
            body[..end].to_ascii_lowercase()
        }
        _ => String::new(),
    }
}

/// Whether the quick talker marked a reply being written as plain talk: "meant" is "talk" and comes before "say".
/// Only such a reply may be read while written; any other goes to the judge, and only the judge's answer is spoken.
pub fn talk_marked(text: &str) -> bool {
    let Some(at) = text.find("\"meant\"") else {
        return false;
    };
    if text.find("\"say\"").is_some_and(|say| say < at) {
        return false;
    }
    let after = text[at + 7..].trim_start();
    let Some(body) = after
        .strip_prefix(':')
        .map(str::trim_start)
        .and_then(|a| a.strip_prefix('"'))
    else {
        return false;
    };
    body.find('"')
        .is_some_and(|end| body[..end].eq_ignore_ascii_case("talk"))
}

/// The "say" of an answer that is still being written (`{"do":"answer","say":"..."}`): what is there so far, and
/// whether it is complete. None while it is not (or not yet seen to be) an answer to say.
pub fn say_so_far(text: &str) -> Option<(String, bool)> {
    let do_at = text.find("\"do\"")?;
    let after_do = &text[do_at + 4..];
    let q = after_do.find('"')?;
    let rest = &after_do[q + 1..];
    let end = rest.find('"')?;
    if &rest[..end] != "answer" {
        return None;
    }
    let say_at = text.find("\"say\"")?;
    let after = text[say_at + 5..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let body = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some((out, true)),
            '\\' => match chars.next() {
                Some('n') | Some('r') | Some('t') => out.push(' '),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if hex.len() < 4 {
                        return Some((out, false));
                    }
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                Some(other) => out.push(other),
                None => return Some((out, false)),
            },
            c => out.push(c),
        }
    }
    Some((out, false))
}

/// `say_so_far` for models whose thinking may come before the reply (Cloudflare, Gemini): only when the answer
/// itself begins with the reply's `{` (a ```json fence before it is fine), so an example quoted in leaked thinking is
/// never read aloud; otherwise None, and the finished reply is spoken once it is complete.
pub fn say_so_far_reply_first(text: &str) -> Option<(String, bool)> {
    let t = text.trim_start();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .unwrap_or(t)
        .trim_start();
    if !t.starts_with('{') {
        return None;
    }
    say_so_far(t)
}

/// A short string field written before "say" in a reply still being written (`"lang":"English"`), once complete.
fn field_before_say(text: &str, name: &str) -> Option<String> {
    let say_at = text.find("\"say\"")?;
    let head = &text[..say_at];
    let at = head.find(&format!("\"{name}\""))?;
    let after = head[at + name.len() + 2..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let body = after.strip_prefix('"')?;
    body.find('"').map(|end| body[..end].trim().to_string())
}

/// Whether a reply being written may be read aloud for the user's speaking language: the "lang" it writes before
/// "say" names that language (a reply with no "lang" there is not held). Zorin 2026-12-31: Gemini answered an English
/// question in Hindi written in English letters and the English voice read it out as nonsense.
pub fn lang_fits(text: &str, language: &str) -> bool {
    let language = language.trim();
    if language.is_empty() {
        return true;
    }
    field_before_say(text, "lang").is_none_or(|l| l.eq_ignore_ascii_case(language))
}

/// Whether the reply marks the user's words as asking who it is or who made it (`"me":true` before "say").
pub fn me_asked(text: &str) -> bool {
    let Some(say_at) = text.find("\"say\"") else {
        return false;
    };
    let head = &text[..say_at];
    head.find("\"me\"").is_some_and(|at| {
        head[at + 4..]
            .trim_start()
            .strip_prefix(':')
            .is_some_and(|v| v.trim_start().starts_with("true"))
    })
}

/// How much of `say` to leave unsaid at its start: an opening sentence saying it is Jagnar, made by the Jagnar Team,
/// when the user did not ask (Zorin 2026-12-31: "I am Jagnar, made by the Jagnar Team, jagnar.com." before the news).
/// Some(0) when there is none; None to wait (that sentence is finished but nothing after it is written yet). A reply
/// that is only that sentence is kept.
pub fn identity_skip(say: &str, done: bool) -> Option<usize> {
    let mut prev_stop = false;
    let mut first = None;
    for (i, c) in say.char_indices() {
        if prev_stop && c.is_whitespace() {
            first = Some(i);
            break;
        }
        prev_stop = matches!(c, '.' | '!' | '?' | '।' | '。' | '？' | '！' | '؟');
    }
    let Some(end) = first else { return Some(0) };
    let lower = say[..end].to_lowercase();
    if !(lower.contains("jagnar team") || lower.contains("jagnar.com")) {
        return Some(0);
    }
    if say[end..].trim().is_empty() {
        return if done { Some(0) } else { None };
    }
    Some(end + (say[end..].len() - say[end..].trim_start().len()))
}

/// Where the last finished sentence in `say` ends (after its . ! ? and the space that follows), 0 when none is.
pub fn sentences_end(say: &str) -> usize {
    let mut end = 0;
    let mut prev_stop = false;
    for (i, c) in say.char_indices() {
        if prev_stop && c.is_whitespace() {
            end = i;
        }
        prev_stop = matches!(c, '.' | '!' | '?' | '।' | '。' | '？' | '！' | '؟');
    }
    end
}

/// Plain words for the speaker (an answer should have none of these marks; a stray one is not read out).
pub fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '*' | '_' | '#' | '`' | '>'))
        .collect()
}

// OWNER IDEA (2026-12-02): who thinks for the voice is chosen per machine (Settings, Voice): Claude Code kept warm, a
// model on this computer (Ollama), or the free online models. Jagnar suggests one from the computer's own memory and
// graphics card; it never forces it.

/// A model in this computer's Ollama, with its size on disk (GB).
#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct LocalModel {
    pub name: String,
    pub gb: f64,
}

/// The biggest model kept for a voice: bigger ones answer too slowly to talk with.
const VOICE_MODEL_MAX_GB: f64 = 6.0;

/// What to suggest: ("local", model, why), ("free", "", why) or ("claude", "", why). A local model is suggested only
/// when it fits on the graphics card (`card_gb`: an NVIDIA/AMD card's own memory, or the part of an Apple chip's
/// shared memory models can use); on the processor alone it answers too slowly for talk. Then the free talkers when
/// one has its key (`free_ready`), and only then the paid agent, which says it is paid (owner 2026-12-23: a paid
/// model is never offered as if it were one of the free ones).
pub fn suggest(
    claude: bool,
    free_ready: bool,
    models: &[LocalModel],
    card_gb: f64,
) -> (String, String, String) {
    let fits = |m: &&LocalModel| m.gb <= VOICE_MODEL_MAX_GB && m.gb * 1.25 + 1.0 <= card_gb * 0.9;
    if let Some(m) = models
        .iter()
        .filter(fits)
        .max_by(|a, b| a.gb.total_cmp(&b.gb))
    {
        return (
            "local".into(),
            m.name.clone(),
            format!(
                "{} fits on this computer's graphics card ({card_gb:.0} GB): quick answers, free, nothing sent away.",
                m.name
            ),
        );
    }
    let no_local = if models.is_empty() {
        "No model is in Ollama here"
    } else {
        "No Ollama model here fits on the graphics card (on the processor alone it answers slowly)"
    };
    if free_ready {
        (
            "free".into(),
            String::new(),
            format!("{no_local}; the free models set up in Settings, Models answer."),
        )
    } else if claude {
        (
            "claude".into(),
            String::new(),
            format!(
                "{no_local} and no free model has its key yet; Claude Code is installed and answers in about a \
                 second, paid per use. A free model (Settings, Models) costs nothing."
            ),
        )
    } else {
        (
            "free".into(),
            String::new(),
            format!("{no_local}; set up a free model in Settings, Models to talk."),
        )
    }
}

pub fn ollama_at(url: &str) -> crate::llm::Endpoint {
    let url = if url.trim().is_empty() {
        "http://127.0.0.1:11434"
    } else {
        url.trim()
    };
    crate::llm::Endpoint {
        id: "ollama".into(),
        kind: crate::llm::Kind::Ollama,
        url: url.into(),
        key: None,
        paid: false,
    }
}

/// The chat models in this computer's Ollama (empty when it is not running here).
pub fn local_models(url: &str) -> Vec<LocalModel> {
    let ep = ollama_at(url);
    if !ep.is_local() {
        return Vec::new();
    }
    crate::llm::list_models(&ep, false)
        .map(|l| {
            l.into_iter()
                .map(|m| LocalModel {
                    name: m.name,
                    gb: (m.size as f64 / 1e9 * 10.0).round() / 10.0,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The local model is loaded now (the user woke the voice), so the answer does not wait for it.
pub fn warm_local(url: &str, model: &str) {
    let body = serde_json::json!({"model": model, "keep_alive": "30m"});
    let _ = crate::llm::post(
        &ollama_at(url),
        "/api/generate",
        &body,
        Duration::from_secs(120),
    );
}

/// One answer from the local model, streamed like the warm session's: `on_text` gets the whole text so far.
pub fn answer_local(
    url: &str,
    model: &str,
    system: &str,
    prompt: &str,
    mut on_text: impl FnMut(&str),
) -> Result<String, String> {
    let ep = ollama_at(url);
    let mut body = serde_json::json!({
        "model": model,
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}],
        "stream": true,
        // A voice answer cannot wait for a model's long thinking; the reply is one JSON object.
        "think": false,
        "format": "json",
        "keep_alive": "30m",
        "options": {"num_ctx": 6144},
    });
    let mut text = String::new();
    let mut call = |body: &Value, text: &mut String| {
        text.clear();
        crate::llm::streamed(&ep, "/api/chat", body, ANSWER_LIMIT, &mut |piece: &str| {
            text.push_str(piece);
            on_text(text);
        })
    };
    let v = match call(&body, &mut text) {
        // A model that cannot be told not to think: asked again without it.
        Err(e) if e.reason.to_lowercase().contains("think") => {
            if let Some(o) = body.as_object_mut() {
                o.remove("think");
            }
            call(&body, &mut text)
        }
        other => other,
    }
    .map_err(|e| e.reason)?;
    let full = v["message"]["content"].as_str().unwrap_or("").to_string();
    if full.trim().is_empty() {
        Err(format!("{model} gave no answer."))
    } else {
        Ok(full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, gb: f64) -> LocalModel {
        LocalModel {
            name: name.into(),
            gb,
        }
    }

    #[test]
    fn a_local_model_is_suggested_only_when_it_fits_on_the_card() {
        let models = [m("qwen3:4b", 2.5), m("qwen3:14b", 9.3), m("tiny:1b", 0.8)];
        // 6 GB card: the 4b model fits with its room (2.5 * 1.25 + 1.0 = 4.1 GB of 5.4), the 14b never.
        let (kind, model, _) = suggest(true, false, &models, 6.0);
        assert_eq!((kind.as_str(), model.as_str()), ("local", "qwen3:4b"));
        // 4 GB card (This PC's RTX 3050 Ti, measured 2026-12-02: qwen3:4b took 4.15 GB loaded, half of it on the
        // processor, 5.7 s to the first words): only the tiny one.
        assert_eq!(suggest(true, false, &models, 4.0).1, "tiny:1b");
        // 1.5 GB card: none fits.
        assert_eq!(suggest(true, false, &models, 1.5).0, "claude");
        // 24 GB card: the 14b is too slow for talk, the biggest under the cap wins.
        assert_eq!(suggest(false, false, &models, 24.0).1, "qwen3:4b");
        // No card: a free model with its key before the paid agent; Claude Code only without one, and it says paid.
        assert_eq!(suggest(true, true, &models, 0.0).0, "free");
        let (kind, _, why) = suggest(true, false, &models, 0.0);
        assert_eq!(kind, "claude");
        assert!(why.contains("paid per use"), "{why}");
        assert_eq!(suggest(false, false, &models, 0.0).0, "free");
        assert!(
            suggest(false, false, &[], 0.0)
                .2
                .starts_with("No model is in Ollama here")
        );
    }

    #[test]
    fn the_say_of_an_answer_is_read_while_it_is_written() {
        assert_eq!(say_so_far(r#"{"do":"ans"#), None);
        assert_eq!(say_so_far(r#"{"do":"answer","sa"#), None);
        assert_eq!(
            say_so_far(r#"{"do":"answer","say":"It is four. A"#),
            Some(("It is four. A".into(), false))
        );
        assert_eq!(
            say_so_far(r#"{"do": "answer", "say": "He said \"hi\". Done."}"#),
            Some(("He said \"hi\". Done.".into(), true))
        );
        assert_eq!(
            say_so_far(r#"{"do":"answer","say":"café \u09"#),
            Some(("café ".into(), false))
        );
        assert_eq!(say_so_far(r#"{"do":"chat","message":"x"}"#), None);
        assert_eq!(say_so_far(r#"{"do":"end","say":"Bye."}"#), None);
        assert_eq!(
            say_so_far(r#"{"do":"answer","tone":"warm","say":"Hi. "#),
            Some(("Hi. ".into(), false))
        );
    }

    #[test]
    fn the_tone_is_read_before_the_say() {
        assert_eq!(
            tone_so_far(r#"{"do":"answer","tone":"Gentle","say":"Oh"#),
            "gentle"
        );
        assert_eq!(tone_so_far(r#"{"do": "answer", "tone" : "calm""#), "calm");
        assert_eq!(tone_so_far(r#"{"do":"answer","tone":"cal"#), "");
        assert_eq!(
            tone_so_far(r#"{"do":"answer","say":"It is \"tone\" now","tone":"warm"}"#),
            ""
        );
        assert_eq!(tone_so_far(r#"{"do":"answer","say":"Hi."}"#), "");
    }

    #[test]
    fn finished_sentences_are_found_in_any_script() {
        assert_eq!(sentences_end("It is four"), 0);
        assert_eq!(sentences_end("It is four. And"), 11);
        assert_eq!(sentences_end("Yes! Is it? Maybe"), 11);
        let bn = "এটা চার। আর";
        assert_eq!(&bn[..sentences_end(bn)], "এটা চার।");
        assert_eq!(sentences_end("Version 1.5 is out"), 0);
    }
}

#[cfg(test)]
mod live_local {
    /// The voice thinking with a model in this computer's Ollama (JAGNAR_VOICE_MODEL, default qwen3:4b): two
    /// questions, the second with the model loaded; the say is streamed.
    /// cargo test --lib voice_think::live_local -- --ignored --nocapture
    #[test]
    #[ignore]
    fn a_local_model_answers_and_streams_the_say() {
        let model = std::env::var("JAGNAR_VOICE_MODEL").unwrap_or_else(|_| "qwen3:4b".into());
        let system = r#"Reply with one JSON object only: {"do":"answer","say":"..."}: short plain spoken words."#;
        println!("thinkers here: {:?}", super::local_models(""));
        super::warm_local("", &model);
        for q in [
            "What is 2 plus 2? Answer in two short sentences.",
            "And 3 times 3? Two short sentences.",
        ] {
            let t = std::time::Instant::now();
            let mut first = None;
            let mut parts = Vec::new();
            let mut said = 0;
            let raw = super::answer_local("", &model, system, q, |text| {
                if let Some((say, done)) = super::say_so_far(text) {
                    let end = if done {
                        say.len()
                    } else {
                        super::sentences_end(&say)
                    };
                    if end > said {
                        first.get_or_insert(t.elapsed());
                        parts.push(say[said..end].to_string());
                        said = end;
                    }
                }
            })
            .unwrap();
            println!(
                "{q} -> first words {:?}, all {:?}: {parts:?} / {raw}",
                first,
                t.elapsed()
            );
            assert!(!parts.is_empty(), "nothing streamed: {raw}");
        }
    }
}

#[cfg(test)]
mod live {
    /// A real Claude Code session (needs Claude Code signed in): two questions, the second one warm.
    /// cargo test --lib voice_think::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn a_warm_session_answers_fast_and_streams_the_say() {
        let dir = std::env::temp_dir().join("jagnar-voice-think-live");
        let system = r#"Reply with one JSON object only: {"do":"answer","say":"..."}: short plain spoken words."#;
        for q in [
            "What is 2 plus 2? Answer in two short sentences.",
            "And 3 times 3? Two short sentences.",
        ] {
            let t = std::time::Instant::now();
            let mut first = None;
            let mut parts = Vec::new();
            let mut said = 0;
            let raw = super::answer(&dir, system, "haiku", q, |text| {
                if let Some((say, done)) = super::say_so_far(text) {
                    let end = if done {
                        say.len()
                    } else {
                        super::sentences_end(&say)
                    };
                    if end > said {
                        first.get_or_insert(t.elapsed());
                        parts.push(say[said..end].to_string());
                        said = end;
                    }
                }
            })
            .unwrap();
            println!(
                "{q} -> first words {:?}, all {:?}: {parts:?} / {raw}",
                first,
                t.elapsed()
            );
            assert!(!parts.is_empty(), "nothing streamed: {raw}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod made_up_tests {
    #[test]
    fn made_up_tool_calls_are_seen() {
        assert!(super::made_up_tool_call(
            "<invoke name=\"bash\">\n<parameter name=\"command\">echo skip</parameter>"
        ));
        assert!(!super::made_up_tool_call(
            r#"{"say":"Typing <b>","act":{"act":"type","text":"x"}}"#
        ));
    }

    /// Cloudflare and Gemini speak while writing only when the answer begins with the reply: an example quoted in
    /// leaked thinking before it is never read aloud (Windows 2026-12-21: thinking with {"do":"end"} in it).
    #[test]
    fn reply_first_speaks_only_a_reply_that_starts_the_answer() {
        assert_eq!(
            super::say_so_far_reply_first(r#"{"do":"answer","say":"It is one. And"#),
            Some(("It is one. And".into(), false))
        );
        assert_eq!(
            super::say_so_far_reply_first("```json\n{\"do\":\"answer\",\"say\":\"Hi.\"}"),
            Some(("Hi.".into(), true))
        );
        assert_eq!(
            super::say_so_far_reply_first(
                r#"The rules say reply {"do":"answer","say":"tone warm"} so"#
            ),
            None
        );
        assert_eq!(
            super::say_so_far_reply_first(r#"{"do":"work","why":"x"}"#),
            None
        );
    }

    /// The quick talker's answer is read while written only when it marked it plain talk first: one without
    /// "meant":"talk" goes to the judge, whose answer is spoken (Zorin 2026-12-30: the talker's answer was half said,
    /// then the judge's, heard as a reply stopping and starting again).
    #[test]
    fn a_talker_answer_is_read_early_only_when_marked_plain_talk() {
        assert!(!super::talk_marked(
            r#"{"do":"answer","tone":"warm","say":"Main theek hoon. Aap"#
        ));
        assert!(!super::talk_marked(
            r#"{"meant":"act","do":"pass","say":"Let me check"#
        ));
        assert!(!super::talk_marked(
            r#"{"do":"answer","say":"x","meant":"talk"}"#
        ));
        assert!(!super::talk_marked(r#"{"meant":"ta"#));
        assert!(super::talk_marked(
            r#"{"meant":"talk","do":"answer","say":"Hi. Th"#
        ));
        assert!(super::talk_marked(
            r#"{ "meant" : "Talk", "do":"answer","say":"Hi."}"#
        ));
    }

    /// Zorin 2026-12-31: a reply that says it is in another language than the user's is not read while written.
    #[test]
    fn a_reply_in_another_language_is_held() {
        let hindi =
            r#"{"meant":"talk","do":"answer","tone":"calm","lang":"Hindi","say":"Bangladesh mein"#;
        assert!(!super::lang_fits(hindi, "English"));
        assert!(super::lang_fits(hindi, "hindi"));
        assert!(super::lang_fits(
            r#"{"do":"answer","lang":"English","say":"Hi"#,
            "English"
        ));
        // No "lang" before "say" (an older reply form), or no language known: not held.
        assert!(super::lang_fits(
            r#"{"do":"answer","say":"Hi","lang":"Hindi"}"#,
            "English"
        ));
        assert!(super::lang_fits(hindi, ""));
    }

    /// Zorin 2026-12-31: "I am Jagnar, made by the Jagnar Team, jagnar.com." before the news it was asked for.
    #[test]
    fn an_unasked_who_i_am_opening_is_left_unsaid() {
        let say = "I am Jagnar, made by the Jagnar Team, jagnar.com. Recent news from Bangladesh";
        let skip = super::identity_skip(say, false).unwrap();
        assert_eq!(&say[skip..], "Recent news from Bangladesh");
        // Finished but nothing after it yet: wait; a reply that is only that sentence is kept.
        assert_eq!(
            super::identity_skip("I am Jagnar, made by the Jagnar Team. ", false),
            None
        );
        assert_eq!(
            super::identity_skip("I am Jagnar, made by the Jagnar Team.", true),
            Some(0)
        );
        assert_eq!(
            super::identity_skip("It is sunny. More later", false),
            Some(0)
        );
        assert!(super::me_asked(r#"{"do":"answer","me":true,"say":"I am"#));
        assert!(!super::me_asked(
            r#"{"do":"answer","say":"I am","me":true}"#
        ));
    }
}
