//! The helper's loop: wait for the wake word (or a "listen" from Jagnar), listen until the user stops talking, say
//! what was heard, speak what Jagnar answers, and listen again for a follow-up until the user goes quiet. Jagnar talks
//! to it with one JSON object per line on stdin; it answers the same way on stdout.
//!
//! Commands: {"cmd":"listen","why":"button"}, {"cmd":"speak","id":"1","text":"...","then_listen":true},
//! {"cmd":"more","id":"1","text":"...","last":false} (S3: more of an answer that is still being written; "speak" with
//! "more":true starts it), {"cmd":"stop"}, {"cmd":"mute","on":true}, {"cmd":"config", ...Settings fields}, {"cmd":"quit"}.
//! Events: ready, wake, listening, speech, level, heard, nothing, speaking, spoke, idle, muted, error.
//!
//! The microphone is open only while it is needed: while the wake word is on (and not muted), or while listening.

use crate::audio::{self, Mic, Playing, RATE};
use crate::check;
use crate::engine::{self, Mouth, Vad};
use crate::spot::Spotter;
use crate::voxlock::{PRINT_SECS, Prints};
use crate::warm::{WarmEars, WarmMouth, warm_for};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// Listen for "Hey Jagnar".
    pub wake: bool,
    /// The microphone's name; empty = the system's default.
    pub mic: String,
    /// The speaker's name; empty = the system's default.
    pub speaker: String,
    /// The voice (0..9 in the default model).
    pub voice: i32,
    pub speed: f32,
    /// The language spoken back ("en", ...).
    pub speak_lang: String,
    /// The language listened for; empty = found by itself.
    pub listen_lang: String,
    /// What stops the voice while it talks: "wake" (the wake word; safe with speakers) or "any" (any speech; for
    /// headphones, where the voice cannot hear itself).
    pub barge_in: String,
    /// How long it waits for the user to start talking before the conversation ends.
    pub quiet_ms: u64,
    /// What it calls the user when it answers the wake word ("Yes, boss?"); empty: no name.
    pub user_name: String,
    /// "simple" (the small listener in the first download) or "extended" (the bigger one, fetched when chosen).
    pub listener: String,
    /// Hearing online with the user's own key: "groq" or "deepgram"; empty = this computer's listener (cloud.rs).
    /// The local listener stays the fallback.
    pub online: String,
    /// Take room noise out of the microphone (older setting; `noise` wins when set).
    pub denoise: bool,
    /// Clean room noise: "off", "light" (RNNoise) or "strong" (DPDFNet, fetched when chosen); empty = from `denoise`.
    pub noise: String,
    /// Tests: keep each piece of speech it hears as a sound file (in "heard" next to the models), so listeners can be
    /// measured on the real microphone later (never on for users).
    pub keep_heard: bool,
    /// How long a pause ends what the user says (ms). Shorter pauses are part of the same talk, so a long brief of
    /// several minutes is heard whole.
    pub pause_ms: u64,
    /// How the user's own "Hey Jagnar" is written by the listener, taught in Settings (see engine::taught_wake).
    pub wake_words: Vec<String>,
    /// The user's own calling name, besides "Jagnar" (one; empty = none). Heard by its sounds (spot.rs).
    pub wake_name: String,
    /// The silence that ends what the user is saying.
    pub end_silence: f32,
    /// Tests: say what was heard while waiting for the wake word, and the microphone's level (never on for users).
    pub debug: bool,
    /// Keep listening (a long conversation, owner 2026-12-02): no wake word needed and quiet never ends the talk; it
    /// stays on until the user says stop (the window switches it off).
    pub stay: bool,
    /// Names and words the user says that a listener may not know ("Dhaka Post"; Settings, Voice): given to the
    /// online listener as hints, so they are written right.
    pub hear_names: Vec<String>,
    /// Words learned as misheard (Settings, Voice); their right forms are hints too while learning is on.
    pub misheard: Vec<Misheard>,
    pub learn_misheard: bool,
    /// M2 (docs/PLAN-MOOD.md): hear the user's mood from the sound of their voice (only a mood word goes on).
    pub hear_mood: bool,
    /// "Only my voice": once the user's print is ready (voxlock.rs), speech in other voices (a TV, other people) is
    /// let go: it neither wakes it nor goes into a talk.
    pub only_me: bool,
    /// Only listening (the chat's microphone with the voice off): only the speech finder and the listener are
    /// needed, so nothing that speaks, wakes or tells voices apart is loaded or fetched.
    pub listen_only: bool,
}

/// One word learned as misheard: how the listener wrote it and what the user meant.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Misheard {
    pub heard: String,
    pub meant: String,
}

/// The hints for the online listener: Jagnar, the user's calling name, their names and words, and (while learning
/// is on) the right forms of misheard words; each once, at most 50 (Deepgram takes up to 100 key terms).
pub fn hint_names(s: &Settings) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let learned = s
        .misheard
        .iter()
        .filter(|_| s.learn_misheard)
        .map(|m| m.meant.clone());
    for n in ["Jagnar".to_string(), s.wake_name.clone()]
        .into_iter()
        .chain(s.hear_names.iter().cloned())
        .chain(learned)
    {
        let n = n.trim().to_string();
        if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) && out.len() < 50 {
            out.push(n);
        }
    }
    out
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            wake: true,
            mic: String::new(),
            speaker: String::new(),
            voice: 0,
            speed: 1.05,
            speak_lang: "en".into(),
            listen_lang: String::new(),
            barge_in: "wake".into(),
            quiet_ms: 8000,
            user_name: String::new(),
            listener: "simple".into(),
            online: String::new(),
            denoise: true,
            noise: String::new(),
            keep_heard: false,
            pause_ms: 1500,
            wake_words: Vec::new(),
            wake_name: String::new(),
            end_silence: 0.9,
            debug: false,
            stay: false,
            hear_names: Vec::new(),
            misheard: Vec::new(),
            learn_misheard: false,
            hear_mood: true,
            only_me: false,
            listen_only: false,
        }
    }
}

#[derive(Deserialize, Debug)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Cmd {
    Listen {
        #[serde(default)]
        why: String,
    },
    Speak {
        #[serde(default)]
        id: String,
        text: String,
        #[serde(default)]
        then_listen: bool,
        /// S3: more of this answer follows ("more" commands); it does not end when these sentences run out.
        #[serde(default)]
        more: bool,
        /// M3: how it is said ("warm", "cheerful", "calm", "serious", "gentle"; "" = plain).
        #[serde(default)]
        tone: String,
    },
    /// S3: the next sentences of the answer being spoken; "last" when the answer is complete.
    More {
        #[serde(default)]
        id: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        last: bool,
    },
    Stop,
    Mute {
        on: bool,
    },
    /// The online listeners' keys (kept in memory only).
    Keys {
        #[serde(default)]
        deepgram: String,
        #[serde(default)]
        groq: String,
    },
    Config(Settings),
    /// S5: which of the choices what was said means, if it is sure ({"ev":"meaning"} answers; meaning.rs).
    Meaning {
        #[serde(default)]
        id: String,
        text: String,
        choices: Vec<crate::meaning::Choice>,
        #[serde(default)]
        min: Option<f32>,
        #[serde(default)]
        gap: Option<f32>,
    },
    /// S5: the choices made ready while the user is still talking.
    MeaningWarm {
        choices: Vec<crate::meaning::Choice>,
    },
    /// The voice check (docs/PLAN-VOICE-CHECK.md): one step ("quiet", "voice", "echo", "talk_over"), "advise" (what
    /// to change from the steps so far) or "reset" (a new check).
    Check {
        step: String,
    },
    /// The system's microphone level, after the user said yes (V4): changed by change_db, or set to set_db (undo);
    /// neither: only read.
    MicLevel {
        #[serde(default)]
        change_db: Option<f32>,
        #[serde(default)]
        set_db: Option<f32>,
    },
    /// Live mode (docs/PLAN-LIVE-MODE.md): on = the cleaned microphone goes out as "pcm" events (16 kHz, 16-bit,
    /// base64) and nothing is heard here; off = back to the usual listening.
    Live {
        on: bool,
    },
    /// Live mode: play this speech (16-bit PCM, base64) at `rate` (Gemini Live: 24000).
    Pcm {
        b64: String,
        #[serde(default = "live_rate")]
        rate: i32,
    },
    /// Live mode: drop the speech still queued (the user spoke over it).
    PcmStop,
    Quit,
}

fn live_rate() -> i32 {
    24000
}

/// Live mode: 16-bit little-endian PCM in base64, from samples in -1..1.
pub(crate) fn pcm16_b64(samples: &[f32]) -> String {
    use base64::Engine;
    let mut b = Vec::with_capacity(samples.len() * 2);
    for x in samples {
        b.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// Live mode: samples from 16-bit little-endian PCM in base64 (empty when it is not base64).
pub(crate) fn b64_pcm16(b64: &str) -> Vec<f32> {
    use base64::Engine;
    let b = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .unwrap_or_default();
    b.chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
        .collect()
}

/// Live mode: microphone sound goes out in pieces of this many samples (100 ms), not one line per device callback.
const LIVE_PIECE: usize = RATE as usize / 10;

enum Msg {
    Audio(Vec<f32>),
    Cmd(Cmd),
    Bad(String),
    Eof,
}

pub fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

enum Mode {
    Idle,
    /// Listening for what the user says.
    Listening {
        since: Instant,
        spoke: bool,
        why: String,
        /// What was heard so far, piece by piece (each piece is read as soon as it ends).
        parts: Vec<String>,
        lang: String,
        /// When the last piece ended.
        last_end: Option<Instant>,
    },
    /// What was heard went to Jagnar; waiting for its answer.
    Waiting {
        since: Instant,
    },
    /// `open_until`: more of the answer is still coming (S3); it stops waiting for it at that time.
    Speaking {
        id: String,
        left: VecDeque<String>,
        then_listen: bool,
        talk_since: Option<Instant>,
        open_until: Option<Instant>,
        tone: crate::mood::Tone,
    },
}

enum Out {
    Real(Playing),
    /// Test runs: no speaker; the speech "plays" for as long as it lasts.
    Fake {
        until: Instant,
    },
}

impl Out {
    fn push(&mut self, samples: &[f32], rate: i32) {
        match self {
            Out::Real(p) => p.push(samples),
            Out::Fake { until } => {
                let start = (*until).max(Instant::now());
                *until = start + Duration::from_secs_f32(samples.len() as f32 / rate as f32);
            }
        }
    }
    fn stop(&mut self) {
        match self {
            Out::Real(p) => p.stop(),
            Out::Fake { until } => *until = Instant::now(),
        }
    }
    fn done(&self) -> bool {
        match self {
            Out::Real(p) => p.done(),
            Out::Fake { until } => Instant::now() >= *until,
        }
    }
    /// Roughly how much is still to play.
    fn left_secs(&self) -> f32 {
        match self {
            Out::Real(p) => {
                if p.done() {
                    0.0
                } else {
                    0.5
                }
            }
            Out::Fake { until } => until
                .saturating_duration_since(Instant::now())
                .as_secs_f32(),
        }
    }
}

pub struct Options {
    pub models: PathBuf,
    pub settings: Settings,
    /// Test runs: this sound file is the microphone (then silence).
    pub input_wav: Option<PathBuf>,
    /// Test runs: nothing is played.
    pub no_speaker: bool,
}

/// Whether a running microphone should be opened again: it reported an error, or its stream delivered nothing for
/// 5 s (a device Windows dropped; silence is delivered and does not count). Never while the user is talking, and at most once per 10 s.
fn mic_needs_reopen(
    failed: bool,
    quiet: Duration,
    since_reopen: Option<Duration>,
    listening: bool,
) -> bool {
    if listening || since_reopen.is_some_and(|d| d < Duration::from_secs(10)) {
        return false;
    }
    failed || quiet >= Duration::from_secs(5)
}

/// The noise cleaning the settings ask for.
pub fn noise_of(s: &Settings, models: &Path) -> audio::Noise {
    match s.noise.as_str() {
        "off" => audio::Noise::Off,
        "strong" => audio::Noise::Strong(crate::models::path(
            models,
            crate::models::DPDFNET.dir,
            crate::models::DPDFNET.file,
        )),
        "light" => audio::Noise::Light,
        _ if s.denoise => audio::Noise::Light,
        _ => audio::Noise::Off,
    }
}

/// The models the settings need.
pub fn want_of(s: &Settings) -> crate::models::Want {
    // The meaning (S5) and mood (M2) models are never needed to start: without them it works as before.
    crate::models::Want {
        extended: s.listener == "extended",
        lang: s.listen_lang.clone(),
        strong_noise: s.noise == "strong",
        meaning: false,
        mood: false,
        listen_only: s.listen_only,
    }
}

/// Tests (`keep_heard`): a piece of speech kept as a sound file; its name is said, with what was heard when known.
fn keep(models: &Path, piece: &[f32], s: &Settings) {
    if !s.keep_heard {
        return;
    }
    let dir = models.parent().unwrap_or(models).join("heard");
    let _ = std::fs::create_dir_all(&dir);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file = dir.join(format!("{ms}.wav"));
    if sherpa_onnx::write(&file.to_string_lossy(), piece, RATE) {
        emit(
            json!({"ev": "kept", "file": file.to_string_lossy(), "secs": piece.len() as f32 / RATE as f32}),
        );
    }
}

pub fn run(opts: Options) -> Result<(), String> {
    let models = opts.models.clone();
    let mut s = opts.settings.clone();
    let started = Instant::now();
    // The big models load when first needed and go after a quiet while (warm.rs).
    let mut mouth = if s.listen_only {
        WarmMouth::silent(&models)
    } else {
        WarmMouth::new(&models)?
    };
    let mut ears = WarmEars::new(&models, &s.listen_lang, s.listener == "extended");
    let warm = warm_for();
    let mut vad = Vad::new(&models, s.end_silence)?;
    let mut spot = if s.listen_only {
        None
    } else {
        spotter(&models, &s.wake_name)
    };
    // S5: loaded on the first question of a talk, on its own thread.
    let meaning = crate::meaning::spawn(models.clone());

    let (tx, rx): (Sender<Msg>, Receiver<Msg>) = mpsc::channel();
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let msg = match serde_json::from_str::<Cmd>(&line) {
                    Ok(c) => Msg::Cmd(c),
                    Err(e) => Msg::Bad(format!("{e}: {line}")),
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
            let _ = tx.send(Msg::Eof);
        });
    }

    let mut muted = false;
    let mut mic: Option<Mic> = None;
    let mut fake_mic = false;
    let (atx, arx) = mpsc::channel::<Vec<f32>>();
    {
        // Audio pieces join the one queue the loop reads.
        let tx = tx.clone();
        std::thread::spawn(move || {
            while let Ok(a) = arx.recv() {
                if tx.send(Msg::Audio(a)).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(wav) = &opts.input_wav {
        fake_mic = true;
        let wave = sherpa_onnx::Wave::read(&wav.to_string_lossy())
            .ok_or("cannot read the test sound file")?;
        let samples = match sherpa_onnx::LinearResampler::create(wave.sample_rate(), RATE) {
            Some(r) if wave.sample_rate() != RATE => r.resample(wave.samples(), true),
            _ => wave.samples().to_vec(),
        };
        let atx = atx.clone();
        // The same cleaning as the microphone (gain, room noise), so it can be tested with a sound file.
        let mut clean = audio::Clean::new(RATE, &noise_of(&s, &models), None)?;
        // Pieces of 100 ms, or what JAGNAR_VOICE_TEST_PIECE_MS says: a Mac headset gives ~10 ms pieces with no gap
        // between them (2026-12-05: keep listening never came back after a turn there).
        let piece_ms = std::env::var("JAGNAR_VOICE_TEST_PIECE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|ms| (1..=1000).contains(ms))
            .unwrap_or(100);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let step = (RATE as u64 * piece_ms / 1000) as usize;
            for chunk in samples.chunks(step) {
                audio::meters().raw.feed(chunk, RATE);
                audio::meters().watch.feed(chunk, RATE);
                if atx.send(clean.take(chunk.to_vec())).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(piece_ms));
            }
            loop {
                if atx.send(vec![0.0; step]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(piece_ms));
            }
        });
    }

    let mut out: Option<Out> = None;
    // Live mode: on, the microphone sound not sent yet, and the live speech playing.
    let mut live = false;
    let mut live_buf: Vec<f32> = Vec::new();
    let mut live_out: Option<Out> = None;
    let mut mode = Mode::Idle;
    let mut last_level = Instant::now();
    let mut level_acc: (f32, usize) = (0.0, 0);
    // The chime when it starts listening for the user, and until when the microphone hears it (not the user).
    let mut chime: Option<Out> = None;
    let mut chime_until = Instant::now();
    let mut was_listening = false;
    let mut mic_error = String::new();
    // When the microphone was last reopened because it heard nothing or failed (at most once per 10 s).
    let mut mic_reopened: Option<Instant> = None;
    // Devices come and go (a headset connects): looked at every few seconds; the microphone on "system default"
    // follows the system's default, and the lists in Settings follow.
    let mut devices_at = Instant::now();
    let mut devices_seen = (
        audio::input_names(),
        audio::output_names(),
        audio::default_names(),
    );
    // How loud its own speech is as it plays (for the window's assistant orb): (when, level), and when the queued
    // speech ends.
    let mut out_env: VecDeque<(Instant, f32)> = VecDeque::new();
    let mut play_clock = Instant::now();
    // Voice fingerprints (voxlock.rs): loaded on the first wake or speech, let go with the listener. While it speaks,
    // the user's speech so far and how much of it was already looked at.
    let mut prints: Option<Prints> = None;
    // Only listening: the voice prints' model is not fetched, so it is never tried.
    let mut prints_failed = s.listen_only;
    let mut talk_buf: Vec<f32> = Vec::new();
    // The user's speech in the talk being heard (at most 20 s), so the heard talk says whether it was their voice
    // (Jagnar's voice hands: a payment's yes counts only in the user's own voice).
    let mut talk_audio: Vec<f32> = Vec::new();
    let mut talk_checked = 0usize;
    let mut talk_over = false;
    let mut talk_pre: VecDeque<f32> = VecDeque::new();
    // The stop words and names while it speaks (loaded on first need, let go with the listener).
    let mut stopper: Option<Spotter> = None;
    // Checks in a row that found the user's voice: two are needed (one alone was the fading echo once).
    let mut talk_yes = 0u32;
    // The sentence last made for playing: when the user cuts in, it may be the one they cut off.
    let mut last_sentence = String::new();
    // Each finished talk is a turn; an answer made for an older turn is not spoken (owner 2026-12-02: it answered
    // while the user was still talking). What was heard is kept until the answer starts, so talk that goes on after a
    // pause carries on from it.
    let mut turn: u64 = 0;
    let mut heard_parts: (Vec<String>, String) = (Vec::new(), String::new());
    let mut more_since: Option<Instant> = None;
    // When the loop last looked at the clock-driven things (quiet, keep listening, resting the models).
    let mut ticked = Instant::now();
    // M2: the mood model (held with the listener) and the moods of this talk's pieces.
    let mut warm_mood = crate::mood::WarmMood::default();
    let mut talk_moods: Vec<Option<&'static str>> = Vec::new();
    // Only my voice: the last finished speech was another voice (a TV); its ongoing sound then neither keeps the talk
    // open nor counts as the user speaking.
    let mut other_voice = false;
    // The voice check's numbers so far, and the live watch (V7): its own voice heard while it spoke this minute,
    // when the watch last looked, and when each issue was last told.
    let mut check_numbers = check::Numbers::default();
    let mut self_heard = 0u32;
    let mut watch_at = Instant::now();
    let mut watch_told: std::collections::HashMap<&'static str, Instant> = Default::default();

    emit(json!({
        "ev": "ready",
        "voices": mouth.voices,
        "inputs": audio::input_names(),
        "outputs": audio::output_names(),
        "load_ms": started.elapsed().as_millis() as u64,
    }));

    loop {
        // The microphone is open only while it is needed.
        let need_mic = !muted && (s.wake || live || !matches!(mode, Mode::Idle));
        if !fake_mic {
            if need_mic && mic.is_none() {
                match audio::start_mic(&s.mic, noise_of(&s, &models), atx.clone()) {
                    Ok(m) => {
                        emit(
                            json!({"ev": "mic", "on": true, "name": m.name, "speaker": speaker_name(&s)}),
                        );
                        mic_error.clear();
                        mic = Some(m);
                    }
                    Err(e) => {
                        // Said once, not at every try.
                        if e != mic_error {
                            emit(json!({"ev": "error", "msg": e}));
                            mic_error = e;
                        }
                        // Do not try again in a tight loop.
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            } else if !need_mic && mic.is_some() {
                mic = None;
                emit(json!({"ev": "mic", "on": false}));
            } else if let Some(m) = &mic {
                let listening = matches!(mode, Mode::Listening { .. });
                if mic_needs_reopen(
                    m.health.failed(),
                    m.health.quiet_for(),
                    mic_reopened.map(|t| t.elapsed()),
                    listening,
                ) {
                    eprintln!(
                        "microphone reopened: {}",
                        if m.health.failed() {
                            "it reported an error"
                        } else {
                            "nothing delivered for 5 s"
                        }
                    );
                    mic_reopened = Some(Instant::now());
                    // Opened again on the next turn of the loop.
                    mic = None;
                }
            }
        }

        if devices_at.elapsed() >= Duration::from_secs(3) && !fake_mic {
            devices_at = Instant::now();
            let now = (
                audio::input_names(),
                audio::output_names(),
                audio::default_names(),
            );
            if now != devices_seen {
                emit(
                    json!({"ev": "devices", "inputs": now.0, "outputs": now.1, "default_input": now.2.0, "default_output": now.2.1}),
                );
                // The microphone it follows changed (the default one, or a headset the sound now goes to): it opens
                // the new one (not mid-talk). A microphone chosen in Settings stays.
                let follows = |d: &(Vec<String>, Vec<String>, (String, String))| {
                    audio::following_mic(&d.0, &d.2.0, &d.2.1)
                };
                if s.mic.is_empty()
                    && follows(&now) != follows(&devices_seen)
                    && !matches!(mode, Mode::Listening { .. })
                {
                    mic = None;
                }
                devices_seen = now;
            }
        }

        // A soft chime each time it starts listening for the user, so they hear that it does.
        let now_listening = matches!(mode, Mode::Listening { .. });
        if now_listening && !was_listening {
            talk_moods.clear();
        }
        // No chime in the middle of what the user is already saying.
        // No chime when the user cut in: they are talking already.
        // No chime when it keeps listening by itself (keep listening): only after its own answers.
        let mid_talk = matches!(&mode, Mode::Listening { parts, why, .. } if !parts.is_empty() || why == "interrupt" || why == "stay");
        if now_listening && !was_listening && !mid_talk {
            let mut c = new_out(&s, opts.no_speaker, CHIME_RATE);
            let tone = chime_tone();
            chime_until = Instant::now()
                + Duration::from_secs_f32(tone.len() as f32 / CHIME_RATE as f32 + 0.15);
            c.push(&tone, CHIME_RATE);
            chime = Some(c);
        }
        was_listening = now_listening;
        // Its own speech level, said as it plays.
        if matches!(mode, Mode::Speaking { .. }) {
            let mut last = None;
            while out_env.front().is_some_and(|(at, _)| *at <= Instant::now()) {
                last = out_env.pop_front().map(|(_, v)| v);
            }
            if let Some(v) = last {
                emit(json!({"ev": "out_level", "v": v}));
            }
        } else {
            // Stopped or done: the next speech starts now, not after what was cut off.
            play_clock = Instant::now();
            if !out_env.is_empty() {
                out_env.clear();
                emit(json!({"ev": "out_level", "v": 0.0}));
            }
        }
        if chime.as_ref().is_some_and(|c| c.done()) && Instant::now() >= chime_until {
            chime = None;
        }

        // Speaking: make the next sentence before the last one runs out; notice the end.
        if let Mode::Speaking {
            id,
            left,
            then_listen,
            open_until,
            tone,
            ..
        } = &mut mode
        {
            let waiting_more = open_until.is_some_and(|t| Instant::now() < t);
            let o = out.get_or_insert_with(|| new_out(&s, opts.no_speaker, mouth.rate));
            if !left.is_empty() && o.left_secs() < 1.0 {
                let text = left.pop_front().unwrap();
                last_sentence = text.clone();
                let mut samples = mouth
                    .get()
                    .map(|m| m.say(&text, s.voice, s.speed * tone.speed, &s.speak_lang))
                    .unwrap_or_default();
                if let Some(p) = load_prints(&mut prints, &mut prints_failed, &models) {
                    p.learn_bot(s.voice, &samples, mouth.rate);
                }
                // M3: the tone's pause after the sentence.
                if !samples.is_empty() {
                    samples.extend(std::iter::repeat_n(
                        0.0,
                        mouth.rate as usize * tone.pause_ms as usize / 1000,
                    ));
                }
                o.push(&samples, mouth.rate);
                let start = play_clock.max(Instant::now());
                let step = (mouth.rate as usize * 80) / 1000;
                for (i, c) in samples.chunks(step.max(1)).enumerate() {
                    let rms = (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt();
                    out_env.push_back((
                        start + Duration::from_millis(80 * i as u64),
                        (rms * 5.0).min(1.0),
                    ));
                }
                play_clock =
                    start + Duration::from_secs_f32(samples.len() as f32 / mouth.rate as f32);
            } else if left.is_empty() && o.done() && !waiting_more {
                emit(json!({"ev": "spoke", "id": id, "interrupted": false}));
                let follow = *then_listen;
                out = None;
                vad.reset();
                mode = if follow {
                    listening("followup")
                } else {
                    idle()
                };
            }
        }

        let msg = match rx.recv_timeout(TICK) {
            Ok(m) => Some(m),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(_) => return Ok(()),
        };
        // Every tick, also while sound keeps coming: a Mac headset sends ~10 ms pieces with no gap, so waiting for a
        // quiet queue never came (2026-12-05: keep listening never listened again after an answer there).
        if msg.is_none() || ticked.elapsed() >= TICK {
            ticked = Instant::now();
            if watch_at.elapsed() >= WATCH_EVERY {
                watch_at = Instant::now();
                let lv = audio::meters().watch.take();
                for (issue, numbers) in check::watch_issues(&lv, self_heard) {
                    // Told at most once in ten minutes; the core decides what to do (and asks for system changes).
                    if watch_told
                        .get(issue)
                        .is_none_or(|t| t.elapsed() >= WATCH_RETELL)
                    {
                        watch_told.insert(issue, Instant::now());
                        let name = mic.as_ref().map(|m| m.name.clone()).unwrap_or_default();
                        emit(
                            json!({"ev": "watch", "issue": issue, "numbers": numbers, "mic": name, "speaker": speaker_name(&s)}),
                        );
                    }
                }
                self_heard = 0;
            }
            check_quiet(&mut mode, &s);
            if s.stay && !muted && out.is_none() && matches!(mode, Mode::Idle) {
                // Keep listening: back to listening whenever it is not talking or thinking.
                vad.reset();
                mode = listening("stay");
            }
            if matches!(mode, Mode::Idle) {
                ears.rest(warm);
                warm_mood.rest(warm);
                mouth.rest(warm);
                if !ears.is_loaded() {
                    prints = None;
                    stopper = None;
                }
            }
        }
        let Some(msg) = msg else {
            continue;
        };
        match msg {
            Msg::Eof => return Ok(()),
            Msg::Bad(e) => emit(json!({"ev": "error", "msg": format!("bad command: {e}")})),
            Msg::Cmd(Cmd::Quit) => return Ok(()),
            Msg::Cmd(Cmd::MicLevel { change_db, set_db }) => {
                let r = match (set_db, change_db) {
                    (Some(db), _) => crate::syslevel::get()
                        .and_then(|b| crate::syslevel::set(db).map(|a| (b, a))),
                    (None, Some(c)) => crate::syslevel::change(c),
                    (None, None) => crate::syslevel::get().map(|l| (l, l)),
                };
                match r {
                    Ok((b, a)) => emit(
                        json!({"ev": "mic_level", "ok": true, "before_db": b.db, "after_db": a.db, "min_db": a.min_db, "max_db": a.max_db}),
                    ),
                    Err(e) => emit(json!({"ev": "mic_level", "ok": false, "msg": e})),
                }
            }
            Msg::Cmd(Cmd::Check { step }) => {
                // The check has the microphone and the speaker to itself.
                if let Some(o) = out.as_mut() {
                    o.stop();
                }
                out = None;
                mode = idle();
                match step.as_str() {
                    "reset" => {
                        check_numbers = check::Numbers::default();
                        emit(json!({"ev": "check", "step": "reset", "ok": true}));
                    }
                    "advise" => {
                        let strong = Path::new(&crate::models::path(
                            &models,
                            crate::models::DPDFNET.dir,
                            crate::models::DPDFNET.file,
                        ))
                        .exists();
                        let now = check::Now {
                            noise: &s.noise,
                            barge_in: &s.barge_in,
                            strong_noise_ready: strong,
                        };
                        let advice = check::advise(&check_numbers, &now);
                        emit(
                            json!({"ev": "check", "step": "advise", "ok": true, "advice": advice, "numbers": check_numbers}),
                        );
                    }
                    _ => {
                        if mic.is_none() && !fake_mic {
                            match audio::start_mic(&s.mic, noise_of(&s, &models), atx.clone()) {
                                Ok(m) => {
                                    emit(
                                        json!({"ev": "mic", "on": true, "name": m.name, "speaker": speaker_name(&s)}),
                                    );
                                    mic = Some(m);
                                }
                                Err(e) => {
                                    emit(
                                        json!({"ev": "check", "step": step, "ok": false, "msg": e}),
                                    );
                                    continue;
                                }
                            }
                        }
                        emit(json!({"ev": "check", "step": step, "state": "started"}));
                        let mut deferred = Vec::new();
                        let mut c = CheckParts {
                            rx: &rx,
                            deferred: &mut deferred,
                            s: &s,
                            mouth: &mut mouth,
                            ears: &mut ears,
                            vad: &mut vad,
                            spot: spot.as_ref(),
                            no_speaker: opts.no_speaker,
                        };
                        let r = check_step(&step, &mut c);
                        // Commands that came during the step are taken now, in their order.
                        for m in deferred {
                            let _ = tx.send(m);
                        }
                        let name = mic.as_ref().map(|m| m.name.clone()).unwrap_or_default();
                        match r {
                            Ok((n, heard)) => {
                                check_numbers.merge(&n);
                                emit(
                                    json!({"ev": "check", "step": step, "ok": true, "numbers": n, "heard": heard, "mic": name, "speaker": speaker_name(&s)}),
                                );
                            }
                            Err(e) => {
                                emit(json!({"ev": "check", "step": step, "ok": false, "msg": e}))
                            }
                        }
                        vad.reset();
                        // What the check played is not the user's room: the live watch starts again.
                        audio::meters().watch.take();
                    }
                }
            }
            Msg::Cmd(Cmd::Keys { deepgram, groq }) => crate::cloud::set_keys(&deepgram, &groq),
            Msg::Cmd(Cmd::Mute { on }) => {
                muted = on;
                if on {
                    if let Some(o) = out.as_mut() {
                        o.stop();
                    }
                    out = None;
                    mode = idle();
                }
                emit(json!({"ev": "muted", "on": on}));
            }
            Msg::Cmd(Cmd::Config(n)) => {
                // A new microphone or noise setting: the microphone opens again with it.
                if n.mic != s.mic || n.denoise != s.denoise || n.noise != s.noise {
                    mic = None;
                }
                if n.listen_lang != s.listen_lang || n.listener != s.listener {
                    // The new listener loads when it is next needed (a load error is said then).
                    ears.change(&n.listen_lang, n.listener == "extended");
                }
                if n.wake_name != s.wake_name && !s.listen_only {
                    spot = spotter(&models, &n.wake_name);
                }
                if (n.end_silence - s.end_silence).abs() > f32::EPSILON {
                    vad = Vad::new(&models, n.end_silence)?;
                }
                let listen_only = s.listen_only;
                s = n;
                s.listen_only = listen_only;
                emit(json!({"ev": "config", "ok": true}));
            }
            Msg::Cmd(Cmd::Meaning {
                id,
                text,
                choices,
                min,
                gap,
            }) => {
                let ask = crate::meaning::Ask::Match {
                    id,
                    text,
                    choices,
                    min: min.unwrap_or(crate::meaning::MIN),
                    gap: gap.unwrap_or(crate::meaning::GAP),
                };
                let _ = meaning.send(ask);
            }
            Msg::Cmd(Cmd::MeaningWarm { choices }) => {
                let _ = meaning.send(crate::meaning::Ask::Warm(choices));
            }
            Msg::Cmd(Cmd::More { id, text, last }) => {
                // Only for the answer being spoken now; one cut off or replaced lets it go.
                if let Mode::Speaking {
                    id: now,
                    left,
                    open_until,
                    ..
                } = &mut mode
                {
                    if *now == id {
                        left.extend(engine::sentences(&text));
                        *open_until = (!last).then(|| Instant::now() + MORE_WAIT);
                    }
                }
            }
            Msg::Cmd(Cmd::Live { on }) => {
                live = on;
                live_buf.clear();
                if let Some(o) = live_out.as_mut() {
                    o.stop();
                }
                live_out = None;
                // Nothing of the usual voice goes on beside a live session (it does the hearing and the talking).
                heard_parts = Default::default();
                if let Some(o) = out.as_mut() {
                    o.stop();
                }
                out = None;
                vad.reset();
                mode = idle();
                emit(json!({"ev": "live", "on": on}));
            }
            Msg::Cmd(Cmd::Pcm { b64, rate }) => {
                let samples = b64_pcm16(&b64);
                if live && !muted && !samples.is_empty() {
                    let o = live_out.get_or_insert_with(|| new_out(&s, opts.no_speaker, rate));
                    o.push(&samples, rate);
                    // The orb's mouth follows the live speech as it does its own.
                    let start = play_clock.max(Instant::now());
                    let step = (rate as usize * 80) / 1000;
                    for (i, c) in samples.chunks(step.max(1)).enumerate() {
                        let rms = (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt();
                        out_env.push_back((
                            start + Duration::from_millis(80 * i as u64),
                            (rms * 5.0).min(1.0),
                        ));
                    }
                    play_clock =
                        start + Duration::from_secs_f32(samples.len() as f32 / rate as f32);
                }
            }
            Msg::Cmd(Cmd::PcmStop) => {
                if let Some(o) = live_out.as_mut() {
                    o.stop();
                }
                live_out = None;
                out_env.clear();
                play_clock = Instant::now();
            }
            Msg::Cmd(Cmd::Stop) => {
                heard_parts = Default::default();
                if let Mode::Speaking { id, .. } = &mode {
                    emit(json!({"ev": "spoke", "id": id, "interrupted": true}));
                }
                if let Some(o) = out.as_mut() {
                    o.stop();
                }
                out = None;
                mode = idle();
            }
            Msg::Cmd(Cmd::Listen { why }) => {
                if muted {
                    emit(json!({"ev": "error", "msg": "the voice is muted"}));
                    continue;
                }
                if let Some(o) = out.as_mut() {
                    o.stop();
                }
                out = None;
                vad.reset();
                heard_parts = Default::default();
                mode = listening(if why.is_empty() { "button" } else { &why });
            }
            Msg::Cmd(Cmd::Speak {
                id,
                text,
                then_listen,
                more,
                tone,
            }) => {
                // An answer made for a talk the user went on with ("t<turn>-..."): not spoken.
                if stale_turn(&id, turn) {
                    emit(json!({"ev": "stale", "id": id}));
                    continue;
                }
                heard_parts = Default::default();
                let left: VecDeque<String> = engine::sentences(&text).into();
                emit(json!({"ev": "speaking", "id": id}));
                if left.is_empty() && !more {
                    emit(json!({"ev": "spoke", "id": id, "interrupted": false}));
                    mode = if then_listen {
                        listening("followup")
                    } else {
                        idle()
                    };
                    continue;
                }
                if let Some(o) = out.as_mut() {
                    o.stop();
                }
                out = None;
                vad.reset();
                let open_until = more.then(|| Instant::now() + MORE_WAIT);
                let tone = crate::mood::tone(&tone);
                mode = Mode::Speaking {
                    id,
                    left,
                    then_listen,
                    talk_since: None,
                    open_until,
                    tone,
                };
            }
            Msg::Audio(a) => {
                if muted {
                    continue;
                }
                if live {
                    live_buf.extend_from_slice(&a);
                    while live_buf.len() >= LIVE_PIECE {
                        let piece: Vec<f32> = live_buf.drain(..LIVE_PIECE).collect();
                        emit(json!({"ev": "pcm", "b64": pcm16_b64(&piece)}));
                    }
                    continue;
                }
                match &mut mode {
                    // PLAN-VOICE-HANDS 35: words are joined to the last talk only within a few seconds of it; later
                    // speech (or a sound) while the answer is still being made starts nothing, and the last talk is
                    // let go (a talk once came back glued to new words two minutes later).
                    Mode::Waiting { since }
                        if !heard_parts.0.is_empty() && !may_join(since.elapsed()) =>
                    {
                        heard_parts = Default::default();
                        more_since = None;
                        continue;
                    }
                    Mode::Waiting { .. } if !heard_parts.0.is_empty() => {
                        // The user goes on talking before the answer starts: back to listening with what was heard,
                        // and the answer being made for it is dropped (a new turn). A third of a second of speech,
                        // so a cough or a click does not.
                        vad.feed(&a);
                        if !vad.speaking() {
                            more_since = None;
                            continue;
                        }
                        if more_since.get_or_insert_with(Instant::now).elapsed()
                            < Duration::from_millis(330)
                        {
                            continue;
                        }
                        turn += 1;
                        more_since = None;
                        other_voice = false;
                        let (parts, lang) = std::mem::take(&mut heard_parts);
                        emit(json!({"ev": "more_talk", "turn": turn}));
                        emit(json!({"ev": "listening", "why": "more"}));
                        emit(json!({"ev": "partial", "text": parts.join(" ")}));
                        mode = Mode::Listening {
                            since: Instant::now(),
                            spoke: true,
                            why: "more".into(),
                            parts,
                            lang,
                            last_end: None,
                        };
                    }
                    Mode::Idle | Mode::Waiting { .. } => {
                        if !s.wake {
                            continue;
                        }
                        if s.debug {
                            level_acc.0 += a.iter().map(|x| x * x).sum::<f32>();
                            level_acc.1 += a.len();
                            if last_level.elapsed() >= Duration::from_secs(1) && level_acc.1 > 0 {
                                let rms = (level_acc.0 / level_acc.1 as f32).sqrt();
                                emit(
                                    json!({"ev": "debug_level", "v": rms, "speech": vad.speaking()}),
                                );
                                level_acc = (0.0, 0);
                                last_level = Instant::now();
                            }
                        }
                        for piece in vad.feed(&a) {
                            keep(&models, &piece, &s);
                            let found = wake_in(
                                &mut ears,
                                spot.as_ref(),
                                &piece,
                                &s.wake_words,
                                &Hearer::from(&s),
                            );
                            if s.debug && found.is_none() {
                                let head = match ears.loaded() {
                                    Some(e) => {
                                        e.hear(&piece[..piece.len().min((3 * RATE) as usize)])
                                    }
                                    None => engine::Heard {
                                        text: "(listener not loaded: spotter only)".into(),
                                        lang: String::new(),
                                    },
                                };
                                emit(
                                    json!({"ev": "overheard", "text": head.text, "secs": piece.len() as f32 / RATE as f32}),
                                );
                            }
                            if let Some(h) = found {
                                other_voice = false;
                                emit(json!({"ev": "wake"}));
                                // The user said the name: their voice, for telling it from the assistant's own.
                                // Only my voice: the name always wakes it (with a TV on, the piece holds both voices and
                                // never matched); a piece that is not the user's is not learned into their print.
                                if let Some(p) =
                                    load_prints(&mut prints, &mut prints_failed, &models)
                                    && !(s.only_me && p.is_me(&piece) == Some(false))
                                {
                                    p.learn_me(&piece);
                                }
                                vad.reset();
                                mode = if h.text.is_empty() || engine::is_noise(&h.text) {
                                    // Woken with the name alone: it answers at once, then listens.
                                    let text = greeting(&s.user_name, &s.speak_lang);
                                    emit(json!({"ev": "speaking", "id": "greet", "text": text}));
                                    Mode::Speaking {
                                        id: "greet".into(),
                                        left: VecDeque::from([text]),
                                        then_listen: true,
                                        talk_since: None,
                                        open_until: None,
                                        tone: crate::mood::tone("warm"),
                                    }
                                } else {
                                    // Said with the name: the rest of the talk is collected after it, the same
                                    // way (a pause shorter than the user's setting does not end it).
                                    emit(json!({"ev": "listening", "why": "wake"}));
                                    emit(json!({"ev": "partial", "text": h.text}));
                                    Mode::Listening {
                                        since: Instant::now(),
                                        spoke: true,
                                        why: "wake".into(),
                                        parts: vec![h.text],
                                        lang: h.lang,
                                        last_end: Some(Instant::now()),
                                    }
                                };
                                break;
                            }
                        }
                    }
                    Mode::Speaking {
                        id,
                        talk_since,
                        left,
                        ..
                    } => {
                        let pieces = vad.feed(&a);
                        let stop = if s.barge_in == "any" {
                            if vad.speaking() {
                                let since = *talk_since.get_or_insert_with(Instant::now);
                                since.elapsed() >= Duration::from_millis(400)
                            } else {
                                *talk_since = None;
                                false
                            }
                        } else {
                            // Speakers: the microphone hears the assistant too. The user's voice (by its fingerprint,
                            // after a second of speech) stops it, and so does the name.
                            // The half second before speech was noticed goes in front: speech detection reports it
                            // late, and a short "Wait!" lost its start.
                            if vad.speaking() {
                                if talk_buf.is_empty() {
                                    talk_buf.extend(talk_pre.iter());
                                }
                                talk_buf.extend_from_slice(&a);
                            } else {
                                talk_buf.clear();
                                talk_checked = 0;
                                talk_yes = 0;
                            }
                            talk_pre.extend(a.iter());
                            while talk_pre.len() > RATE as usize / 2 {
                                talk_pre.pop_front();
                            }
                            // Looked at every quarter second: a stop word in what the user is saying (from 0.4 s),
                            // and their voice by its fingerprint (the last 0.7 s, two checks in a row).
                            let need = (PRINT_SECS * RATE as f32) as usize;
                            let step = RATE as usize / 4;
                            let mut by_voice = false;
                            let mut by_word = false;
                            if talk_buf.len() >= (2 * RATE as usize) / 5
                                && talk_buf.len() >= talk_checked + step
                            {
                                talk_checked = talk_buf.len();
                                if stopper.is_none() {
                                    match Spotter::stopper(&models, &s.wake_name) {
                                        Ok(st) => stopper = Some(st),
                                        Err(e) => emit(json!({"ev": "error", "msg": e})),
                                    }
                                }
                                by_word = stopper
                                    .as_ref()
                                    .is_some_and(|st| st.find(&talk_buf).is_some());
                                if s.debug && std::env::var("JAGNAR_VOICE_DUMP").is_ok() {
                                    sherpa_onnx::write(
                                        &std::env::var("JAGNAR_VOICE_DUMP").unwrap(),
                                        &talk_buf,
                                        RATE,
                                    );
                                }
                                if s.debug {
                                    emit(
                                        json!({"ev": "word_check", "secs": talk_buf.len() as f32 / RATE as f32, "stop": by_word}),
                                    );
                                }
                            }
                            if !by_word && talk_buf.len() >= need && talk_checked == talk_buf.len()
                            {
                                if let Some(p) = prints.as_ref() {
                                    let c =
                                        p.closeness(s.voice, &talk_buf[talk_buf.len() - need..]);
                                    if let Some((me, bot)) = c
                                        && bot > me
                                        && bot > 0.5
                                    {
                                        self_heard += 1;
                                    }
                                    if s.debug {
                                        emit(
                                            json!({"ev": "talk_check", "secs": talk_buf.len() as f32 / RATE as f32, "me_bot": c}),
                                        );
                                    }
                                    if p.is_user(s.voice, &talk_buf[talk_buf.len() - need..])
                                        == Some(true)
                                    {
                                        talk_yes += 1;
                                    } else {
                                        talk_yes = 0;
                                    }
                                    by_voice = talk_yes >= 2;
                                }
                            }
                            if by_voice {
                                talk_over = true;
                            }
                            by_voice
                                || by_word
                                || s.wake && {
                                    let h = if s.online.is_empty() {
                                        Hearer::local()
                                    } else {
                                        Hearer::local_if_loaded()
                                    };
                                    pieces.iter().any(|p| {
                                        wake_in(&mut ears, spot.as_ref(), p, &s.wake_words, &h)
                                            .is_some()
                                    })
                                }
                        };
                        if stop {
                            // What was not said yet (the cut sentence and the rest), so the answer can go on later.
                            let unsaid: Vec<String> = std::iter::once(last_sentence.clone())
                                .chain(left.iter().cloned())
                                .collect();
                            emit(
                                json!({"ev": "spoke", "id": id, "interrupted": true, "unsaid": unsaid.join(" ").trim()}),
                            );
                            if let Some(o) = out.as_mut() {
                                o.stop();
                            }
                            out = None;
                            // Stopped by the name: what follows is new. Stopped by the user talking: what they are
                            // saying goes on into what is heard.
                            if s.barge_in != "any" && !talk_over {
                                vad.reset();
                            }
                            talk_over = false;
                            talk_buf.clear();
                            talk_checked = 0;
                            talk_yes = 0;
                            mode = listening("interrupt");
                        }
                    }
                    Mode::Listening { .. } if Instant::now() < chime_until => {}
                    Mode::Listening {
                        spoke,
                        why,
                        parts,
                        lang,
                        last_end,
                        ..
                    } => {
                        level_acc.0 += a.iter().map(|x| x * x).sum::<f32>();
                        level_acc.1 += a.len();
                        if last_level.elapsed() >= Duration::from_millis(100) && level_acc.1 > 0 {
                            let rms = (level_acc.0 / level_acc.1 as f32).sqrt();
                            emit(json!({"ev": "level", "v": (rms * 10.0).min(1.0)}));
                            level_acc = (0.0, 0);
                            last_level = Instant::now();
                        }
                        let mut pieces = vad.feed(&a);
                        for p in &pieces {
                            keep(&models, p, &s);
                        }
                        // Only my voice: pieces in another voice (a TV, other people) are let go before they are
                        // heard. Step 35: words joined to a talk that had ended are the user's own too, "only my
                        // voice" on or off (with their print ready).
                        let others_out = others_left_out(s.only_me, why);
                        if s.only_me && !pieces.is_empty() {
                            load_prints(&mut prints, &mut prints_failed, &models);
                        }
                        if others_out
                            && !pieces.is_empty()
                            && let Some(pr) = prints.as_ref()
                        {
                            let before = pieces.len();
                            pieces.retain(|p| pr.is_me(p) != Some(false));
                            if pieces.len() < before {
                                emit(json!({"ev": "not_me", "pieces": before - pieces.len()}));
                            }
                            other_voice = pieces.is_empty();
                            // Only the TV talked so far: the user has not spoken (the quiet end still comes).
                            if other_voice && parts.is_empty() {
                                *spoke = false;
                            }
                            // Another voice after the user's talk: that talk stands as it was, and ends.
                            if other_voice && !parts.is_empty() && last_end.is_none() {
                                *last_end = Some(Instant::now());
                            }
                        }
                        if parts.is_empty() && !pieces.is_empty() {
                            talk_audio.clear();
                        }
                        for p in &pieces {
                            let room = (RATE as usize * 20).saturating_sub(talk_audio.len());
                            talk_audio.extend_from_slice(&p[..p.len().min(room)]);
                        }
                        // M2: each finished piece's mood, while the pause before the answer runs (the model loads on
                        // its own thread; a piece before it is ready simply has none).
                        if s.hear_mood {
                            warm_mood.warm(&models);
                            for p in &pieces {
                                talk_moods.push(warm_mood.hear(p));
                            }
                        }
                        if vad.speaking() && !*spoke && !(others_out && other_voice) {
                            *spoke = true;
                            emit(json!({"ev": "speech"}));
                        }
                        // Each finished piece is read at once; the talk ends only after a longer pause.
                        if let Some(h) = hear_pieces(&mut ears, pieces, &Hearer::from(&s)) {
                            parts.push(h.text);
                            *lang = h.lang;
                            *last_end = Some(Instant::now());
                            emit(json!({"ev": "partial", "text": parts.join(" ")}));
                        }
                        // S4: a sentence that ends like a finished one (. ? ! in any script) is answered at once;
                        // the user's "pause before it answers" is for talk that sounds unfinished.
                        let finished = parts.last().is_some_and(|t| {
                            t.trim_end()
                                .ends_with(['.', '?', '!', '।', '。', '？', '！', '؟'])
                        });
                        // Listeners put a full stop after nearly every pause, so "finished" waits a little too
                        // (150 ms answered a thinking pause, owner 2026-12-02); talk that goes on before the answer
                        // starts is taken back into the same talk (Waiting below).
                        let unfinished_ms = s
                            .pause_ms
                            .saturating_sub((s.end_silence * 1000.0) as u64)
                            .max(150);
                        let wait = Duration::from_millis(if finished {
                            (unfinished_ms / 2).max(400)
                        } else {
                            unfinished_ms
                        });
                        if !parts.is_empty()
                            && (!vad.speaking() || (others_out && other_voice))
                            && last_end.is_some_and(|t| t.elapsed() >= wait)
                        {
                            turn += 1;
                            other_voice = false;
                            let mood = crate::mood::talk_mood(&talk_moods);
                            talk_moods.clear();
                            // Whether it was the user's voice: only when their print is ready and the talk is long
                            // enough to tell.
                            let me = prints.as_ref().and_then(|p| p.is_me(&talk_audio));
                            emit(
                                json!({"ev": "heard", "text": parts.join(" "), "lang": lang.clone(), "turn": turn, "mood": mood, "me": me}),
                            );
                            heard_parts = (parts.clone(), lang.clone());
                            more_since = None;
                            mode = Mode::Waiting {
                                since: Instant::now(),
                            };
                        }
                    }
                }
                check_quiet(&mut mode, &s);
            }
        }
    }
}

/// The speaker in use: the chosen one, or the system's default.
fn speaker_name(s: &Settings) -> String {
    let wanted = speaker_of(s);
    if wanted.is_empty() {
        audio::default_names().1
    } else {
        wanted
    }
}

/// The speaker to open: the one chosen in Settings; with none chosen and no microphone chosen either, the call output
/// of the headset whose microphone is followed (`audio::following_speaker`), else "" (the system's default).
fn speaker_of(s: &Settings) -> String {
    if !s.speaker.is_empty() || !s.mic.is_empty() {
        return s.speaker.clone();
    }
    let (din, dout) = audio::default_names();
    audio::following_speaker(&audio::input_names(), &audio::output_names(), &din, &dout)
}

/// How often the live watch looks at the last minute, and how soon an issue may be told again.
const WATCH_EVERY: Duration = Duration::from_secs(60);
const WATCH_RETELL: Duration = Duration::from_secs(600);

/// What a check step works with (the run loop's own parts).
struct CheckParts<'a> {
    rx: &'a Receiver<Msg>,
    deferred: &'a mut Vec<Msg>,
    s: &'a Settings,
    mouth: &'a mut WarmMouth,
    ears: &'a mut WarmEars,
    vad: &'a mut Vad,
    spot: Option<&'a Spotter>,
    no_speaker: bool,
}

impl CheckParts<'_> {
    /// The next piece of (cleaned) microphone sound within `wait`; commands are kept for after the step.
    fn next_audio(&mut self, wait: Duration) -> Option<Vec<f32>> {
        match self.rx.recv_timeout(wait) {
            Ok(Msg::Audio(a)) => Some(a),
            Ok(m) => {
                self.deferred.push(m);
                None
            }
            Err(_) => None,
        }
    }

    fn ended(&self) -> bool {
        self.deferred.iter().any(|m| matches!(m, Msg::Eof))
    }

    /// Plays `text` and gives the microphone's sound meanwhile (and 0.6 s after, the room's tail), with how long
    /// speech detection fired.
    fn speak_and_listen(
        &mut self,
        text: &str,
        after: Duration,
    ) -> Result<(Vec<Vec<f32>>, u64), String> {
        let samples = self
            .mouth
            .get()
            .map(|m| m.say(text, self.s.voice, self.s.speed, &self.s.speak_lang))
            .unwrap_or_default();
        if samples.is_empty() {
            return Err("the voice could not speak".into());
        }
        let rate = self.mouth.rate;
        let secs = Duration::from_secs_f32(samples.len() as f32 / rate as f32);
        self.vad.reset();
        let mut o = new_out(self.s, self.no_speaker, rate);
        o.push(&samples, rate);
        let hard_end = Instant::now() + secs + Duration::from_secs(5);
        let mut tail: Option<Instant> = None;
        let (mut pieces, mut speech_ms) = (Vec::new(), 0u64);
        while Instant::now() < hard_end && !self.ended() {
            if o.done() && tail.get_or_insert_with(Instant::now).elapsed() >= after {
                break;
            }
            if let Some(a) = self.next_audio(Duration::from_millis(50)) {
                pieces.extend(self.vad.feed(&a));
                if self.vad.speaking() {
                    speech_ms += a.len() as u64 * 1000 / RATE as u64;
                }
            }
        }
        o.stop();
        Ok((pieces, speech_ms))
    }
}

/// One step of the voice check: its numbers and, for the talking steps, what was heard.
fn check_step(step: &str, c: &mut CheckParts) -> Result<(check::Numbers, String), String> {
    let m = audio::meters();
    match step {
        "quiet" => {
            m.raw.take();
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end && !c.ended() {
                c.next_audio(Duration::from_millis(50));
            }
            Ok((check::quiet_numbers(&m.raw.take()), String::new()))
        }
        "voice" => {
            // The listener in memory first, so the wake check can read the name.
            let _ = c.ears.get();
            m.raw.take();
            c.vad.reset();
            let end = Instant::now() + Duration::from_secs(15);
            let mut pieces: Vec<Vec<f32>> = Vec::new();
            while Instant::now() < end && !c.ended() {
                if let Some(a) = c.next_audio(Duration::from_millis(50)) {
                    pieces.extend(c.vad.feed(&a));
                    // One sentence of at least 0.6 s, finished.
                    if pieces.iter().map(Vec::len).sum::<usize>() >= RATE as usize * 6 / 10
                        && !c.vad.speaking()
                    {
                        break;
                    }
                }
            }
            let raw = m.raw.take();
            if pieces.is_empty() {
                return Err("I did not hear anything. Say the sentence a little louder, then try this step again.".into());
            }
            let all = pieces.concat();
            let hearer = Hearer::from(c.s);
            let wake = wake_in(c.ears, c.spot, &all, &c.s.wake_words, &hearer).is_some();
            let heard = hear_pieces(c.ears, pieces, &hearer)
                .map(|h| h.text)
                .unwrap_or_default();
            Ok((check::voice_numbers(&raw, wake, &heard), heard))
        }
        "echo" => {
            m.raw.take();
            m.left.take();
            let (_, speech_ms) =
                c.speak_and_listen(check::ECHO_LINE, Duration::from_millis(600))?;
            let (raw, left) = (m.raw.take(), m.left.take());
            Ok((
                check::echo_numbers(&raw, &left, speech_ms >= 400),
                String::new(),
            ))
        }
        "talk_over" => {
            let _ = c.ears.get();
            let (pieces, _) = c.speak_and_listen(check::TALK_LINE, Duration::from_millis(1500))?;
            let heard = hear_pieces(c.ears, pieces, &Hearer::from(c.s))
                .map(|h| h.text)
                .unwrap_or_default();
            Ok((check::over_numbers(&heard), heard))
        }
        other => Err(format!("unknown check step {other:?}")),
    }
}

fn new_out(s: &Settings, no_speaker: bool, rate: i32) -> Out {
    if no_speaker {
        return Out::Fake {
            until: Instant::now(),
        };
    }
    match Playing::start(&speaker_of(s), rate) {
        Ok(p) => Out::Real(p),
        Err(e) => {
            emit(json!({"ev": "error", "msg": e}));
            Out::Fake {
                until: Instant::now(),
            }
        }
    }
}

/// S3: how long a spoken answer waits for its next sentences before it ends anyway.
const MORE_WAIT: Duration = Duration::from_secs(20);
/// How often the loop looks at the clock-driven things, with or without sound coming in.
const TICK: Duration = Duration::from_millis(50);

const CHIME_RATE: i32 = 24000;

/// Two short soft notes, rising: "I am listening".
fn chime_tone() -> Vec<f32> {
    let mut out = Vec::new();
    for (freq, secs) in [(880.0f32, 0.09f32), (1318.5, 0.12)] {
        let n = (secs * CHIME_RATE as f32) as usize;
        for i in 0..n {
            let t = i as f32 / CHIME_RATE as f32;
            // Soft start and end, so it does not click.
            let env = (i.min(n - i) as f32 / (0.012 * CHIME_RATE as f32)).min(1.0);
            out.push((2.0 * std::f32::consts::PI * freq * t).sin() * 0.18 * env);
        }
    }
    out
}

/// What it says when woken with the name alone, in the speaking language (Zorin 2026-12-31: it was English with Hindi
/// picked). `{n}` is where the user's name goes; a language not listed here greets in English.
pub fn greeting(name: &str, lang: &str) -> String {
    let (plain, named) = match lang {
        "hi" => ("हाँ? मैं कैसे मदद करूँ?", "हाँ, {n}? मैं कैसे मदद करूँ?"),
        "bn" => ("হ্যাঁ? কীভাবে সাহায্য করতে পারি?", "হ্যাঁ, {n}? কীভাবে সাহায্য করতে পারি?"),
        "ar" => ("نعم؟ كيف أساعدك؟", "نعم يا {n}؟ كيف أساعدك؟"),
        "de" => ("Ja? Wie kann ich helfen?", "Ja, {n}? Wie kann ich helfen?"),
        "es" => ("¿Sí? ¿En qué te ayudo?", "¿Sí, {n}? ¿En qué te ayudo?"),
        "fr" => ("Oui ? Comment puis-je aider ?", "Oui, {n} ? Comment puis-je aider ?"),
        "id" => ("Ya? Ada yang bisa saya bantu?", "Ya, {n}? Ada yang bisa saya bantu?"),
        "it" => ("Sì? Come posso aiutarti?", "Sì, {n}? Come posso aiutarti?"),
        "ja" => ("はい、何をしましょうか？", "はい、{n}さん、何をしましょうか？"),
        "ko" => ("네? 무엇을 도와드릴까요?", "네, {n}님? 무엇을 도와드릴까요?"),
        "nl" => ("Ja? Waarmee kan ik helpen?", "Ja, {n}? Waarmee kan ik helpen?"),
        "pl" => ("Tak? W czym mogę pomóc?", "Tak, {n}? W czym mogę pomóc?"),
        "pt" => ("Sim? Como posso ajudar?", "Sim, {n}? Como posso ajudar?"),
        "ru" => ("Да? Чем могу помочь?", "Да, {n}? Чем могу помочь?"),
        "tr" => ("Evet? Nasıl yardımcı olabilirim?", "Evet, {n}? Nasıl yardımcı olabilirim?"),
        "uk" => ("Так? Чим можу допомогти?", "Так, {n}? Чим можу допомогти?"),
        "vi" => ("Vâng? Tôi giúp gì được?", "Vâng, {n}? Tôi giúp gì được?"),
        _ => ("Yes? How can I help?", "Yes, {n}? How can I help?"),
    };
    let name = name.trim();
    if name.is_empty() { plain.to_string() } else { named.replace("{n}", name) }
}

fn listening(why: &str) -> Mode {
    emit(json!({"ev": "listening", "why": why}));
    Mode::Listening {
        since: Instant::now(),
        spoke: false,
        why: why.to_string(),
        parts: Vec::new(),
        lang: String::new(),
        last_end: None,
    }
}

/// PLAN-VOICE-HANDS 35: how long after a talk ends new words may still be joined to it (the user carrying on).
const JOIN_WINDOW: Duration = Duration::from_secs(6);

/// Whether words heard this long after the last talk ended still belong to it.
fn may_join(waited: Duration) -> bool {
    waited < JOIN_WINDOW
}

/// Whether speech in another voice is let go while listening: always with "only my voice", and when the words would be
/// joined to a talk that had already ended ("more"): only the user carries their own talk on.
fn others_left_out(only_me: bool, why: &str) -> bool {
    only_me || why == "more"
}

/// An answer's id names the talk it answers ("t3-1733100000"): one for an older talk is stale. Other ids (greetings,
/// notices, read replies) are never stale.
fn stale_turn(id: &str, turn: u64) -> bool {
    id.strip_prefix('t')
        .and_then(|r| r.split('-').next())
        .and_then(|n| n.parse::<u64>().ok())
        .is_some_and(|n| n != turn)
}

fn idle() -> Mode {
    emit(json!({"ev": "idle"}));
    Mode::Idle
}

/// The wake word at the start of a piece of speech: Whisper reads the first 3 seconds (cheap); only when the name is
/// there is the whole piece read, and what was said after the name is returned (empty when the user only woke it).
/// The fingerprints, loaded when first needed; a load failure is said once and talking over it then needs the name.
fn load_prints<'a>(
    p: &'a mut Option<Prints>,
    failed: &mut bool,
    models: &Path,
) -> Option<&'a mut Prints> {
    if p.is_none() && !*failed {
        match Prints::new(models) {
            Ok(x) => *p = Some(x),
            Err(e) => {
                emit(json!({"ev": "error", "msg": e}));
                *failed = true;
            }
        }
    }
    p.as_mut()
}

/// The wake word spotter for "Jagnar" and the user's own name; without it (its model missing) only the text match
/// wakes, said once.
fn spotter(models: &Path, own_name: &str) -> Option<Spotter> {
    match Spotter::new(models, own_name) {
        Ok((s, problem)) => {
            if let Some(p) = problem {
                emit(json!({"ev": "error", "msg": p}));
            }
            Some(s)
        }
        Err(e) => {
            emit(json!({"ev": "error", "msg": e}));
            None
        }
    }
}

fn wake_in(
    ears: &mut WarmEars,
    spot: Option<&Spotter>,
    piece: &[f32],
    taught: &[String],
    h: &Hearer,
) -> Option<engine::Heard> {
    let head_len = (3 * RATE) as usize;
    let mut found = None;
    // The written-name check runs only while the listener is in memory; waiting alone, the spotter wakes it.
    let heads = ears
        .loaded()
        .map(|e| e.hear_each(&piece[..piece.len().min(head_len)]))
        .unwrap_or_default();
    for mut head in heads {
        head.text = engine::without_tags(&head.text);
        // The user's taught spelling, said alone (a short piece): woken, nothing after it.
        if piece.len() <= head_len && engine::taught_wake(&head.text, taught) {
            return Some(engine::Heard {
                text: String::new(),
                lang: head.lang,
            });
        }
        if let Some(rest) = engine::wake_split(&head.text) {
            found = Some((rest, head));
            break;
        }
    }
    let Some((rest, head)) = found else {
        // Not written as the name: the spotter listens for its sounds at the start, and what follows the name is heard
        // on its own.
        let end = spot?.find(&piece[..piece.len().min(head_len + RATE as usize / 2)])?;
        if piece.len() - end < (RATE as usize * 2) / 5 {
            return Some(engine::Heard {
                text: String::new(),
                lang: String::new(),
            });
        }
        // The whole piece heard, the name taken off by its written shape; only when it is not written as the name is
        // the sound after the spotted name heard on its own (that cut can take a word: "what is" was lost once).
        let mut whole = h.hear(ears, piece)?;
        whole.text = engine::without_tags(&whole.text);
        if let Some(rest) = engine::wake_split(&whole.text) {
            return Some(engine::Heard {
                text: rest,
                lang: whole.lang,
            });
        }
        let mut after = h.hear(ears, &piece[end..])?;
        after.text = engine::without_tags(&after.text);
        if engine::is_noise(&after.text) {
            after.text = String::new();
        }
        return Some(after);
    };
    if piece.len() <= head_len {
        return Some(engine::Heard {
            text: rest,
            lang: head.lang,
        });
    }
    let mut full = h.hear(ears, piece)?;
    full.text = engine::without_tags(&full.text);
    let text = engine::wake_split(&full.text).unwrap_or(full.text);
    Some(engine::Heard {
        text,
        lang: full.lang,
    })
}

/// How a piece of speech becomes text: online with the user's key (Settings, Voice, Hearing your words), or this
/// computer's listener. One at a time (owner, 2026-12-02): when the online one fails nothing is heard and Jagnar says
/// why and how to switch; a silent fallback made every piece wait for the failure first.
struct Hearer {
    online: String,
    lang: String,
    names: Vec<String>,
    /// Never load this computer's listener for this (see local_if_loaded).
    no_load: bool,
}

impl Hearer {
    fn from(s: &Settings) -> Hearer {
        Hearer {
            online: s.online.clone(),
            lang: s.listen_lang.clone(),
            names: hint_names(s),
            no_load: false,
        }
    }

    /// Always this computer's listener (what the speakers play back is never sent online).
    fn local() -> Hearer {
        Hearer {
            online: String::new(),
            lang: String::new(),
            names: Vec::new(),
            no_load: false,
        }
    }

    /// While it speaks with online hearing chosen: this computer's listener only if it is in memory already, never
    /// loaded for this (owner 2026-12-02: online hearing should keep the big listener, ~650 MB, out of memory). The
    /// name the spotter found still stops it.
    fn local_if_loaded() -> Hearer {
        Hearer {
            no_load: true,
            ..Hearer::local()
        }
    }

    fn hear(&self, ears: &mut WarmEars, samples: &[f32]) -> Option<engine::Heard> {
        if self.no_load && !ears.is_loaded() {
            return Some(engine::Heard {
                text: String::new(),
                lang: String::new(),
            });
        }
        if let Some(key) = crate::cloud::key_for(&self.online) {
            return match crate::cloud::hear(
                &self.online,
                &key,
                samples,
                RATE as u32,
                &self.lang,
                &self.names,
            ) {
                Ok(text) => Some(engine::Heard {
                    text,
                    lang: self.lang.clone(),
                }),
                Err(e) => {
                    emit(json!({"ev": "online_failed", "provider": self.online, "msg": e}));
                    None
                }
            };
        }
        // No key saved: this computer's listener is the only one that can hear.
        ears.get().map(|e| e.hear(samples))
    }
}

/// Pieces of finished speech, heard; noise Whisper turns into "Thank you." is not something the user said.
fn hear_pieces(ears: &mut WarmEars, pieces: Vec<Vec<f32>>, h: &Hearer) -> Option<engine::Heard> {
    if pieces.is_empty() {
        return None;
    }
    let all: Vec<f32> = pieces.concat();
    let mut heard = h.hear(ears, &all)?;
    heard.text = engine::without_tags(&heard.text);
    if engine::is_noise(&heard.text) {
        emit(json!({"ev": "noise", "text": heard.text}));
        return None;
    }
    Some(heard)
}

/// Listening with no speech for a while ends the conversation; so does a long wait for Jagnar's answer.
fn check_quiet(mode: &mut Mode, s: &Settings) {
    match mode {
        Mode::Listening { since, spoke, .. } if s.stay => {
            // Keep listening: quiet never ends it; only a talk that never ends (ten minutes) starts over.
            if *spoke && since.elapsed() >= Duration::from_secs(600) {
                emit(json!({"ev": "nothing", "why": "too long"}));
                *mode = listening("stay");
            }
        }
        Mode::Listening {
            since, spoke, why, ..
        } => {
            if !*spoke && since.elapsed() >= Duration::from_millis(s.quiet_ms) {
                emit(json!({"ev": "nothing", "why": why}));
                *mode = idle();
            } else if *spoke && since.elapsed() >= Duration::from_secs(600) {
                emit(json!({"ev": "nothing", "why": "too long"}));
                *mode = idle();
            }
        }
        Mode::Waiting { since } => {
            if since.elapsed() >= Duration::from_secs(600) {
                *mode = idle();
            }
        }
        _ => {}
    }
}

/// `say` test: speak a text and wait until it was played (or write it to a file).
pub fn say(models: &Path, text: &str, s: &Settings, to_file: Option<&Path>) -> Result<(), String> {
    let mouth = Mouth::new(models)?;
    let t = Instant::now();
    let mut all = Vec::new();
    for piece in engine::sentences(text) {
        all.extend(mouth.say(&piece, s.voice, s.speed, &s.speak_lang));
    }
    let made = t.elapsed().as_millis();
    if let Some(f) = to_file {
        if !sherpa_onnx::write(&f.to_string_lossy(), &all, mouth.rate()) {
            return Err("cannot write the sound file".into());
        }
    } else {
        let mut p = Playing::start(&speaker_of(s), mouth.rate())?;
        p.push(&all);
        while !p.done() {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    emit(
        json!({"ev": "said", "ms": made, "secs": all.len() as f32 / mouth.rate() as f32, "rate": mouth.rate()}),
    );
    Ok(())
}

/// `hear` test: what is said in each sound file, and whether the wake word is in it (the listeners load once).
pub fn hear(models: &Path, wavs: &[std::path::PathBuf], s: &Settings) -> Result<(), String> {
    let mut ears = WarmEars::new(models, &s.listen_lang, s.listener == "extended");
    ears.get().ok_or("the listener did not load")?;
    let spot = spotter(models, &s.wake_name);
    for wav in wavs {
        let wave =
            sherpa_onnx::Wave::read(&wav.to_string_lossy()).ok_or("cannot read the sound file")?;
        let samples = match sherpa_onnx::LinearResampler::create(wave.sample_rate(), RATE) {
            Some(r) if wave.sample_rate() != RATE => r.resample(wave.samples(), true),
            _ => wave.samples().to_vec(),
        };
        let t = Instant::now();
        let h = ears
            .get()
            .ok_or("the listener did not load")?
            .hear(&samples);
        let ms = t.elapsed().as_millis() as u64;
        let after = wake_in(
            &mut ears,
            spot.as_ref(),
            &samples,
            &s.wake_words,
            &Hearer::from(s),
        )
        .map(|w| w.text);
        let file = wav
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        emit(
            json!({"ev": "heard", "file": file, "text": h.text, "lang": h.lang, "wake": after.is_some(), "after_wake": after, "ms": ms}),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_pcm_round_trip_and_commands() {
        let s = [0.0f32, 0.5, -0.5, 1.0, -1.0, 2.0];
        let back = b64_pcm16(&pcm16_b64(&s));
        assert_eq!(back.len(), s.len());
        for (a, b) in s.iter().zip(&back) {
            assert!((a.clamp(-1.0, 1.0) - b).abs() < 0.001, "{a} {b}");
        }
        assert!(b64_pcm16("not base64!").is_empty());
        assert_eq!(LIVE_PIECE, 1600);
        assert!(matches!(
            serde_json::from_str::<Cmd>(r#"{"cmd":"live","on":true}"#).unwrap(),
            Cmd::Live { on: true }
        ));
        assert!(matches!(
            serde_json::from_str::<Cmd>(r#"{"cmd":"pcm","b64":"AAA="}"#).unwrap(),
            Cmd::Pcm { rate: 24000, .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Cmd>(r#"{"cmd":"pcm_stop"}"#).unwrap(),
            Cmd::PcmStop
        ));
    }

    #[test]
    fn words_join_the_last_talk_only_within_a_few_seconds() {
        assert!(may_join(Duration::from_millis(2500)));
        assert!(!may_join(Duration::from_secs(6)));
        assert!(!may_join(Duration::from_secs(120)));
    }

    #[test]
    fn another_voice_is_never_joined_to_an_ended_talk() {
        assert!(others_left_out(false, "more"));
        assert!(others_left_out(true, "wake"));
        // A new talk with "only my voice" off is anyone's.
        assert!(!others_left_out(false, "wake"));
        assert!(!others_left_out(false, "interrupt"));
    }

    #[test]
    fn a_silent_or_failed_mic_is_reopened_but_not_mid_talk_or_too_often() {
        let s = Duration::from_secs;
        assert!(!mic_needs_reopen(false, s(2), None, false));
        assert!(mic_needs_reopen(false, s(5), None, false));
        assert!(mic_needs_reopen(true, s(0), None, false));
        assert!(!mic_needs_reopen(true, s(9), None, true));
        assert!(!mic_needs_reopen(true, s(9), Some(s(4)), false));
        assert!(mic_needs_reopen(false, s(6), Some(s(11)), false));
    }

    #[test]
    fn an_answer_for_an_older_talk_is_stale() {
        assert!(!stale_turn("t3-1733100000", 3));
        assert!(stale_turn("t2-1733100000", 3));
        // Greetings, notices and read replies have no turn.
        assert!(!stale_turn("greet", 3));
        assert!(!stale_turn("1733100000", 3));
    }
}

#[cfg(test)]
mod hint_tests {
    use super::*;

    #[test]
    fn hints_are_jagnar_the_calling_name_the_users_words_and_learned_ones_once() {
        let mut s = Settings {
            wake_name: "jarvis".into(),
            hear_names: vec!["Dhaka Post".into(), " ".into(), "jagnar".into()],
            misheard: vec![Misheard {
                heard: "pay speed".into(),
                meant: "PageSpeed".into(),
            }],
            ..Settings::default()
        };
        assert_eq!(hint_names(&s), vec!["Jagnar", "jarvis", "Dhaka Post"]);
        s.learn_misheard = true;
        assert_eq!(
            hint_names(&s),
            vec!["Jagnar", "jarvis", "Dhaka Post", "PageSpeed"]
        );
    }

    /// Zorin 2026-12-31: woken with the name alone it greeted in English with Hindi picked.
    #[test]
    fn the_greeting_is_in_the_speaking_language() {
        assert_eq!(greeting("", "en"), "Yes? How can I help?");
        assert_eq!(greeting("boss", "en"), "Yes, boss? How can I help?");
        assert_eq!(greeting("", "hi"), "हाँ? मैं कैसे मदद करूँ?");
        assert_eq!(greeting("Neel", "hi"), "हाँ, Neel? मैं कैसे मदद करूँ?");
        assert_eq!(greeting("", "xx"), "Yes? How can I help?");
    }
}
