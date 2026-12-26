//! O4 V-A: the voice on This PC. The engine lives in a separate helper program, jagnar-voice (voice/ in this
//! repository), fetched with its models only when the user turns voice on, so the installer, the app and servers
//! never carry it. This PC's master starts it, passes the window's commands to it (listen, speak, stop, mute, the
//! settings) and passes what it says (wake, listening, heard, spoke, idle, the setup's progress) to every window that
//! follows it. Desktop only (owner, 2026-11-24): a server's or VPS's master never has a voice.
//!
//! Where things are: <data>/voice/bin/jagnar-voice(.exe) and <data>/voice/models. The helper comes from jagnar.com
//! and is checked against the sha256 written here; JAGNAR_VOICE_HELPER points at a local build instead (development).

use crate::sink::Sink;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The helper's version this Jagnar uses, and its builds: (platform, sha256, size).
pub const HELPER_VERSION: &str = "0.1.5";
const HELPER_BUILDS: &[(&str, &str, u64)] = &[
    (
        "windows-x86_64",
        "2dde36b5976dc133351cab57b07ce692622d3ffbbf61b0a8afdc3ba622a5f54e",
        27_512_832,
    ),
    (
        "linux-x86_64",
        "44d3290277ec6d54ba777cdaf87f83a4ff5cd6ee7df1275fb55826f050236001",
        38_495_136,
    ),
    (
        "macos-aarch64",
        "e08084a81770b89b591646a1ac98dfdaec36d480f5140d3cf5def25c271fc6c2",
        24_968_624,
    ),
];
const HELPER_BASE: &str = "https://download.jagnar.com/voice/";

/// The settings key the voice keeps its settings under (Settings, Voice).
pub const SETTINGS_KEY: &str = "voice";

fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "jagnar-voice.exe"
    } else {
        "jagnar-voice"
    }
}

pub fn home(data: &Path) -> PathBuf {
    data.join("voice")
}

fn models_dir(data: &Path) -> PathBuf {
    home(data).join("models")
}

fn helper_path(data: &Path) -> PathBuf {
    if let Some(p) = std::env::var_os("JAGNAR_VOICE_HELPER").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    home(data).join("bin").join(exe_name())
}

fn build_for_here() -> Option<(&'static str, &'static str, u64)> {
    let here = platform();
    HELPER_BUILDS.iter().copied().find(|(p, _, _)| *p == here)
}

/// The helper is there and is the one this Jagnar expects (a local build named by JAGNAR_VOICE_HELPER always is).
fn helper_ready(data: &Path) -> bool {
    let p = helper_path(data);
    if std::env::var_os("JAGNAR_VOICE_HELPER").is_some_and(|v| !v.is_empty()) {
        return p.is_file();
    }
    let Some((_, sha, _)) = build_for_here() else {
        return false;
    };
    std::fs::read_to_string(home(data).join("bin").join(".sha256")).is_ok_and(|s| s.trim() == sha)
        && p.is_file()
}

fn models_ready(data: &Path) -> bool {
    ["vad", "whisper", "tts", "kws", "spk"]
        .iter()
        .all(|d| models_dir(data).join(d).join(".done").is_file())
}

/// Only listening (the chat's microphone with the voice off): the helper needs the speech finder and the listener
/// (about 210 MB), not the whole voice.
fn listen_only(settings: &Value) -> bool {
    settings["listen_only"] == true
}

fn listen_models_ready(data: &Path) -> bool {
    ["vad", "whisper"]
        .iter()
        .all(|d| models_dir(data).join(d).join(".done").is_file())
}

/// Languages the extended listener's Parakeet knows (the same list as the helper's models::PARAKEET_LANGS);
/// other languages are heard by Omnilingual.
const PARAKEET_LANGS: &[&str] = &[
    "en", "bg", "hr", "cs", "da", "nl", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

/// The extended listener's model folders for a language, with their download sizes in MB: Parakeet for its
/// languages, Omnilingual for the others, both when the language is found by itself.
fn extended_parts(lang: &str) -> Vec<(&'static str, u64)> {
    match lang {
        "" => vec![("parakeet", 487), ("omni", 292)],
        l if PARAKEET_LANGS.contains(&l) => vec![("parakeet", 487)],
        _ => vec![("omni", 292)],
    }
}

fn wants_extended(settings: &Value) -> bool {
    settings["listener"] == "extended"
}

fn wants_strong_noise(settings: &Value) -> bool {
    settings["noise"] == "strong"
}

fn listen_lang(settings: &Value) -> &str {
    settings["listen_lang"].as_str().unwrap_or("")
}

/// The extended listener's models for the chosen language are there (Settings, Voice, Listening: Extended).
pub fn extended_ready(data: &Path, settings: &Value) -> bool {
    extended_parts(listen_lang(settings))
        .iter()
        .all(|(d, _)| models_dir(data).join(d).join(".done").is_file())
}

/// How much the extended listener still fetches for the chosen language (MB).
fn extended_mb(data: &Path, settings: &Value) -> u64 {
    extended_parts(listen_lang(settings))
        .iter()
        .filter(|(d, _)| !models_dir(data).join(d).join(".done").is_file())
        .map(|(_, mb)| mb)
        .sum()
}

/// S5: deciding simple things on this computer (Settings, Voice; on unless switched off). Its model is optional: a
/// failed fetch never stops the voice, every sentence then goes to the model as before.
fn wants_meaning(settings: &Value) -> bool {
    settings["decide_here"] != false && !listen_only(settings)
}

/// M2 (docs/PLAN-MOOD.md): "Hear my mood", on unless turned off.
fn wants_mood(settings: &Value) -> bool {
    settings["hear_mood"] != false && !listen_only(settings)
}
pub fn mood_ready(data: &Path) -> bool {
    models_dir(data).join("mood").join(".done").is_file()
}
fn meaning_ready(data: &Path) -> bool {
    ["meaning", "meaning-words"]
        .iter()
        .all(|d| models_dir(data).join(d).join(".done").is_file())
}

pub fn strong_noise_ready(data: &Path) -> bool {
    models_dir(data).join("dpdfnet").join(".done").is_file()
}

/// Everything the settings need is fetched (the first download, the extended listener, the strong noise cleaner).
pub fn all_fetched(data: &Path, settings: &Value) -> bool {
    (if listen_only(settings) {
        listen_models_ready(data)
    } else {
        models_ready(data)
    }) && (!wants_extended(settings) || extended_ready(data, settings))
        && (!wants_strong_noise(settings) || strong_noise_ready(data))
        && (!wants_mood(settings) || mood_ready(data))
}

/// Whether this computer can have a voice at all: a desktop with a build of the helper for it.
pub fn available(_data: &Path) -> Result<(), String> {
    if std::env::var_os("JAGNAR_VOICE_HELPER").is_some_and(|v| !v.is_empty())
        || build_for_here().is_some()
    {
        Ok(())
    } else {
        Err(format!(
            "Voice is not ready for this kind of computer yet ({}).",
            platform()
        ))
    }
}

pub(crate) fn no_window(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = c;
}

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// What the helper last said it is doing: "off", "setup", "starting", "idle", "listening", "waiting",
    /// "speaking", "muted".
    state: String,
    setting_up: bool,
    muted: bool,
    /// Bumped at each start, so the reader of a helper that was replaced does not touch the new one.
    generation: u64,
    /// What was heard while no window followed (said with the window closed): given to the first window that comes.
    pending: Option<Value>,
    devices: Value,
    last_error: String,
    restarts: Vec<Instant>,
    /// Sent once the helper says it is ready (the chat's microphone asked while the voice was not running).
    after_ready: Option<Value>,
    /// Started only for the chat's microphone (the voice itself is off): it stops again once the words are in.
    dictate_only: bool,
}

/// The helper command that turns live mode on or off.
pub fn live_cmd(on: bool) -> Value {
    json!({"cmd": "live", "on": on})
}

/// The order events go to the windows: main windows first, then the rest as they came; the first one reached leads.
fn lead_order(mains: &[bool]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..mains.len()).filter(|&i| mains[i]).collect();
    order.extend((0..mains.len()).filter(|&i| !mains[i]));
    order
}

/// The event as one window gets it: with `"lead"` when it is an object.
fn with_lead(v: &Value, lead: bool) -> Value {
    let mut v = v.clone();
    if let Value::Object(m) = &mut v {
        m.insert("lead".into(), Value::Bool(lead));
    }
    v
}

/// The core's handler for some helper events.
pub type EventHook = Arc<dyn Fn(&Value) + Send + Sync>;

/// This PC's voice: the helper process and the windows that follow it.
#[derive(Default)]
pub struct Voice {
    inner: Mutex<Inner>,
    /// The following windows, each with whether it is the main window.
    followers: Mutex<Vec<(Sink<Value>, bool)>>,
    /// The core's own handling of some helper events (the device pair's settings, the live watch); set once.
    on_event: Mutex<Option<EventHook>>,
    /// Live mode (docs/PLAN-LIVE-MODE.md): where the helper's microphone sound goes (base64 16-bit PCM, 16 kHz);
    /// set while a live session runs. These pieces never go to the windows.
    live_mic: Mutex<Option<LiveMic>>,
}

/// Live mode: takes the helper's microphone pieces.
pub type LiveMic = Arc<dyn Fn(String) + Send + Sync>;

/// Live mode's microphone pieces from the helper, counted for the log (voice: live ... lines).
static LIVE_PCM_PASSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LIVE_PCM_DROPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Voice {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The voice's state as the windows see it ("idle", "listening", "speaking", ...).
    pub fn state(&self) -> String {
        self.lock().state.clone()
    }

    /// Sends to every following window; says how many still follow. One of them gets `"lead": true` (the others
    /// `false`): only that window acts on the event (speaks, logs, hands a stuck job on); the others only show it.
    /// Every window kept its own voice store, so a stuck screen job went to Claude Code once per open window
    /// (Windows voice log 2026-12-26). The lead is the main window when it follows, else the first still open.
    pub fn tell(&self, v: &Value) -> usize {
        let mut all = self.followers.lock().unwrap_or_else(|e| e.into_inner());
        let mut ok = vec![false; all.len()];
        let mut lead_taken = false;
        for i in lead_order(&all.iter().map(|(_, main)| *main).collect::<Vec<_>>()) {
            ok[i] = all[i].0.send(with_lead(v, !lead_taken)).is_ok();
            lead_taken |= ok[i];
        }
        let mut i = 0;
        all.retain(|_| {
            i += 1;
            ok[i - 1]
        });
        all.len()
    }

    /// Live mode: the helper sends its microphone to `sink` and hears nothing itself (None: back to usual).
    pub fn live(&self, sink: Option<LiveMic>) -> Result<(), String> {
        let on = sink.is_some();
        // The microphone pieces since the last turn, for the log: passed on to a live session, or with none to take them.
        let passed = LIVE_PCM_PASSED.swap(0, std::sync::atomic::Ordering::Relaxed);
        let dropped = LIVE_PCM_DROPPED.swap(0, std::sync::atomic::Ordering::Relaxed);
        eprintln!(
            "voice: live {on} (microphone pieces since: {passed} passed on, {dropped} with no live session)"
        );
        *self.live_mic.lock().unwrap_or_else(|e| e.into_inner()) = sink;
        self.send(&live_cmd(on))
    }

    /// Live mode: plays speech (base64 16-bit PCM at 24 kHz).
    pub fn play_pcm(&self, b64: &str) -> Result<(), String> {
        self.send(&json!({"cmd": "pcm", "b64": b64, "rate": 24000}))
    }

    /// Live mode: drops the speech still queued.
    pub fn stop_pcm(&self) -> Result<(), String> {
        self.send(&json!({"cmd": "pcm_stop"}))
    }

    /// The core's handler for "mic" and "watch" events (docs/PLAN-VOICE-CHECK.md V5, V7).
    pub fn set_on_event(&self, f: EventHook) {
        *self.on_event.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// A window follows the voice; `main` when it is the main window (it leads while it follows).
    pub fn follow(&self, sink: Sink<Value>, main: bool) -> Value {
        let pending = self.lock().pending.take();
        let mut all = self.followers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = &pending {
            let lead = main || all.is_empty();
            let _ = sink.send(with_lead(p, lead));
        }
        all.push((sink, main));
        Value::Null
    }

    pub fn status(&self, data: &Path, settings: &Value) -> Value {
        let i = self.lock();
        let running = i.child.is_some();
        json!({
            "available": available(data).err(),
            "helper": helper_ready(data),
            "models": models_ready(data),
            "settingUp": i.setting_up,
            "running": running,
            "state": if running || i.setting_up { i.state.as_str() } else { "off" },
            "muted": i.muted,
            "devices": i.devices,
            "error": i.last_error,
            "settings": settings,
            "downloadMb": 340,
            "extendedReady": extended_ready(data, settings),
            "extendedMb": extended_parts(listen_lang(settings)).iter().map(|(_, mb)| mb).sum::<u64>(),
            "extendedToFetchMb": extended_mb(data, settings),
            "strongNoiseReady": strong_noise_ready(data),
            "strongNoiseMb": 10,
            "moodReady": mood_ready(data),
            "moodMb": 163,
        })
    }

    /// Writes one command line to the helper.
    pub fn send(&self, cmd: &Value) -> Result<(), String> {
        let mut i = self.lock();
        let Some(stdin) = i.stdin.as_mut() else {
            return Err("Voice is off. Turn it on in Settings, Voice.".into());
        };
        let line = format!("{cmd}\n");
        if stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.flush())
            .is_err()
        {
            i.stdin = None;
            return Err("The voice stopped. It starts again in a moment.".into());
        }
        Ok(())
    }

    pub fn set_muted(&self, on: bool) -> Result<(), String> {
        self.lock().muted = on;
        self.send(&json!({"cmd": "mute", "on": on}))
    }

    /// Stops the helper (voice turned off, or Jagnar ending).
    pub fn stop(&self) {
        let mut i = self.lock();
        i.generation += 1;
        if let Some(mut stdin) = i.stdin.take() {
            let _ = stdin.write_all(b"{\"cmd\":\"quit\"}\n");
        }
        if let Some(mut c) = i.child.take() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if matches!(c.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
        i.state = "off".into();
        drop(i);
        self.tell(&json!({"ev": "off"}));
    }

    /// Fetches what is missing (the helper, then its models), then starts it. Runs on its own thread; progress goes
    /// to the following windows.
    pub fn turn_on(
        self: &Arc<Self>,
        data: &Path,
        settings: Value,
        on_heard_alone: Arc<dyn Fn() + Send + Sync>,
    ) {
        {
            let mut i = self.lock();
            if i.setting_up {
                return;
            }
            i.setting_up = true;
            i.state = "setup".into();
            i.last_error.clear();
        }
        let me = self.clone();
        let data = data.to_path_buf();
        std::thread::spawn(move || {
            let r = me
                .fetch(&data, &settings)
                .and_then(|()| me.start(&data, &settings, on_heard_alone));
            let mut i = me.lock();
            i.setting_up = false;
            if let Err(e) = r {
                i.last_error = e.clone();
                i.state = "off".into();
                drop(i);
                me.tell(&json!({"ev": "error", "msg": e, "fatal": true}));
            }
        });
    }

    fn fetch(&self, data: &Path, settings: &Value) -> Result<(), String> {
        available(data)?;
        if !helper_ready(data) {
            self.tell(&json!({"ev": "setup", "file": "helper", "done": 0, "total": 0}));
            download_helper(data)?;
        }
        let meaning_missing = wants_meaning(settings) && !meaning_ready(data);
        if !all_fetched(data, settings) || meaning_missing {
            let mut c = Command::new(helper_path(data));
            c.arg("setup").arg("--models").arg(models_dir(data));
            if listen_only(settings) {
                c.arg("--listen-only");
            }
            if wants_extended(settings) {
                c.arg("--extended").arg("--lang").arg(listen_lang(settings));
            }
            if wants_strong_noise(settings) {
                c.arg("--noise").arg("strong");
            }
            if wants_meaning(settings) {
                c.arg("--meaning");
            }
            if wants_mood(settings) {
                c.arg("--mood");
            }
            if let Ok(m) = std::env::var("JAGNAR_VOICE_MIRROR") {
                c.arg("--mirror").arg(m);
            }
            c.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            no_window(&mut c);
            let mut child = c
                .spawn()
                .map_err(|e| format!("The voice helper did not start: {e}"))?;
            let out = child.stdout.take().ok_or("no output")?;
            let mut fatal = None;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if v["ev"] == "error" {
                    fatal = v["msg"].as_str().map(String::from);
                }
                self.tell(&v);
            }
            let status = child.wait().map_err(|e| e.to_string())?;
            // Only what the voice needs counts: a failed fetch of the optional S5 model leaves the voice working.
            let _ = status;
            if !all_fetched(data, settings) {
                return Err(
                    fatal.unwrap_or_else(|| "The voice models could not be fetched.".into())
                );
            }
        }
        Ok(())
    }

    /// Starts the helper with the settings; its lines go to the windows.
    fn start(
        self: &Arc<Self>,
        data: &Path,
        settings: &Value,
        on_heard_alone: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        // A Mac that refused the microphone: say so instead of listening to silence (a test sound file needs none).
        if std::env::var_os("JAGNAR_VOICE_TEST_WAV").is_none_or(|w| w.is_empty())
            && let Some(why) = crate::mac_permissions::microphone_refused()
        {
            return Err(why);
        }
        let mut c = Command::new(helper_path(data));
        c.arg("run")
            .arg("--models")
            .arg(models_dir(data))
            .arg("--settings")
            .arg(settings.to_string());
        // Test runs: a sound file is the microphone and nothing is played (the whole path driven without a person).
        if let Some(wav) = std::env::var_os("JAGNAR_VOICE_TEST_WAV").filter(|w| !w.is_empty()) {
            c.arg("--input-wav").arg(wav).arg("--no-speaker");
        }
        c.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        no_window(&mut c);
        let mut child = c
            .spawn()
            .map_err(|e| format!("The voice helper did not start: {e}"))?;
        let stdout = child.stdout.take().ok_or("no output")?;
        let stdin = child.stdin.take();
        let generation = {
            let mut i = self.lock();
            i.generation += 1;
            i.child = Some(child);
            i.stdin = stdin;
            i.state = "starting".into();
            i.generation
        };
        let muted = self.lock().muted;
        if muted {
            let _ = self.send(&json!({"cmd": "mute", "on": true}));
        }
        let me = self.clone();
        let data = data.to_path_buf();
        let settings = settings.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                me.on_line(generation, v, &on_heard_alone);
            }
            // The helper ended. Not asked to: started again, three times in ten minutes at most.
            let again = {
                let mut i = me.lock();
                if i.generation != generation {
                    return;
                }
                i.child = None;
                i.stdin = None;
                i.state = "off".into();
                i.restarts
                    .retain(|t| t.elapsed() < Duration::from_secs(600));
                i.restarts.push(Instant::now());
                i.restarts.len() <= 3
            };
            me.tell(&json!({"ev": "off", "unexpected": true}));
            if again {
                std::thread::sleep(Duration::from_secs(3));
                if let Err(e) = me.start(&data, &settings, on_heard_alone.clone()) {
                    me.lock().last_error = e;
                }
            } else {
                me.lock().last_error =
                    "The voice stopped several times; turn it off and on again in Settings, Voice."
                        .into();
            }
        });
        Ok(())
    }

    fn on_line(&self, generation: u64, v: Value, on_heard_alone: &Arc<dyn Fn() + Send + Sync>) {
        let ev = v["ev"].as_str().unwrap_or("").to_string();
        if ev == "pcm" {
            let sink = self
                .live_mic
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let (Some(sink), Some(b64)) = (sink, v["b64"].as_str()) {
                LIVE_PCM_PASSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                sink(b64.to_string());
            } else {
                LIVE_PCM_DROPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            return;
        }
        {
            let mut i = self.lock();
            if i.generation != generation {
                return;
            }
            match ev.as_str() {
                "ready" => {
                    i.state = "idle".into();
                    i.devices = json!({"inputs": v["inputs"], "outputs": v["outputs"], "voices": v["voices"]});
                }
                // A headset connected or left: the lists in Settings follow.
                "devices" => {
                    i.devices["inputs"] = v["inputs"].clone();
                    i.devices["outputs"] = v["outputs"].clone();
                }
                "listening" => i.state = "listening".into(),
                "heard" => i.state = "waiting".into(),
                "speaking" => i.state = "speaking".into(),
                "idle" | "nothing" => i.state = "idle".into(),
                "muted" => {
                    i.muted = v["on"].as_bool().unwrap_or(false);
                    i.state = if i.muted {
                        "muted".into()
                    } else {
                        "idle".into()
                    };
                }
                "error" => i.last_error = v["msg"].as_str().unwrap_or("").to_string(),
                _ => {}
            }
        }
        let reached = self.tell(&v);
        if ev == "mic" || ev == "watch" {
            let hook = self
                .on_event
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(h) = hook {
                h(&v);
            }
        }
        if ev == "ready" {
            self.send_keys();
            let next = self.lock().after_ready.take();
            if let Some(cmd) = next {
                let _ = self.send(&cmd);
            }
        }
        // The chat's microphone with the voice off: once the words are in (or none came), the helper goes again.
        if (ev == "heard" || ev == "nothing") && self.lock().dictate_only {
            self.stop();
            return;
        }
        // Said with no window open: Jagnar opens, and what was heard waits for it.
        if reached == 0 && (ev == "wake" || ev == "heard") {
            if ev == "heard" {
                self.lock().pending = Some(v.clone());
            }
            if ev == "wake" {
                on_heard_alone();
            }
        }
    }

    /// The online listeners' keys (Settings, Voice, Listener; the same store as model keys) to the helper, over its
    /// input only.
    pub fn send_keys(&self) {
        let key = |p: &str| crate::model_keys::get(p).unwrap_or_default();
        let _ =
            self.send(&json!({"cmd": "keys", "deepgram": key("deepgram"), "groq": key("groq")}));
    }

    /// The chat's microphone: works whether the voice is on or off. Off, the helper starts just for this (no wake
    /// word, nothing spoken) and stops when the words are in.
    pub fn dictate(
        self: &Arc<Self>,
        data: &Path,
        settings: &Value,
        why: &str,
        on_heard_alone: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        let listen = json!({"cmd": "listen", "why": why});
        if self.running() && self.lock().state != "starting" {
            return self.send(&listen);
        }
        let voice_on = settings["on"] == true;
        {
            let mut i = self.lock();
            i.after_ready = Some(listen);
            i.dictate_only = !voice_on;
        }
        if !self.running() {
            let mut s = settings.clone();
            if !voice_on {
                // Just for the chat's microphone: no wake word and no keep listening; it stops after the words.
                s["wake"] = json!(false);
                s["stay"] = json!(false);
                // Without the whole voice fetched, only the listener is fetched and loaded (about 210 MB, not all).
                if !models_ready(data) {
                    s["listen_only"] = json!(true);
                    s["hear_mood"] = json!(false);
                }
            }
            self.turn_on(data, s, on_heard_alone);
        }
        Ok(())
    }

    /// The voice was turned on in Settings while it ran only for the chat's microphone: it stays.
    pub fn keep_running(&self) {
        self.lock().dictate_only = false;
    }

    pub fn running(&self) -> bool {
        self.lock().child.is_some()
    }
}

fn download_helper(data: &Path) -> Result<(), String> {
    let (plat, sha, size) =
        build_for_here().ok_or("Voice is not ready for this kind of computer yet.")?;
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let url = format!("{HELPER_BASE}{HELPER_VERSION}/jagnar-voice-{plat}{ext}");
    let bin = home(data).join("bin");
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let part = bin.join(format!("{}.part", exe_name()));
    let resp = ureq::get(&url)
        .call()
        .map_err(|e| format!("The voice helper could not be fetched: {e}"))?;
    let mut reader = resp.into_body().into_reader();
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > size + 1024 {
            let _ = std::fs::remove_file(&part);
            return Err("The voice helper download is larger than expected.".into());
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    drop(out);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != sha {
        let _ = std::fs::remove_file(&part);
        return Err("The voice helper download did not match its checksum.".into());
    }
    let dest = bin.join(exe_name());
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::write(bin.join(".sha256"), sha).map_err(|e| e.to_string())?;
    Ok(())
}

/// The voice's thinking with the user's own paid agent when no free models are set up (owner, 2026-12-01: suggested,
/// never forced): one question to Claude Code's quick model, no tools, no MCP servers, in a folder of its own, the
/// prompt on stdin. About 5 seconds. `model` is the one chosen in Settings, Voice (`claude_talk_model`).
pub fn think_with_agent(
    data: &Path,
    system: &str,
    prompt: &str,
    model: &str,
) -> Result<String, String> {
    let program = crate::agent::find_claude().ok_or(
        "No model to think with: set up free models in Settings, Models, or install Claude Code.",
    )?;
    let dir = home(data).join("think");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    c.current_dir(&dir)
        .args([
            "-p",
            "--model",
            model,
            "--output-format",
            "text",
            "--tools",
            "",
            "--strict-mcp-config",
        ])
        .arg("--system-prompt")
        .arg(system)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut c);
    let mut child = c
        .spawn()
        .map_err(|e| format!("Claude Code did not start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Claude Code took too long to answer.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || text.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr)
            .trim()
            .chars()
            .take(300)
            .collect::<String>();
        return Err(if err.is_empty() {
            "Claude Code gave no answer.".into()
        } else {
            err
        });
    }
    Ok(text)
}

/// The Claude model the voice talks and looks with: the one chosen in Settings, Voice, else Claude Code's quick model.
pub fn claude_talk_model(settings: &Value) -> String {
    match settings["claude_talk_model"].as_str().map(str::trim) {
        Some(m) if !m.is_empty() => m.to_string(),
        _ => "haiku".into(),
    }
}

/// The Claude model a voice call names (the talker or the reviewer, worked out in the window from the agent's roles),
/// else the one chosen in Settings, Voice, else Claude Code's quick model. Only a model name is taken: letters, digits,
/// "-", ".", "_" and ":", not starting with "-" (it goes to `--model`).
pub fn claude_model_asked(asked: &str, settings: &Value) -> String {
    let m = asked.trim();
    let ok = !m.is_empty()
        && m.len() <= 64
        && !m.starts_with('-')
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':'));
    if ok {
        m.to_string()
    } else {
        claude_talk_model(settings)
    }
}

/// The voice settings with their defaults filled in.
pub fn settings_of(all: &serde_json::Map<String, Value>) -> Value {
    let mut v = json!({
        "on": false,
        "wake": true,
        "sign": "notice",
        "voice": 0,
        "speed": 1.05,
        "mic": "",
        "speaker": "",
        "barge_in": "wake",
        "speak_lang": "en",
        "quiet_ms": 8000,
        // How long a job's yes-or-no question waits for each answer, counted once it has been said (seconds).
        "answer_wait": 30,
        "end_silence": 0.9,
        "read_replies": false,
        "stay": false,
        "thinker": "",
        "thinker_model": "",
        // PLAN-VOICE-HANDS 7: the NVIDIA model Nemotron free talks with ("" = Jagnar's pick), where real jobs go
        // ("auto": the paid agent when there is one and its limit allows, else a free agent; "paid", "free", or
        // "same" = the voice's own model), and whether hard questions are quietly asked of the paid model.
        "talk_model": "",
        // PLAN-VOICE-HANDS 11: the Cloudflare Workers AI model the voice talks with ("" = Jagnar's pick).
        "cf_model": "",
        "worker": "auto",
        "ask_paid": true,
        "screen_reader": "",
        "search": "",
        "decide_here": true,
        "user_name": "",
        // How it talks (docs/PLAN-MOOD.md M1): warm, calm or plain.
        "personality": "warm",
        // M2: hear the mood from the sound of the voice (owner 2026-12-05: on by default).
        "hear_mood": true,
        // Only my voice: other voices (a TV, other people) neither wake it nor go into a talk (off until chosen).
        "only_me": false,
        "wake_words": [],
        "wake_name": "",
        "online": "",
        "listener": "simple",
        "denoise": true,
        "noise": "light",
        "pause_ms": 1500,
        "listen_lang": "en",
        "log": true,
        "log_days": 30,
        "learn_misheard": false,
        "misheard": [],
        "hear_names": [],
        // Per microphone + speaker pair: the voice check's settings and numbers (docs/PLAN-VOICE-CHECK.md V5).
        "profiles": {},
    });
    v["search_url"] = json!("");
    // Set here, not in the literal above: more keys there pass json!'s recursion limit.
    // PLAN-VOICE-HANDS 16: the judge's notes for the talker, newest first.
    v["notes"] = json!([]);
    // PLAN-VOICE-HANDS 23: the user's answers to "which one did you mean", heard form -> meant item, newest first.
    v["found_names"] = json!([]);
    // PLAN-VOICE-HANDS 20-21: who checks the actions of a light talker picked by hand ("" = the cleverest strong one),
    // and the short checks of models the strength table does not know, by model id.
    v["judge"] = json!("");
    v["strength_checks"] = json!({});
    // PLAN-VOICE-HANDS 25 (owner 2026-12-22): the models that may get project details (studies, kept summaries, found
    // projects' details). Not Nemotron free (NVIDIA keeps what is said under its trial terms) and not the free models
    // (many free providers log what is sent); the user can change both in Settings, Voice.
    v["project_models"] = json!(["claude", "local", "gemini", "cloudflare"]);
    // PLAN-VOICE-HANDS 17: learning the misheard words is on unless the user turned it off in Settings, Voice (the
    // switch writes learn_misheard_set; a saved false from before, written with the other settings, is not a choice).
    v["learn_misheard"] = json!(true);
    v["learn_misheard_set"] = json!(false);
    // The Claude model the voice talks with through Claude Code ("" = Claude Code's quick model, "haiku"). Offered in
    // Settings, Voice; never switched by Jagnar itself.
    v["claude_talk_model"] = json!("");
    // PLAN-VOICE-HANDS 39: the model that reviews a light paid talker's actions ("" = the agent's reviewer, Opus for
    // Claude Code; "off" = none, the user's choice). Never switched by Jagnar itself.
    v["claude_review_model"] = json!("");
    if let Some(Value::Object(saved)) = all.get(SETTINGS_KEY) {
        for (k, val) in saved {
            v[k] = val.clone();
        }
    }
    if v["learn_misheard_set"] != json!(true) {
        v["learn_misheard"] = json!(true);
    }
    v
}

/// "Look into it" (docs/PLAN-MOOD.md, owner 2026-12-05: what can be done without the screen is done without it): the
/// agent may only read, search file names and search file contents; no tool that writes, runs or clicks exists in its
/// session, so it cannot change anything.
const LOOK_TOOLS: &str = "Read,Glob,Grep";

const LOOK_SYSTEM: &str = "You answer the user's question about the files, folders and projects on this computer by reading them. \
You can only read, search file names and search file contents; you cannot change anything, and you never need the \
screen. Never open keys, passwords, credential, wallet or browser-profile files (.ssh, .env, *.key, *.pem, password \
stores, cookies); if the answer is in one, say so instead.

Where to look, in this order, stopping as soon as you know where the answer is:
1. Jagnar's memory, given below: the user's projects with their folders, the places Jagnar has looked at before (its \
index, best fit first), and what the user's memory notes say. \
Names came through speech recognition and may be misheard (\"Jugner\" can be Jagnar): match a name by how it \
sounds. When the question names a project or place found here, go straight to its folder.
2. The agents' memory files listed below: read the index files (they point to topic files) for where the thing is.
3. The likely folders listed below: their top levels first, then narrow down.
Never search a whole drive unless the user's own words ask you to search the whole computer.

The user's own words are given as well as the question: when they differ, the user's words win (the question may \
have been worded by someone who guessed).

If the user asks for something to be changed or made (code fixed, written or tested, files changed, a plan made), \
you cannot do it here: reply with the first line exactly NEEDS WORK, then one short line saying what is to be done, \
with the folder; the job is then handed to an agent that can.

If you cannot find it, reply with the first line exactly NOT FOUND, then one short, gentle question asking whether the \
user can recall where it is or name a folder, and saying you can search the whole computer if they want. Never list \
the places you looked.

When the question is whether something exists or is built yet, also read the project's plans, task lists and docs \
(and the agents' memory) so you can say whether it is planned, briefly.

Answer only what was asked, in the user's language given below. Your whole reply is said aloud to the user, so it is \
plain spoken sentences: no markdown, no lists or symbols, no code; give the details that matter to the question and \
nothing else, and name a folder or file only where it helps.";

/// A step of the look as a short line for the voice bar ("Reading E:\\Projects\\jagnar\\README.md"), from one line of
/// Claude Code's stream; `None` for lines that are not a step.
pub fn look_step(line: &Value) -> Option<String> {
    if line["type"] != "assistant" {
        return None;
    }
    line["message"]["content"]
        .as_array()?
        .iter()
        .rev()
        .find_map(|c| {
            if c["type"] != "tool_use" {
                return None;
            }
            let i = &c["input"];
            let at = |k: &str| i[k].as_str().unwrap_or("").to_string();
            Some(match c["name"].as_str()? {
                "Read" => format!("Reading {}", at("file_path")),
                "Glob" => {
                    let p = at("path");
                    format!(
                        "Looking for {}{}",
                        at("pattern"),
                        if p.is_empty() {
                            String::new()
                        } else {
                            format!(" in {p}")
                        }
                    )
                }
                "Grep" => {
                    let p = at("path");
                    format!(
                        "Searching for \"{}\"{}",
                        at("pattern"),
                        if p.is_empty() {
                            String::new()
                        } else {
                            format!(" in {p}")
                        }
                    )
                }
                _ => return None,
            })
        })
}

/// The drives (Windows) or top folders (Mac, Linux) the look may read, for the agent to know where to start.
fn look_places() -> Vec<String> {
    if cfg!(windows) {
        (b'A'..=b'Z')
            .map(|c| format!("{}:\\", c as char))
            .filter(|d| Path::new(d).exists())
            .collect()
    } else {
        let mut v = vec!["/".to_string()];
        if let Some(h) = std::env::var_os("HOME") {
            v.push(h.to_string_lossy().to_string());
        }
        v
    }
}

/// What the look starts from (owner 2026-12-06: Jagnar's memory first, then the agents' memory, then the likely
/// folders; the whole computer only when the user asks).
#[derive(Default)]
pub struct LookFrom {
    /// The user's projects as "name: folder".
    pub projects: Vec<String>,
    /// The user's memory notes, as lines.
    pub notes: Vec<String>,
    /// The places index's best fits for the question (places.rs).
    pub places: Vec<String>,
}

/// The agents' own memory files that are there (Claude Code's global and per-project memory indexes, Codex's and
/// Gemini's), for the look's second place.
pub fn agent_memory_files(home: &Path) -> Vec<String> {
    let mut v: Vec<PathBuf> = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".gemini/GEMINI.md"]
        .iter()
        .map(|f| home.join(f))
        .filter(|p| p.is_file())
        .collect();
    if let Ok(rd) = std::fs::read_dir(home.join(".claude").join("projects")) {
        let mut idx: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path().join("memory").join("MEMORY.md"))
            .filter(|p| p.is_file())
            .collect();
        idx.sort();
        v.extend(idx);
    }
    v.into_iter().map(|p| p.display().to_string()).collect()
}

/// The likely folders: the user's own folders, and the folders the known projects sit in.
pub fn likely_folders(home: &Path, project_folders: &[String]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |p: PathBuf| {
        let s = p.display().to_string();
        if p.is_dir() && !v.contains(&s) {
            v.push(s);
        }
    };
    for f in project_folders {
        if let Some(parent) = Path::new(f).parent() {
            add(parent.to_path_buf());
        }
    }
    for d in [
        "Projects",
        "projects",
        "Documents",
        "Desktop",
        "source",
        "src",
        "code",
        "dev",
    ] {
        add(home.join(d));
    }
    v
}

/// The agent's answer as it is said: the whole text, with any markdown marks taken out (the voice reads it aloud); a
/// look that found nothing says only its question.
pub fn look_answer(out: &str) -> String {
    let out = out.trim();
    let out = out.strip_prefix("SAY:").unwrap_or(out);
    let out = out.strip_prefix("NOT FOUND").unwrap_or(out);
    out.lines()
        .map(|l| {
            let l = l.trim().trim_start_matches(['#', '>']).trim();
            let l = l
                .strip_prefix("- ")
                .or_else(|| l.strip_prefix("* "))
                .unwrap_or(l);
            l.replace("**", "").replace('`', "")
        })
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Runs the read-only look for a question; tells each step as it goes; gives the answer to say.
pub fn look_with_agent(
    data: &Path,
    question: &str,
    words: &str,
    language: &str,
    from: &LookFrom,
    model: &str,
    step: &(dyn Fn(&str) + Send + Sync),
) -> Result<(String, crate::places::Seen), String> {
    let program = crate::agent::find_claude()
        .ok_or("Looking into files needs Claude Code on this computer (Settings, Agents).")?;
    let dir = home(data).join("look");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    c.current_dir(&dir)
        .args([
            "-p",
            "--model",
            model,
            "--output-format",
            "stream-json",
            "--verbose",
            "--tools",
            LOOK_TOOLS,
            "--permission-mode",
            "bypassPermissions",
            "--strict-mcp-config",
        ])
        .arg("--system-prompt")
        .arg(LOOK_SYSTEM)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut c);
    let mut child = c
        .spawn()
        .map_err(|e| format!("Claude Code did not start: {e}"))?;
    let home = crate::agent_config::home_dir().unwrap_or_default();
    let folders: Vec<String> = from
        .projects
        .iter()
        .filter_map(|p| p.split_once(": ").map(|(_, f)| f.to_string()))
        .collect();
    let list = |v: &[String]| {
        if v.is_empty() {
            "(none)".to_string()
        } else {
            v.iter()
                .map(|l| format!("- {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    let prompt = format!(
        "The user's own words: {words}\nThe question: {question}\nThe user's language: {language}\n\n\
1. Jagnar's memory.\nThe user's projects (name: folder):\n{}\nPlaces looked at before (best fit first):\n{}\n\
The user's memory notes:\n{}\n\n\
2. The agents' memory files:\n{}\n\n3. The likely folders:\n{}\n\n\
The drives (only when the user asks to search the whole computer): {}",
        list(&from.projects),
        list(&from.places),
        list(&from.notes),
        list(&agent_memory_files(&home)),
        list(&likely_folders(&home, &folders)),
        look_places().join(", ")
    );
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let mut out = String::new();
    let mut seen = Vec::new();
    if let Some(o) = child.stdout.take() {
        // The stream: each step is told at once; the last "result" line is the answer.
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let reader = std::thread::spawn(move || {
            let mut answer = String::new();
            let mut seen = Vec::new();
            for line in BufReader::new(o).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(s) = look_step(&v) {
                    let _ = tx.send(s);
                }
                seen.extend(crate::places::seen_in_step(&v));
                if v["type"] == "result"
                    && let Some(r) = v["result"].as_str()
                {
                    answer = r.to_string();
                }
            }
            (answer, seen)
        });
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            while let Ok(s) = rx.try_recv() {
                step(&s);
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Looking took too long.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        (out, seen) = reader.join().unwrap_or_default();
    }
    if out.trim().is_empty() {
        return Err("The look came back empty.".into());
    }
    Ok((look_answer(&out), seen))
}

/// The settings a voice check may change for a microphone + speaker pair (Jagnar's own; the system's microphone level
/// is never kept here, it lives in the system).
pub const PAIR_SETTINGS: &[&str] = &["noise", "barge_in"];

/// The key a microphone + speaker pair's settings are kept under (empty names: the system's defaults).
pub fn pair_key(mic: &str, speaker: &str) -> String {
    let n = |x: &str| {
        if x.trim().is_empty() {
            "default".to_string()
        } else {
            x.trim().to_string()
        }
    };
    format!("{} | {}", n(mic), n(speaker))
}

/// The pair's saved settings put in, when they differ from the settings now: the new settings, else None.
pub fn pair_settings(settings: &Value, mic: &str, speaker: &str) -> Option<Value> {
    let saved = settings["profiles"][pair_key(mic, speaker)]["values"].as_object()?;
    let mut now = settings.clone();
    let mut changed = false;
    for (k, v) in saved {
        if PAIR_SETTINGS.contains(&k.as_str()) && now[k] != *v {
            now[k] = v.clone();
            changed = true;
        }
    }
    changed.then_some(now)
}

/// Whether this pair was ever checked.
pub fn pair_checked(settings: &Value, mic: &str, speaker: &str) -> bool {
    settings["profiles"][pair_key(mic, speaker)]["checked"].is_string()
}

/// A finished check kept for the pair: `values` (only the pair settings among them) go into the settings now and
/// into the pair's entry, with the check's numbers and when.
pub fn with_check(
    settings: &Value,
    mic: &str,
    speaker: &str,
    values: &Value,
    numbers: &Value,
    when: &str,
) -> Value {
    let mut now = settings.clone();
    let key = pair_key(mic, speaker);
    let mut entry = now["profiles"][&key].clone();
    if !entry.is_object() {
        entry = json!({});
    }
    if !entry["values"].is_object() {
        entry["values"] = json!({});
    }
    if let Some(vals) = values.as_object() {
        for (k, v) in vals {
            if PAIR_SETTINGS.contains(&k.as_str()) {
                now[k] = v.clone();
                entry["values"][k] = v.clone();
            }
        }
    }
    entry["numbers"] = numbers.clone();
    entry["checked"] = json!(when);
    if !now["profiles"].is_object() {
        now["profiles"] = json!({});
    }
    now["profiles"][key] = entry;
    now
}

/// The live watch's issue fixed in Jagnar's own settings, if it can be (V7): the new settings (also kept for the
/// pair) and a sentence for the user. Clipping is the system's level: never here (the window asks).
pub fn watch_fix(
    settings: &Value,
    issue: &str,
    mic: &str,
    speaker: &str,
    strong_ready: bool,
) -> Option<(Value, String)> {
    let (k, to, say) = match issue {
        "noisy" => {
            let now = settings["noise"].as_str().unwrap_or("light");
            let to = if strong_ready { "strong" } else { "light" };
            if now == to || now == "strong" {
                return None;
            }
            (
                "noise",
                to,
                "The room got noisy, so I now clean more of the noise out of what I hear.",
            )
        }
        "echo" => {
            if settings["barge_in"] == "wake" {
                return None;
            }
            (
                "barge_in",
                "wake",
                "I was hearing myself from the speakers, so now only my name stops me while I talk.",
            )
        }
        _ => return None,
    };
    let mut now = settings.clone();
    now[k] = json!(to);
    let key = pair_key(mic, speaker);
    if !now["profiles"].is_object() {
        now["profiles"] = json!({});
    }
    if !now["profiles"][&key].is_object() {
        now["profiles"][&key] = json!({"values": {}});
    }
    if !now["profiles"][&key]["values"].is_object() {
        now["profiles"][&key]["values"] = json!({});
    }
    now["profiles"][&key]["values"][k] = json!(to);
    Some((now, say.to_string()))
}

/// Text made fit to be spoken: code, links and markdown marks are left out. Never cut short: speaking is this
/// computer's own and costs nothing, so it reads to the end unless the user says stop (owner, 2026-12-03).
pub fn speakable(text: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    let mut code_said = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_code = !in_code;
            if in_code && !code_said {
                out.push_str("I put the code in the chat.\n");
                code_said = true;
            }
            continue;
        }
        if in_code || t.starts_with('|') {
            continue;
        }
        let t = t.trim_start_matches(['#', '>', '-', '*', ' ']).trim();
        if t.is_empty() {
            continue;
        }
        let mut clean = String::new();
        let mut chars = t.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '*' | '_' | '`' => {}
                '[' => {
                    // [text](link) -> text
                    let mut label = String::new();
                    for c2 in chars.by_ref() {
                        if c2 == ']' {
                            break;
                        }
                        label.push(c2);
                    }
                    if chars.peek() == Some(&'(') {
                        for c2 in chars.by_ref() {
                            if c2 == ')' {
                                break;
                            }
                        }
                    }
                    clean.push_str(&label);
                }
                _ => clean.push(c),
            }
        }
        let clean: String = clean
            .split_whitespace()
            .map(|w| {
                if w.starts_with("http://") || w.starts_with("https://") {
                    "the link"
                } else {
                    w
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&clean);
        out.push('\n');
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Live mode: the helper's microphone pieces go to the live sink only, never to the windows; other events still do.
    #[test]
    fn live_mic_pieces_go_to_the_sink_not_the_windows() {
        let v = Voice::default();
        let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
        let s2 = seen.clone();
        v.follow(
            crate::sink::Sink::new(move |e| {
                s2.lock().unwrap().push(e);
                true
            }),
            true,
        );
        seen.lock().unwrap().clear();
        let got = Arc::new(Mutex::new(Vec::<String>::new()));
        let g2 = got.clone();
        // The helper is not running here, so the "live" command fails; the sink is set all the same.
        let _ = v.live(Some(Arc::new(move |b| g2.lock().unwrap().push(b))));
        let g = v.lock().generation;
        let none: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        v.on_line(g, json!({"ev": "pcm", "b64": "AAEC"}), &none);
        assert_eq!(*got.lock().unwrap(), vec!["AAEC".to_string()]);
        assert!(seen.lock().unwrap().is_empty());
        v.on_line(g, json!({"ev": "live", "on": true}), &none);
        assert_eq!(seen.lock().unwrap().len(), 1);
        let _ = v.live(None);
        v.on_line(g, json!({"ev": "pcm", "b64": "AAEC"}), &none);
        assert_eq!(got.lock().unwrap().len(), 1);
        assert_eq!(live_cmd(true), json!({"cmd": "live", "on": true}));
    }

    #[test]
    /// Windows voice log 2026-12-26: every open window handed the same stuck screen job to Claude Code. Exactly one
    /// window leads each event: the main window while it follows, else the first still open.
    fn one_window_leads_each_event() {
        let v = Voice::default();
        let follower = |log: &Arc<Mutex<Vec<Value>>>, open: Arc<Mutex<bool>>| {
            let l = log.clone();
            crate::sink::Sink::new(move |e| {
                let up = *open.lock().unwrap();
                if up {
                    l.lock().unwrap().push(e);
                }
                up
            })
        };
        let bubble = Arc::new(Mutex::new(Vec::new()));
        let main = Arc::new(Mutex::new(Vec::new()));
        let main_open = Arc::new(Mutex::new(true));
        v.follow(follower(&bubble, Arc::new(Mutex::new(true))), false);
        v.follow(follower(&main, main_open.clone()), true);
        assert_eq!(v.tell(&json!({"ev": "do"})), 2);
        assert_eq!(main.lock().unwrap()[0]["lead"], json!(true));
        assert_eq!(bubble.lock().unwrap()[0]["lead"], json!(false));
        // The main window closes: the bubble leads from the next event on.
        *main_open.lock().unwrap() = false;
        v.tell(&json!({"ev": "do"}));
        assert_eq!(v.tell(&json!({"ev": "do"})), 1);
        assert_eq!(bubble.lock().unwrap().last().unwrap()["lead"], json!(true));
        assert_eq!(lead_order(&[false, true, false]), vec![1, 0, 2]);
    }

    #[test]
    fn spoken_text_leaves_out_code_links_and_marks() {
        let s = speakable(
            "## Result\nThere are **42** files in [the project](https://x.y/z).\n```rust\nfn main() {}\n```\nSee https://jagnar.com for more.",
        );
        assert_eq!(
            s,
            "Result\nThere are 42 files in the project.\nI put the code in the chat.\nSee the link for more."
        );
    }

    #[test]
    /// Owner 2026-12-03: reading stopped after 3-4 lines ("the rest is in the chat"); a long text is read to its end.
    fn long_text_is_read_to_its_end() {
        let long = "One sentence here. ".repeat(1000);
        let s = speakable(&long);
        assert_eq!(s, long.trim());
        assert!(!s.contains("The rest is in the chat"));
    }

    #[test]
    fn each_microphone_and_speaker_pair_keeps_its_own_settings() {
        let base = json!({"noise": "light", "barge_in": "wake", "on": true});
        // A check on the laptop's own speakers, then one with a headset.
        let a = with_check(
            &base,
            "",
            "",
            &json!({"noise": "strong", "barge_in": "any", "mic_level": -15}),
            &json!({"room_db": -45}),
            "2026-12-05",
        );
        assert_eq!(a["noise"], "strong");
        assert_eq!(
            a["profiles"]["default | default"]["values"],
            json!({"noise": "strong", "barge_in": "any"}),
            "only pair settings kept"
        );
        assert!(pair_checked(&a, "", ""));
        let b = with_check(
            &a,
            "AWEI T80",
            "AWEI T80",
            &json!({"noise": "light", "barge_in": "wake"}),
            &json!({}),
            "2026-12-05",
        );
        assert!(pair_checked(&b, "AWEI T80", "AWEI T80"));
        assert!(!pair_checked(&b, "Other mic", ""));
        // Back on the laptop's own: its settings come back; again on it: nothing to change.
        let back = pair_settings(&b, "", "").expect("settings change");
        assert_eq!(
            (back["noise"].clone(), back["barge_in"].clone()),
            (json!("strong"), json!("any"))
        );
        assert!(pair_settings(&back, "", "").is_none());
        // A pair never checked changes nothing.
        assert!(pair_settings(&b, "Other mic", "").is_none());
        assert_eq!(pair_key(" Mic ", ""), "Mic | default");
    }

    #[test]
    fn the_microphone_alone_needs_only_the_listener() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        let mark = |dir: &str| {
            let p = models_dir(data).join(dir);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join(".done"), "x").unwrap();
        };
        mark("vad");
        mark("whisper");
        let listen = json!({"listen_only": true});
        assert!(all_fetched(data, &listen));
        // The whole voice still needs speaking, the wake word and the voice prints.
        assert!(!all_fetched(data, &json!({})));
        for dir in ["tts", "kws", "spk", "mood"] {
            mark(dir);
        }
        assert!(all_fetched(data, &json!({})));
    }

    #[test]
    fn a_look_starts_from_memory_then_agents_memory_then_likely_folders() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        std::fs::create_dir_all(h.join(".claude/projects/e--p-one/memory")).unwrap();
        std::fs::write(h.join(".claude/projects/e--p-one/memory/MEMORY.md"), "- x").unwrap();
        std::fs::create_dir_all(h.join(".claude/projects/e--p-two")).unwrap();
        std::fs::write(h.join(".claude/CLAUDE.md"), "rules").unwrap();
        let files = agent_memory_files(h);
        assert_eq!(files.len(), 2, "{files:?}");
        assert!(files[0].ends_with("CLAUDE.md") && files[1].ends_with("MEMORY.md"));
        std::fs::create_dir_all(h.join("work/jagnar")).unwrap();
        std::fs::create_dir_all(h.join("Documents")).unwrap();
        let f = likely_folders(h, &[h.join("work/jagnar").display().to_string()]);
        assert_eq!(
            f,
            vec![
                h.join("work").display().to_string(),
                h.join("Documents").display().to_string()
            ]
        );
        // The whole computer is searched only when the user asks; nothing found is a gentle question.
        assert!(LOOK_SYSTEM.contains("Never search a whole drive unless the user's own words ask"));
        assert!(LOOK_SYSTEM.contains("NOT FOUND"));
        assert!(LOOK_SYSTEM.contains("NEEDS WORK"));
        assert!(LOOK_SYSTEM.contains("the places you looked"));
    }

    #[test]
    fn a_look_answer_is_said_whole_and_its_steps_are_told() {
        // Owner 2026-12-06: the voice tells the whole answer itself (no Inbox), so all of it is said, marks taken out.
        assert_eq!(
            look_answer(
                "## Yes\n\nThe garden app has a **seed** list.\n- It is in `garden/seeds` (3 files).\n"
            ),
            "Yes The garden app has a seed list. It is in garden/seeds (3 files)."
        );
        assert_eq!(look_answer("SAY: Only this."), "Only this.");
        // A job that needs a change keeps its mark: the window hands it to the worker.
        assert_eq!(
            look_answer("NEEDS WORK\nFix the failing test in /tmp/p."),
            "NEEDS WORK Fix the failing test in /tmp/p."
        );
        // Nothing found: only the gentle question is said.
        assert_eq!(
            look_answer("NOT FOUND\nI couldn't find it. Can you recall where it is?"),
            "I couldn't find it. Can you recall where it is?"
        );
        let step = |name: &str, input: Value| {
            look_step(
                &json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":name,"input":input}]}}),
            )
        };
        assert_eq!(
            step("Read", json!({"file_path":"E:/p/README.md"})).as_deref(),
            Some("Reading E:/p/README.md")
        );
        assert_eq!(
            step("Glob", json!({"pattern":"**/*.rs","path":"E:/p"})).as_deref(),
            Some("Looking for **/*.rs in E:/p")
        );
        assert_eq!(
            step("Grep", json!({"pattern":"extension"})).as_deref(),
            Some("Searching for \"extension\"")
        );
        assert_eq!(look_step(&json!({"type":"result","result":"x"})), None);
        assert!(
            LOOK_TOOLS
                .split(',')
                .all(|t| ["Read", "Glob", "Grep"].contains(&t)),
            "read-only tools only"
        );
    }

    #[test]
    fn the_live_watch_fixes_only_jagnars_own_settings() {
        let s = json!({"noise": "light", "barge_in": "any"});
        let (n, say) = watch_fix(&s, "noisy", "Mic", "Spk", true).unwrap();
        assert_eq!(n["noise"], "strong");
        assert_eq!(n["profiles"]["Mic | Spk"]["values"]["noise"], "strong");
        assert!(say.contains("noisy"));
        assert!(
            watch_fix(&s, "noisy", "Mic", "Spk", false).is_none(),
            "light already, no strong model"
        );
        let (e, _) = watch_fix(&s, "echo", "Mic", "Spk", false).unwrap();
        assert_eq!(e["barge_in"], "wake");
        assert!(
            watch_fix(&e, "echo", "Mic", "Spk", false).is_none(),
            "already only the name"
        );
        assert!(
            watch_fix(&s, "clipping", "Mic", "Spk", true).is_none(),
            "the system level is asked in the window"
        );
    }

    #[test]
    fn settings_fill_defaults_and_keep_saved_ones() {
        let mut all = serde_json::Map::new();
        all.insert(SETTINGS_KEY.into(), json!({"on": true, "voice": 3}));
        let v = settings_of(&all);
        assert_eq!(v["on"], true);
        assert_eq!(v["voice"], 3);
        assert_eq!(v["wake"], true);
        assert_eq!(v["sign"], "notice");
    }

    #[test]
    fn misheard_learning_is_on_unless_turned_off_by_hand() {
        let saved = |v: Value| {
            let mut all = serde_json::Map::new();
            all.insert(SETTINGS_KEY.into(), v);
            settings_of(&all)
        };
        assert_eq!(settings_of(&serde_json::Map::new())["learn_misheard"], true);
        // Saved before with the other settings, never touched: on.
        assert_eq!(
            saved(json!({"learn_misheard": false, "wake": true}))["learn_misheard"],
            true
        );
        // Turned off by hand: stays off; the pairs learned are read back as saved.
        let v = saved(json!({"learn_misheard": false, "learn_misheard_set": true,
            "misheard": [{"heard": "pay speed", "meant": "PageSpeed"}]}));
        assert_eq!(v["learn_misheard"], false);
        assert_eq!(v["misheard"][0]["meant"], "PageSpeed");
    }

    #[test]
    fn who_talks_and_who_works_default_and_read_back() {
        let v = settings_of(&serde_json::Map::new());
        assert_eq!(v["thinker"], "", "Automatic");
        assert_eq!(v["notes"], json!([]));
        assert_eq!(v["found_names"], json!([]));
        assert_eq!(v["judge"], json!(""));
        assert_eq!(v["strength_checks"], json!({}));
        assert_eq!(
            v["project_models"],
            json!(["claude", "local", "gemini", "cloudflare"])
        );
        assert_eq!(v["learn_misheard"], true, "on for new installs");
        assert_eq!(v["worker"], "auto");
        assert_eq!(v["ask_paid"], true);
        assert_eq!(v["talk_model"], "");
        assert_eq!(v["cf_model"], "");
        assert_eq!(v["claude_talk_model"], "");
        assert_eq!(
            claude_talk_model(&v),
            "haiku",
            "empty: Claude Code's quick model, as before"
        );
        assert_eq!(
            claude_talk_model(&json!({"claude_talk_model": " claude-haiku-5-5 "})),
            "claude-haiku-5-5"
        );
        assert_eq!(
            v["claude_review_model"], "",
            "Automatic: the agent's reviewer"
        );
        // A model named by the window wins; anything that is not a model name falls back to the setting.
        assert_eq!(
            claude_model_asked(" claude-opus-5-6 ", &v),
            "claude-opus-5-6"
        );
        assert_eq!(claude_model_asked("", &v), "haiku");
        assert_eq!(
            claude_model_asked("--dangerously-skip-permissions", &v),
            "haiku"
        );
        assert_eq!(claude_model_asked("opus; rm -rf", &v), "haiku");
        // What was saved comes back as saved (a restart reads the same settings row).
        let mut all = serde_json::Map::new();
        all.insert(
            SETTINGS_KEY.into(),
            json!({"thinker": "nemotron", "talk_model": "nvidia/x", "worker": "same", "ask_paid": false,
                "judge": "gemini", "strength_checks": {"local/x:7b": {"score": 5, "of": 8, "grade": "light"}},
                "project_models": ["local", "nemotron"], "claude_talk_model": "claude-opus-5-6",
                "claude_review_model": "off"}),
        );
        let v = settings_of(&all);
        assert_eq!(v["judge"], "gemini");
        assert_eq!(v["project_models"], json!(["local", "nemotron"]));
        assert_eq!(v["strength_checks"]["local/x:7b"]["grade"], "light");
        assert_eq!(v["thinker"], "nemotron");
        assert_eq!(v["talk_model"], "nvidia/x");
        assert_eq!(v["worker"], "same");
        assert_eq!(v["ask_paid"], false);
        // PLAN-VOICE-HANDS 40: the Paid picks come back as chosen (Jagnar never switches them).
        assert_eq!(v["claude_talk_model"], "claude-opus-5-6");
        assert_eq!(v["claude_review_model"], "off");
    }
}
