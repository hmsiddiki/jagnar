//! Live mode (docs/PLAN-LIVE-MODE.md): one open Gemini Live session (BidiGenerateContent over a WebSocket) that hears
//! the mic, sees screen frames and answers with speech and tool calls. This file is the session itself: the messages
//! it sends and reads, and a thread that keeps the connection (next key on a refused key, reconnect with the
//! resumption handle on goAway or a dropped link).

use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// Gemini Live's WebSocket (API key added as `?key=`).
pub const LIVE_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
/// The Live model on the free tier (2026-12-24: no daily request cap, 65k tokens a minute).
pub const LIVE_MODEL: &str = "gemini-4-live";
/// The eyes of screen jobs (PLAN-LIVE-MODE 12, checked on Zorin 2026-12-27): the only Live model that answers in
/// TEXT; a picture sent with its question as one turn (`Out::Ask`) is read right in about 3 s. Pictures sent only as
/// realtime frames were made up by every model, so a question always carries its picture.
pub const EYES_MODEL: &str = "gemini-robotics-er-2-streaming-preview";
/// When it is refused, the screen loop's next reader answers: a speech model read from its transcript (gemini-4-live:
/// first words after about 1 s, the whole answer after 8 to 11 s) is slower than Flash-Lite with a full screenshot.
/// Gemini's voice when the user picked none.
pub const LIVE_VOICE: &str = "Kore";

/// What the session is set up with.
#[derive(Clone, Debug, Default)]
pub struct Setup {
    pub model: String,
    pub voice: String,
    pub system: String,
    /// Function declarations (Gemini's schema), see `tool`.
    pub tools: Vec<Value>,
    /// Answers in text, no speech (section D: Live as the eyes of screen jobs; Jagnar keeps the only voice).
    pub text: bool,
}

/// What the session tells its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Set up and listening; `resumed` after a reconnect that kept the conversation.
    Ready {
        resumed: bool,
    },
    /// Speech to play: base64 16-bit PCM, 24 kHz mono.
    Audio(String),
    /// What Gemini heard the user say (pieces).
    Heard(String),
    /// What Gemini is saying (pieces).
    Said(String),
    /// The user spoke over the reply: drop what is still queued to play.
    Interrupted,
    TurnDone,
    ToolCall {
        id: String,
        name: String,
        args: Value,
    },
    ToolCancel(Vec<String>),
    /// The connection ends soon; the session reconnects by itself.
    GoAway,
    /// A new resumption handle (kept by the session; told for the log).
    Handle(String),
    /// The session ended; the text says why ("stopped" when asked to).
    Closed(String),
}

/// What the owner sends into the session.
#[derive(Clone, Debug)]
pub enum Out {
    /// Mic sound: base64 16-bit PCM, 16 kHz mono.
    Audio(String),
    /// A screen frame: base64 JPEG.
    Frame(String),
    /// Typed text (or a note from Jagnar, such as what a tool did later).
    Text(String),
    /// One whole turn: pictures (base64 JPEG, one per screen; none for a look that is only the list) and a question
    /// about them, answered as soon as it is in (section D: the eyes of a screen job ask about the screen as it is now).
    Ask { jpegs: Vec<String>, text: String },
    ToolResult {
        id: String,
        name: String,
        result: Value,
    },
}

/// A function declaration for `Setup::tools`. `props` is a JSON object of property name -> {"type", "description"}.
pub fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "parameters": {"type": "OBJECT", "properties": props, "required": required},
    })
}

/// The first message of a connection; `handle` resumes an earlier session.
pub fn setup_msg(s: &Setup, handle: Option<&str>) -> Value {
    let model = if s.model.trim().is_empty() {
        LIVE_MODEL
    } else {
        s.model.trim()
    };
    let model = if model.starts_with("models/") {
        model.to_string()
    } else {
        format!("models/{model}")
    };
    let voice = if s.voice.trim().is_empty() {
        LIVE_VOICE
    } else {
        s.voice.trim()
    };
    let generation = if s.text {
        json!({"responseModalities": ["TEXT"], "mediaResolution": "MEDIA_RESOLUTION_LOW"})
    } else {
        json!({
            "responseModalities": ["AUDIO"],
            "mediaResolution": "MEDIA_RESOLUTION_LOW",
            "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": voice}}},
        })
    };
    let mut setup = json!({
        "model": model,
        "generationConfig": generation,
        "realtimeInputConfig": {"automaticActivityDetection": {"silenceDurationMs": 600, "prefixPaddingMs": 20}},
        "contextWindowCompression": {"slidingWindow": {}},
        "sessionResumption": match handle {
            Some(h) => json!({"handle": h}),
            None => json!({}),
        },
        "inputAudioTranscription": {},
    });
    if !s.text {
        setup["outputAudioTranscription"] = json!({});
    }
    if !s.system.trim().is_empty() {
        setup["systemInstruction"] = json!({"parts": [{"text": s.system}]});
    }
    if !s.tools.is_empty() {
        setup["tools"] = json!([{"functionDeclarations": s.tools}]);
    }
    json!({ "setup": setup })
}

/// The message for one thing sent into the session.
pub fn out_msg(o: &Out) -> Value {
    match o {
        Out::Audio(b64) => {
            json!({"realtimeInput": {"audio": {"mimeType": "audio/pcm;rate=16000", "data": b64}}})
        }
        Out::Frame(b64) => {
            json!({"realtimeInput": {"video": {"mimeType": "image/jpeg", "data": b64}}})
        }
        Out::Text(t) => json!({"realtimeInput": {"text": t}}),
        Out::Ask { jpegs, text } => {
            let mut parts: Vec<Value> = jpegs
                .iter()
                .map(|j| json!({"inlineData": {"mimeType": "image/jpeg", "data": j}}))
                .collect();
            parts.push(json!({"text": text}));
            json!({"clientContent": {"turns": [{"role": "user", "parts": parts}], "turnComplete": true}})
        }
        Out::ToolResult { id, name, result } => json!({"toolResponse": {"functionResponses": [
            {"id": id, "name": name, "response": {"result": result}}
        ]}}),
    }
}

/// The events in one server message (empty for what the session does not use, such as usage counts).
pub fn parse(v: &Value) -> Vec<Event> {
    parse_in(v, false)
}

/// The events in one server message of a speech session, or of a text session (`text`, Setup::text): there the text
/// parts are the answer; in a speech session they are the model's thinking and only the transcription is said.
pub fn parse_in(v: &Value, text: bool) -> Vec<Event> {
    let mut out = Vec::new();
    if v.get("setupComplete").is_some() {
        out.push(Event::Ready { resumed: false });
    }
    if let Some(c) = v.get("serverContent") {
        if let Some(t) = c
            .pointer("/inputTranscription/text")
            .and_then(Value::as_str)
            && !t.is_empty()
        {
            out.push(Event::Heard(t.to_string()));
        }
        if c.get("interrupted").and_then(Value::as_bool) == Some(true) {
            out.push(Event::Interrupted);
        }
        for p in c
            .pointer("/modelTurn/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let audio = p
                .pointer("/inlineData/mimeType")
                .and_then(Value::as_str)
                .is_some_and(|m| m.starts_with("audio/"));
            if let (true, Some(d)) = (audio, p.pointer("/inlineData/data").and_then(Value::as_str))
            {
                out.push(Event::Audio(d.to_string()));
            }
            // A text answer (Setup::text) comes as text parts; a thought is not an answer.
            if text
                && let Some(t) = p.get("text").and_then(Value::as_str)
                && !t.is_empty()
                && p.get("thought").and_then(Value::as_bool) != Some(true)
            {
                out.push(Event::Said(t.to_string()));
            }
        }
        if let Some(t) = c
            .pointer("/outputTranscription/text")
            .and_then(Value::as_str)
            && !t.is_empty()
        {
            out.push(Event::Said(t.to_string()));
        }
        if c.get("turnComplete").and_then(Value::as_bool) == Some(true) {
            out.push(Event::TurnDone);
        }
    }
    for f in v
        .pointer("/toolCall/functionCalls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        out.push(Event::ToolCall {
            id: f
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            name: f
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            args: f.get("args").cloned().unwrap_or_else(|| json!({})),
        });
    }
    if let Some(ids) = v
        .pointer("/toolCallCancellation/ids")
        .and_then(Value::as_array)
    {
        out.push(Event::ToolCancel(
            ids.iter()
                .filter_map(|i| i.as_str().map(String::from))
                .collect(),
        ));
    }
    if v.get("goAway").is_some() {
        out.push(Event::GoAway);
    }
    if let Some(u) = v.get("sessionResumptionUpdate") {
        let h = u.get("newHandle").and_then(Value::as_str).unwrap_or("");
        if !h.is_empty() && u.get("resumable").and_then(Value::as_bool) != Some(false) {
            out.push(Event::Handle(h.to_string()));
        }
    }
    out
}

/// Whether a failed connection or an early close points at the key (refused, limited) rather than the network.
fn key_trouble(why: &str) -> bool {
    let w = why.to_ascii_lowercase();
    [
        "400",
        "401",
        "403",
        "429",
        "api key",
        "api_key",
        "permission",
        "quota",
        "resource_exhausted",
        "billing",
    ]
    .iter()
    .any(|k| w.contains(k))
}

/// A running Live session. Dropping it does not stop it; call `stop`.
#[derive(Clone)]
pub struct Session {
    tx: Sender<Out>,
    stop: Arc<AtomicBool>,
}

impl Session {
    /// Starts the session thread on `base` (LIVE_URL, or a test server) with the user's keys in order; every event
    /// goes to `on`, the last one is always `Closed`.
    pub fn start(
        base: &str,
        keys: Vec<String>,
        setup: Setup,
        on: impl Fn(Event) + Send + 'static,
    ) -> Session {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let base = base.to_string();
        std::thread::Builder::new()
            .name("live".into())
            .spawn(move || {
                let why = run(&base, &keys, &setup, &rx, &flag, &on);
                flag.store(true, Ordering::SeqCst);
                on(Event::Closed(why));
            })
            .expect("live thread");
        Session { tx, stop }
    }

    /// Sends into the session; false once it has ended.
    pub fn send(&self, o: Out) -> bool {
        self.tx.send(o).is_ok()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn running(&self) -> bool {
        !self.stop.load(Ordering::SeqCst)
    }
}

/// The eyes of one screen job (section D): a text session with `EYES_MODEL`, opened when the job starts and stopped
/// when it ends. Each look is one turn with its pictures and its question; nothing is sent between looks (pictures
/// sent alone as live video were made up by every model). The first failure ends the eyes for the rest of the job, so
/// a late answer to a look given up never mixes into the next one.
pub struct Eyes {
    session: Session,
    events: std::sync::Mutex<Receiver<Event>>,
    broken: AtomicBool,
}

impl std::fmt::Debug for Eyes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Eyes(open: {})", self.is_open())
    }
}

impl Eyes {
    /// Starts the session on `base` (LIVE_URL, or a test server) with the user's Gemini keys; `system` is the screen
    /// loop's instructions.
    pub fn open(base: &str, keys: Vec<String>, model: &str, system: &str) -> Eyes {
        let (tx, rx) = mpsc::channel();
        let setup = Setup {
            model: model.to_string(),
            system: system.to_string(),
            text: true,
            ..Default::default()
        };
        let session = Session::start(base, keys, setup, move |e| {
            let _ = tx.send(e);
        });
        Eyes {
            session,
            events: std::sync::Mutex::new(rx),
            broken: AtomicBool::new(false),
        }
    }

    /// Whether looks may still go to it.
    pub fn is_open(&self) -> bool {
        self.session.running() && !self.broken.load(Ordering::SeqCst)
    }

    /// One look: `pngs` (base64 PNG, sent as JPEG at FRAME_SIDE) and `prompt`; the whole text so far goes to
    /// `on_text` while it is written. An error when the session has ended or is refused, nothing is written within
    /// `start` (counted from the question, or from the set-up on the first look), or the turn is not done within
    /// `limit`; after an error the eyes are closed.
    pub fn ask(
        &self,
        pngs: &[String],
        prompt: &str,
        start: Duration,
        limit: Duration,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, String> {
        // A picture that cannot be turned into a JPEG fails this look only; the session is fine.
        let jpegs = pngs
            .iter()
            .filter(|p| !p.is_empty())
            .map(|p| png_to_jpeg(p, FRAME_SIDE))
            .collect::<Result<Vec<_>, _>>()?;
        let r = self.ask_inner(jpegs, prompt, start, limit, on_text);
        if r.is_err() {
            self.close();
        }
        r
    }

    fn ask_inner(
        &self,
        jpegs: Vec<String>,
        prompt: &str,
        start: Duration,
        limit: Duration,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, String> {
        if !self.is_open() {
            return Err("Gemini Live is closed for this job".into());
        }
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        // Whatever came since the last look (a set-up, a handle) is not this answer.
        while let Ok(e) = events.try_recv() {
            if let Event::Closed(why) = e {
                return Err(why);
            }
        }
        if !self.session.send(Out::Ask {
            jpegs,
            text: prompt.to_string(),
        }) {
            return Err("Gemini Live has ended".into());
        }
        let asked = Instant::now();
        let mut said = String::new();
        loop {
            let left = if said.is_empty() {
                start.saturating_sub(asked.elapsed())
            } else {
                limit.saturating_sub(asked.elapsed())
            };
            if left.is_zero() {
                return Err(if said.is_empty() {
                    format!("Gemini Live wrote nothing within {} s", start.as_secs())
                } else {
                    format!("Gemini Live did not finish within {} s", limit.as_secs())
                });
            }
            match events.recv_timeout(left) {
                Ok(Event::Said(t)) => {
                    said.push_str(&t);
                    on_text(&said);
                }
                Ok(Event::TurnDone) if !said.trim().is_empty() => return Ok(said),
                Ok(Event::Closed(why)) => return Err(why),
                Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Gemini Live has ended".into());
                }
            }
        }
    }

    /// Ends the session (the job ended, or a look failed).
    pub fn close(&self) {
        self.broken.store(true, Ordering::SeqCst);
        self.session.stop();
    }
}

type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

/// How one connection ended.
enum End {
    Stopped,
    /// Reconnect (goAway, a dropped link) with the handle if there is one.
    Again(String),
    /// Refused before it was set up (key or setup trouble).
    Refused(String),
}

/// Tries in a row before a dropped session is given up.
const TRIES: usize = 4;

fn run(
    base: &str,
    keys: &[String],
    setup: &Setup,
    rx: &Receiver<Out>,
    stop: &AtomicBool,
    on: &dyn Fn(Event),
) -> String {
    if keys.is_empty() {
        return "No Gemini key: add one in Settings, Models (Google Gemini).".into();
    }
    let mut key = 0;
    let mut handle: Option<String> = None;
    let mut ready_once = false;
    let mut fails = 0;
    loop {
        if stop.load(Ordering::SeqCst) {
            return "stopped".into();
        }
        let sep = if base.contains('?') { '&' } else { '?' };
        let url = format!("{base}{sep}key={}", keys[key]);
        let end = match crate::relay_client::open_ws(&url, Duration::from_secs(15)) {
            Ok(ws) => {
                let resume = handle.clone();
                connection(
                    ws,
                    setup,
                    resume.as_deref(),
                    rx,
                    stop,
                    on,
                    &mut handle,
                    &mut ready_once,
                )
            }
            Err(e) => End::Refused(e),
        };
        match end {
            End::Stopped => return "stopped".into(),
            End::Again(why) => {
                eprintln!(
                    "live: connection ended, again: {}",
                    why.replace(&keys[key], "…")
                );
                // A connection that was set up resets the count; a goAway is no failure at all.
                fails = if why == "goAway" { 0 } else { fails + 1 };
                if fails >= TRIES {
                    return format!("The live session dropped: {why}");
                }
            }
            End::Refused(why) => {
                let why = why.replace(&keys[key], "…");
                eprintln!("live: connection refused: {why}");
                if key_trouble(&why) && key + 1 < keys.len() {
                    key += 1;
                    continue;
                }
                fails += 1;
                if key_trouble(&why) || fails >= TRIES {
                    return format!("Gemini Live refused: {why}");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(300 * fails as u64));
    }
}

/// What one connection sent, for the log line when it ends: microphone pieces, screen frames, texts, tool results.
#[derive(Default)]
struct Sent([u64; 4]);

#[allow(clippy::too_many_arguments)]
fn connection(
    ws: Ws,
    setup: &Setup,
    resume: Option<&str>,
    rx: &Receiver<Out>,
    stop: &AtomicBool,
    on: &dyn Fn(Event),
    handle: &mut Option<String>,
    ready_once: &mut bool,
) -> End {
    let mut sent = Sent::default();
    let end = connection_sending(
        ws, setup, resume, rx, stop, on, handle, ready_once, &mut sent,
    );
    let [audio, frames, texts, results] = sent.0;
    eprintln!(
        "live: the connection sent {audio} microphone pieces, {frames} frames, {texts} texts, {results} tool results"
    );
    end
}

#[allow(clippy::too_many_arguments)]
fn connection_sending(
    mut ws: Ws,
    setup: &Setup,
    resume: Option<&str>,
    rx: &Receiver<Out>,
    stop: &AtomicBool,
    on: &dyn Fn(Event),
    handle: &mut Option<String>,
    ready_once: &mut bool,
    sent: &mut Sent,
) -> End {
    if let Some(tcp) = crate::relay_client::tcp_of(&ws) {
        let _ = tcp.set_read_timeout(Some(Duration::from_millis(15)));
    }
    if let Err(e) = ws.send(tungstenite::Message::text(
        setup_msg(setup, resume).to_string(),
    )) {
        return End::Refused(e.to_string());
    }
    let started = Instant::now();
    let mut ready = false;
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = ws.close(None);
            let _ = ws.flush();
            return End::Stopped;
        }
        if ready {
            // Everything queued goes out before the next read.
            loop {
                match rx.try_recv() {
                    Ok(o) => {
                        sent.0[match o {
                            Out::Audio(_) => 0,
                            Out::Frame(_) => 1,
                            Out::Text(_) | Out::Ask { .. } => 2,
                            _ => 3,
                        }] += 1;
                        if let Err(e) = ws.send(tungstenite::Message::text(out_msg(&o).to_string()))
                        {
                            return End::Again(e.to_string());
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        let _ = ws.close(None);
                        return End::Stopped;
                    }
                }
            }
        } else if started.elapsed() > Duration::from_secs(20) {
            return End::Refused("Gemini Live did not finish setting up".into());
        }
        let text = match ws.read() {
            Ok(tungstenite::Message::Text(t)) => t.to_string(),
            Ok(tungstenite::Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
            Ok(tungstenite::Message::Close(f)) => {
                let why = f
                    .map(|f| format!("{} {}", u16::from(f.code), f.reason))
                    .unwrap_or_else(|| "closed".into());
                return if ready {
                    End::Again(why)
                } else {
                    End::Refused(why)
                };
            }
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => {
                return if ready {
                    End::Again(e.to_string())
                } else {
                    End::Refused(e.to_string())
                };
            }
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if let Some(e) = v.get("error") {
            let why = e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .to_string();
            return if ready {
                End::Again(why)
            } else {
                End::Refused(why)
            };
        }
        let mut go_away = false;
        for ev in parse_in(&v, setup.text) {
            match ev {
                Event::Ready { .. } => {
                    ready = true;
                    on(Event::Ready {
                        resumed: *ready_once,
                    });
                    *ready_once = true;
                }
                Event::Handle(h) => {
                    *handle = Some(h.clone());
                    on(Event::Handle(h));
                }
                Event::GoAway => {
                    go_away = true;
                    on(Event::GoAway);
                }
                ev => on(ev),
            }
        }
        if go_away && handle.is_some() {
            let _ = ws.close(None);
            let _ = ws.flush();
            return End::Again("goAway".into());
        }
    }
}

/// How often the screen is looked at while live.
pub const FRAME_EVERY: Duration = Duration::from_secs(1);
/// A frame is sent at least this often, changed or not, so the model is never blind for long.
pub const KEEP_FRESH: Duration = Duration::from_secs(10);
/// The longest side of a frame sent (Gemini reads frames at low resolution anyway).
pub const FRAME_SIDE: u32 = 1024;

/// Decides which screen pictures go to the session: the first, any that changed since the last one sent, and one
/// every KEEP_FRESH.
#[derive(Default)]
pub struct FrameGate {
    last: Option<crate::screen::Frame>,
    sent_at: Option<Instant>,
}

impl FrameGate {
    /// Whether this picture (its thumbnail) is sent; when it is, it becomes the one later pictures are compared with.
    pub fn take(&mut self, frame: crate::screen::Frame, now: Instant) -> bool {
        let send = match (&self.last, self.sent_at) {
            (Some(last), Some(at)) => {
                now.duration_since(at) >= KEEP_FRESH
                    || crate::screen::changed_area(last, &frame).is_some()
            }
            _ => true,
        };
        if send {
            self.last = Some(frame);
            self.sent_at = Some(now);
        }
        send
    }
}

/// A PNG (base64) as a JPEG (base64) with its longest side at most `side`.
pub fn png_to_jpeg(png_b64: &str, side: u32) -> Result<String, String> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let bytes = b64.decode(png_b64).map_err(|e| e.to_string())?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    if img.width().max(img.height()) > side {
        img = img.resize(side, side, image::imageops::FilterType::Triangle);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 60)
        .encode_image(&img.to_rgb8())
        .map_err(|e| e.to_string())?;
    Ok(b64.encode(out))
}

/// The Live models a key may use (those taking bidiGenerateContent), as "models/...". The key never shows in an error.
pub fn live_models(key: &str) -> Result<Vec<String>, String> {
    let url =
        format!("https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000&key={key}");
    let hide = |e: String| e.replace(key, "[key]");
    let body = ureq::get(&url)
        .call()
        .map_err(|e| hide(e.to_string()))?
        .body_mut()
        .read_to_string()
        .map_err(|e| hide(e.to_string()))?;
    let list: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(list["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            m["supportedGenerationMethods"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x == "bidiGenerateContent"))
        })
        .filter_map(|m| m["name"].as_str().map(String::from))
        .collect())
}

/// Step 12 (section D): which Live models answer about a picture in TEXT, and whether they see it. Each model gets
/// a text session, one JPEG (base64) and `question`, sent two ways: as a live video piece then typed text
/// ("realtime"), and as one turn with the picture and the question ("turn"). A model that takes no TEXT is asked again
/// in a speech session and read from its transcript (the audio dropped). Per try: model, mode, way, the text, audio
/// seen, seconds from the question to the first text and to the turn's end, and why it closed. No key in it.
pub fn text_check(keys: Vec<String>, jpeg: &str, question: &str) -> Result<Vec<Value>, String> {
    let first_key = keys.first().cloned().ok_or("no Gemini key")?;
    let mut out = Vec::new();
    for model in live_models(&first_key)? {
        for turn in [false, true] {
            let r = ask_once(&keys, &model, true, turn, jpeg, question);
            let no_text = r["closed"]
                .as_str()
                .is_some_and(|w| w.contains("response modalities"));
            out.push(r);
            if no_text {
                out.push(ask_once(&keys, &model, false, turn, jpeg, question));
            }
        }
    }
    Ok(out)
}

/// A picture whose content is known (grey, a white square top left, a blue square bottom right) as a PNG (base64):
/// what a model says about it can be checked.
pub fn known_picture() -> String {
    use base64::Engine;
    let (w, h) = (800u32, 450u32);
    let mut img = image::RgbImage::from_pixel(w, h, image::Rgb([90, 90, 90]));
    for y in 40..170 {
        for x in 40..170 {
            img.put_pixel(x, y, image::Rgb([255, 255, 255]));
            img.put_pixel(w - x, h - y, image::Rgb([30, 60, 230]));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Png);
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

/// One question about one picture to one Live model (`text`: a text session, else speech read from its transcript;
/// `turn`: picture and question as one turn, else a live video piece then typed text).
fn ask_once(
    keys: &[String],
    model: &str,
    text: bool,
    turn: bool,
    jpeg: &str,
    question: &str,
) -> Value {
    let (tx, rx) = mpsc::channel();
    let setup = Setup {
        model: model.to_string(),
        text,
        ..Default::default()
    };
    let s = Session::start(LIVE_URL, keys.to_vec(), setup, move |e| {
        let _ = tx.send(e);
    });
    let (mut said, mut audio, mut why) = (String::new(), 0usize, String::new());
    let (mut asked, mut first, mut done) = (None::<Instant>, None, None);
    let until = Instant::now() + Duration::from_secs(40);
    while Instant::now() < until {
        match rx.recv_timeout(Duration::from_secs(40)) {
            Ok(Event::Ready { .. }) => {
                if turn {
                    s.send(Out::Ask {
                        jpegs: vec![jpeg.to_string()],
                        text: question.to_string(),
                    });
                } else {
                    s.send(Out::Frame(jpeg.to_string()));
                    s.send(Out::Text(question.to_string()));
                }
                asked = Some(Instant::now());
            }
            Ok(Event::Said(t)) => {
                first.get_or_insert(asked.map(|a| a.elapsed().as_secs_f64()));
                said.push_str(&t)
            }
            Ok(Event::Audio(a)) => audio += a.len(),
            Ok(Event::TurnDone) if !said.is_empty() || audio > 0 => {
                done = asked.map(|a| a.elapsed().as_secs_f64());
                break;
            }
            Ok(Event::Closed(w)) => {
                why = w;
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    s.stop();
    let hide = |t: &str| {
        keys.iter()
            .fold(t.to_string(), |t, k| t.replace(k.as_str(), "[key]"))
    };
    json!({
        "model": model,
        "mode": if text { "text" } else { "transcript" },
        "way": if turn { "turn" } else { "realtime" },
        "text": said.trim(),
        "audioChars": audio,
        "firstTextSecs": first.flatten(),
        "turnSecs": done,
        "closed": hide(&why),
    })
}

/// The screen as a PNG (base64): the main screen, through the screen helper where this process has no screen.
pub fn screen_png() -> Result<String, String> {
    let v = crate::screen::run(
        "see",
        &json!({"maxSide": FRAME_SIDE, "windowsDeep": 0, "maxElements": 0}),
    )?;
    let seen: crate::screen::Seen = serde_json::from_value(v).map_err(|e| e.to_string())?;
    let screens = seen.screens.iter().filter(|s| !s.png.is_empty());
    let pick = screens
        .clone()
        .find(|s| s.primary)
        .or_else(|| screens.clone().next());
    pick.map(|s| s.png.clone()).ok_or_else(|| {
        seen.notes
            .first()
            .cloned()
            .unwrap_or_else(|| "no screen picture".into())
    })
}

/// Sends screen frames into the session until it ends: one look every FRAME_EVERY, sent when the gate lets it
/// through, none while `paused`. `shoot` gives a PNG in base64 (screen_png, or a test's pictures).
pub fn feed_frames(
    session: Session,
    paused: Arc<AtomicBool>,
    shoot: impl Fn() -> Result<String, String> + Send + 'static,
    every: Duration,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("live-frames".into())
        .spawn(move || {
            let mut gate = FrameGate::default();
            while session.running() {
                if !paused.load(Ordering::SeqCst)
                    && let Ok(png) = shoot()
                    && crate::screen::Frame::of_png(&png)
                        .is_ok_and(|f| gate.take(f, Instant::now()))
                    && let Ok(jpeg) = png_to_jpeg(&png, FRAME_SIDE)
                    && !session.send(Out::Frame(jpeg))
                {
                    return;
                }
                std::thread::sleep(every);
            }
        })
        .expect("live frames thread")
}

#[cfg(test)]
#[path = "gemini_live_tests.rs"]
mod tests;
