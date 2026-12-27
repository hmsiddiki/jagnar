//! Live mode's running session (docs/PLAN-LIVE-MODE.md step 5): the Gemini Live session, the voice helper's
//! microphone and speaker, the screen frames and the tools, joined. One at a time; the master starts and stops it, and
//! the windows following the voice get `{"ev": "live", ...}` events.

use crate::gemini_live::{Event, Out, Session, Setup};
use crate::live_tools::{Action, Tools};
use crate::voice::Voice;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Starts a screen job for the live model: the goal, and what to call with the job's last status when it ends.
pub type JobFn =
    Arc<dyn Fn(&str, Box<dyn Fn(&Value) + Send + Sync>) -> Result<Value, String> + Send + Sync>;

/// What live mode is told to be.
pub const SYSTEM: &str = "You are Jagnar, the user's assistant on their computer, in live mode: you hear the user \
and see their screen (a frame about once a second while it changes). Speak short and plain, in the language the user \
speaks. Help with what is on the screen. To act: call look for the numbered controls, then act with command lines; for \
anything with several steps, sending, signing in, forms or anything risky, call do_on_screen with the whole goal. When \
the screen worker asks the user something, it has been said aloud already: wait for the user's answer and pass it on \
with answer_job. Never say something was done unless a tool answered Done or the screen shows it. Asked who made you: \
the Jagnar Team (jagnar.com).";

struct Running {
    session: Session,
    paused: Arc<AtomicBool>,
}

/// Live mode in Jagnar's own voice (the default; a Gemini voice picked in Settings speaks Gemini's audio instead):
/// Gemini's words, as its transcript comes in pieces, are said by the voice helper's own speech, a whole sentence at a
/// time (a piece alone is often half a word). Gemini's audio is not played then.
#[derive(Default)]
pub struct OwnVoice {
    /// The answer being said ("live<n>"), once its first sentence went out.
    id: Option<String>,
    buf: String,
    n: u64,
}

impl OwnVoice {
    /// A piece of Gemini's words: the voice commands for the whole sentences ready.
    pub fn said(&mut self, piece: &str) -> Vec<Value> {
        self.buf = join_piece(&self.buf, piece);
        let Some(cut) = sentence_end(&self.buf) else {
            return vec![];
        };
        let rest = self.buf.split_off(cut);
        let ready = std::mem::replace(&mut self.buf, rest.trim_start().to_string());
        self.send(ready.trim(), false)
    }

    /// Gemini's turn ended: the rest is said and the answer ends.
    pub fn turn_done(&mut self) -> Vec<Value> {
        let rest = std::mem::take(&mut self.buf);
        let out = if self.id.is_some() || !rest.trim().is_empty() {
            self.send(rest.trim(), true)
        } else {
            vec![]
        };
        self.id = None;
        out
    }

    /// The user spoke over it: what was queued is dropped; the command that stops the speech.
    pub fn cut(&mut self) -> Value {
        self.id = None;
        self.buf.clear();
        json!({"cmd": "stop"})
    }

    fn send(&mut self, text: &str, last: bool) -> Vec<Value> {
        match &self.id {
            Some(id) => vec![json!({"cmd": "more", "id": id, "text": text, "last": last})],
            None if text.is_empty() => vec![],
            None => {
                self.n += 1;
                let id = format!("live{}", self.n);
                self.id = (!last).then(|| id.clone());
                vec![
                    json!({"cmd": "speak", "id": id, "text": text, "then_listen": false, "more": !last}),
                ]
            }
        }
    }
}

/// Joins a transcript piece to the text so far (pieces carry their own spaces most of the time).
fn join_piece(sofar: &str, piece: &str) -> String {
    if sofar.is_empty() {
        return piece.trim_start().to_string();
    }
    let glued = sofar.ends_with(char::is_whitespace)
        || piece.starts_with(|c: char| c.is_whitespace() || ",.!?;:".contains(c));
    if glued {
        format!("{sofar}{piece}")
    } else {
        format!("{sofar} {piece}")
    }
}

/// Where the whole sentences in `t` end (after the last end mark followed by a space); a long run with no end mark
/// is cut after its last comma, so a long sentence does not wait to be said.
fn sentence_end(t: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let mut end = None;
    for w in chars.windows(2) {
        let ((i, c), (_, next)) = (w[0], w[1]);
        if matches!(c, '.' | '!' | '?' | ';' | '।' | '。') && next.is_whitespace() {
            end = Some(i + c.len_utf8());
        }
    }
    if end.is_none() && t.len() > 200 {
        end = t.rfind(',').map(|i| i + 1);
    }
    end
}

/// Talking over Jagnar's speech. Gemini makes the speech faster than it is played: its turn often ends while seconds of
/// it are still queued at the speaker, and the user's words after that are a new turn to it, with no "interrupted"
/// (2026-12-24, Zorin: "stop" was heard and the story went on). The first words heard after its turn ended drop the
/// speech still queued. Not before the turn ends: a late piece of the user's last words must not cut a fresh answer
/// (while Gemini still makes the speech, its own "interrupted" stops it).
#[derive(Default)]
pub struct TalkOver(AtomicBool);

impl TalkOver {
    /// Speech of Jagnar's came: a turn being made.
    pub fn speech(&self) {
        self.0.store(false, Ordering::SeqCst);
    }

    /// Gemini's turn ended (its speech may still be playing).
    pub fn turn_done(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// The user's words came: whether the speech still queued is to be dropped (once per ended turn).
    pub fn heard(&self) -> bool {
        self.0.swap(false, Ordering::SeqCst)
    }
}

fn running() -> &'static Mutex<Option<Running>> {
    static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
    &RUNNING
}

fn lock() -> std::sync::MutexGuard<'static, Option<Running>> {
    running().lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether live mode is on, and paused.
pub fn state() -> Value {
    match lock().as_ref() {
        Some(r) if r.session.running() => {
            json!({"on": true, "paused": r.paused.load(Ordering::SeqCst)})
        }
        _ => json!({"on": false, "paused": false}),
    }
}

/// Stops live mode; says whether it was on.
pub fn stop() -> bool {
    match lock().take() {
        Some(r) => {
            r.session.stop();
            true
        }
        None => false,
    }
}

/// Pauses or resumes the screen frames (the voice goes on).
pub fn pause(on: bool) -> Value {
    if let Some(r) = lock().as_ref() {
        r.paused.store(on, Ordering::SeqCst);
    }
    state()
}

/// How live mode reaches the rest of Jagnar (the master puts in the real ones; tests put in fakes).
pub struct Parts {
    pub voice: Arc<Voice>,
    /// The Gemini Live address (gemini_live::LIVE_URL, or a test server).
    pub url: String,
    pub keys: Vec<String>,
    pub screen: crate::live_tools::ScreenFn,
    /// A screen picture as PNG base64 for the frames.
    pub shoot: Box<dyn Fn() -> Result<String, String> + Send + Sync>,
    pub job: JobFn,
    pub frame_every: Duration,
}

/// Starts live mode (a running one is stopped first). `voice` and `model` are the user's picks ("" = defaults).
/// `voice_name` "" = Jagnar's own voice speaks (Gemini's words through the voice helper); a Gemini voice's name = that
/// voice's audio is played.
pub fn start(parts: Parts, voice_name: &str, model: &str) -> Result<Value, String> {
    start_with(parts, voice_name, model, true)
}

/// `start`; `need_voice` false only in tests (no voice helper runs there).
fn start_with(
    parts: Parts,
    voice_name: &str,
    model: &str,
    need_voice: bool,
) -> Result<Value, String> {
    stop();
    if parts.keys.is_empty() {
        return Err(
            "Live mode needs a Google AI Studio key (free): add one in Settings, Models.".into(),
        );
    }
    let voice = parts.voice.clone();
    // The session is made after the microphone is turned over to it (a voice that is off says so first).
    let slot: Arc<Mutex<Option<Session>>> = Arc::new(Mutex::new(None));
    let mic_slot = slot.clone();
    let turned = voice.live(Some(Arc::new(move |b64| {
        if let Some(s) = mic_slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            s.send(Out::Audio(b64));
        }
    })));
    if let (Err(e), true) = (turned, need_voice) {
        let _ = voice.live(None);
        return Err(format!("Live mode needs the voice on: {e}"));
    }
    let tools = Arc::new(Mutex::new(Tools::new(parts.screen)));
    let paused = Arc::new(AtomicBool::new(false));
    let talk_over = Arc::new(TalkOver::default());
    let own_voice = voice_name
        .trim()
        .is_empty()
        .then(|| Arc::new(Mutex::new(OwnVoice::default())));
    let setup = Setup {
        model: model.to_string(),
        voice: voice_name.to_string(),
        system: SYSTEM.to_string(),
        tools: crate::live_tools::declarations(),
        text: false,
    };
    let on_slot = slot.clone();
    let (v, t, job, frames_paused) = (
        voice.clone(),
        tools.clone(),
        parts.job.clone(),
        paused.clone(),
    );
    let shoot = Arc::new(parts.shoot);
    let frame_every = parts.frame_every;
    let over = talk_over.clone();
    let own = own_voice.clone();
    let session = Session::start(&parts.url, parts.keys, setup, move |ev| {
        let session = on_slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        on_event(
            ev,
            session,
            &v,
            &t,
            &job,
            &frames_paused,
            &shoot,
            frame_every,
            &over,
            own.as_deref(),
        );
    });
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.clone());
    voice.tell(&json!({"ev": "live", "state": "connecting"}));
    *lock() = Some(Running { session, paused });
    Ok(state())
}

#[allow(clippy::too_many_arguments)]
fn on_event(
    ev: Event,
    session: Option<Session>,
    voice: &Arc<Voice>,
    tools: &Arc<Mutex<Tools>>,
    job: &JobFn,
    paused: &Arc<AtomicBool>,
    shoot: &Arc<Box<dyn Fn() -> Result<String, String> + Send + Sync>>,
    frame_every: Duration,
    talk_over: &TalkOver,
    own_voice: Option<&Mutex<OwnVoice>>,
) {
    let own = || own_voice.map(|o| o.lock().unwrap_or_else(|e| e.into_inner()));
    // The speech stops: Gemini's audio queued, or Jagnar's own voice.
    let hush = |voice: &Voice| match own() {
        Some(mut o) => {
            let _ = voice.send(&o.cut());
        }
        None => {
            let _ = voice.stop_pcm();
        }
    };
    match ev {
        Event::Ready { resumed } => {
            eprintln!("live: ready (resumed: {resumed})");
            voice.tell(&json!({"ev": "live", "state": "watching", "resumed": resumed}));
            if let (false, Some(s)) = (resumed, session.clone()) {
                let shoot = shoot.clone();
                crate::gemini_live::feed_frames(
                    s.clone(),
                    paused.clone(),
                    move || shoot(),
                    frame_every,
                );
                watch_job_questions(s, tools.clone(), voice.clone());
            }
        }
        Event::Audio(b64) => {
            talk_over.speech();
            // In Jagnar's own voice, Gemini's audio is not played (its words are said instead).
            if own_voice.is_none() {
                let _ = voice.play_pcm(&b64);
            }
        }
        Event::Interrupted => {
            eprintln!("live: interrupted by the user");
            hush(voice);
        }
        Event::Heard(text) => {
            eprintln!("live: heard {} characters", text.chars().count());
            tools.lock().unwrap_or_else(|e| e.into_inner()).heard();
            if talk_over.heard() {
                eprintln!("live: the user talked over the speech: what was left of it is dropped");
                hush(voice);
            }
            voice.tell(&json!({"ev": "live_heard", "text": text}));
        }
        Event::Said(text) => {
            eprintln!("live: said {} characters", text.chars().count());
            if let Some(mut o) = own() {
                for c in o.said(&text) {
                    let _ = voice.send(&c);
                }
            }
            voice.tell(&json!({"ev": "live_said", "text": text}));
        }
        Event::TurnDone => {
            talk_over.turn_done();
            if let Some(mut o) = own() {
                for c in o.turn_done() {
                    let _ = voice.send(&c);
                }
            }
            voice.tell(&json!({"ev": "live_turn"}));
        }
        Event::ToolCall { id, name, args } => {
            eprintln!("live: tool call {name} {}", short(&args.to_string()));
            let Some(s) = session else { return };
            let (tools, job, voice) = (tools.clone(), job.clone(), voice.clone());
            // Tools take time (a look reads every control): never on the session's own thread.
            std::thread::spawn(move || {
                let action = tools
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .call(&name, &args);
                voice.tell(&json!({"ev": "live_tool", "name": name}));
                let result = act_on(action, &s, &job);
                eprintln!("live: tool {name} gave {}", short(&result.to_string()));
                s.send(Out::ToolResult { id, name, result });
            });
        }
        Event::Closed(why) => {
            eprintln!("live: closed: {why}");
            let _ = voice.live(None);
            hush(voice);
            // A session that ended by itself is no longer the running one.
            let mut r = lock();
            if r.as_ref().is_some_and(|r| !r.session.running()) {
                *r = None;
            }
            voice.tell(&json!({"ev": "live", "state": "off", "why": why}));
        }
        Event::ToolCancel(ids) => eprintln!("live: tool calls cancelled: {ids:?}"),
        Event::GoAway => eprintln!("live: goAway (resuming)"),
        Event::Handle(_) => {}
    }
}

/// A log line's piece of text: at most 160 characters, on one line.
fn short(t: &str) -> String {
    let one = t.replace('\n', " ");
    match one.char_indices().nth(160) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

/// Does what a tool call asked beyond an answer; gives the answer for the model.
fn act_on(action: Action, s: &Session, job: &JobFn) -> Value {
    match action {
        Action::Answer(v) => v,
        Action::StartJob(goal) => {
            let back = s.clone();
            let ended: Box<dyn Fn(&Value) + Send + Sync> = Box::new(move |st| {
                back.send(Out::Text(format!(
                    "(Jagnar: the screen job ended.) {}",
                    crate::screen_loop::agent_text(st)
                )));
            });
            match job(&goal, ended) {
                Ok(_) => {
                    json!("Started. You are told when it ends; tell the user it is working on it.")
                }
                Err(e) => json!(format!("Error: {e}")),
            }
        }
        Action::AnswerJob(yes) => {
            if crate::screen_loop::answer(yes, None) {
                json!("Passed on.")
            } else {
                json!("The screen worker was not waiting for an answer any more.")
            }
        }
        Action::StopJob => json!(if crate::screen_loop::stop() {
            "Stopped."
        } else {
            "No job was running."
        }),
        Action::StopLive => {
            let s = s.clone();
            std::thread::spawn(move || {
                // The goodbye is said first.
                std::thread::sleep(Duration::from_secs(3));
                s.stop();
            });
            json!("Live mode ends in a moment; say goodbye briefly.")
        }
    }
}

/// While the session runs: when the screen worker asks the user something, the model is told (the question was said
/// aloud already) and the tools start waiting for the user's spoken answer.
fn watch_job_questions(s: Session, tools: Arc<Mutex<Tools>>, voice: Arc<Voice>) {
    std::thread::spawn(move || {
        let mut last = String::new();
        while s.running() {
            let st = crate::screen_loop::status();
            let asking = st["asking"].as_str().unwrap_or("").trim().to_string();
            if !asking.is_empty() && asking != last {
                tools.lock().unwrap_or_else(|e| e.into_inner()).job_asked();
                s.send(Out::Text(format!(
                    "(Jagnar: the screen worker asked the user, aloud: \"{asking}\". Do not repeat it; wait for the user's answer, then call answer_job.)"
                )));
                voice.tell(&json!({"ev": "live_job_asks", "text": asking}));
            }
            last = asking;
            std::thread::sleep(Duration::from_millis(300));
        }
    });
}

#[cfg(test)]
#[path = "live_mode_tests.rs"]
mod tests;
