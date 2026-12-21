//! Microphone in, speaker out (cpal: WASAPI on Windows, ALSA/PulseAudio/PipeWire on Linux, CoreAudio on macOS).
//! The microphone is turned into 16 kHz mono for the engine; speech made by the voice is turned into the speaker's
//! own rate and channels.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use sherpa_onnx::LinearResampler;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub const RATE: i32 = 16000;

fn name_of(d: &cpal::Device) -> String {
    d.description()
        .map(|x| x.name().to_string())
        .unwrap_or_else(|_| "unknown".into())
}

/// The system's default microphone and speaker now (a Bluetooth headset connecting changes them).
pub fn default_names() -> (String, String) {
    let host = cpal::default_host();
    (
        host.default_input_device()
            .map(|d| name_of(&d))
            .unwrap_or_default(),
        host.default_output_device()
            .map(|d| name_of(&d))
            .unwrap_or_default(),
    )
}

/// The product a device belongs to, from its name: "Headphones (AWEI T80)" and "Headset (AWEI T80 Hands-Free)" are
/// both "awei t80" (Windows puts the product in brackets); "AWEI T80" (the Mac) is the name itself.
fn product_of(name: &str) -> String {
    let n = name.trim();
    let inner = match (n.find('('), n.rfind(')')) {
        (Some(a), Some(b)) if b > a => &n[a + 1..b],
        _ => n,
    };
    let mut p = inner.trim().to_lowercase();
    for tail in [
        " hands-free ag audio",
        " hands-free",
        " stereo",
        " - mono",
        " - stereo",
    ] {
        if let Some(cut) = p.strip_suffix(tail) {
            p = cut.trim().to_string();
        }
    }
    p
}

/// Whether a speaker is the computer's own (built-in speakers, a display): its microphone, if any, is not followed.
fn built_in_output(name: &str) -> bool {
    let n = name.to_lowercase();
    let worn = [
        "headset",
        "headphone",
        "earphone",
        "earbud",
        "buds",
        "airpods",
    ]
    .iter()
    .any(|w| n.contains(w));
    !worn
        && [
            "speaker", "built-in", "internal", "macbook", "hdmi", "display", "monitor",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// With no microphone chosen in Settings: the microphone of the headset the sound goes to (a wireless headset is heard
/// at once, though Windows keeps the laptop's microphone as its default), else the system's default. A microphone
/// chosen in Settings is never changed by this.
pub fn following_mic(inputs: &[String], default_in: &str, default_out: &str) -> String {
    if default_out.is_empty() || built_in_output(default_out) {
        return default_in.to_string();
    }
    let out = product_of(default_out);
    if out.is_empty() || product_of(default_in) == out {
        return default_in.to_string();
    }
    inputs
        .iter()
        .find(|i| product_of(i) == out)
        .cloned()
        .unwrap_or_else(|| default_in.to_string())
}

/// With no speaker chosen in Settings, while the headset's own microphone is followed (`following_mic`): that
/// headset's call output ("Headset (AWEI T80 Hands-Free)"). A Bluetooth headset whose microphone is open switches to
/// its call mode, and its stereo output ("Headphones (AWEI T80)", Windows' default) goes silent: the voice answered
/// and nothing was heard (owner 2026-12-21). "" = the system's default, as before.
pub fn following_speaker(
    inputs: &[String],
    outputs: &[String],
    default_in: &str,
    default_out: &str,
) -> String {
    if following_mic(inputs, default_in, default_out) == default_in {
        return String::new();
    }
    let out = product_of(default_out);
    let same: Vec<&String> = outputs
        .iter()
        .filter(|o| o.as_str() != default_out && product_of(o) == out)
        .collect();
    same.iter()
        .find(|o| o.to_lowercase().contains("hands-free"))
        .or_else(|| {
            same.iter()
                .find(|o| o.to_lowercase().starts_with("headset"))
        })
        .map(|o| o.to_string())
        .unwrap_or_default()
}

pub fn input_names() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|ds| listed(ds).into_iter().map(|(_, n)| n).collect())
        .unwrap_or_default()
}

pub fn output_names() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices()
        .map(|ds| listed(ds).into_iter().map(|(_, n)| n).collect())
        .unwrap_or_default()
}

/// The devices worth choosing, each once, with the device's own name: what Settings lists and what a chosen name
/// opens.
fn listed(devices: impl Iterator<Item = cpal::Device>) -> Vec<(cpal::Device, String)> {
    let all: Vec<(cpal::Device, String, String)> = devices
        .map(|d| {
            let id = d.id().map(|i| i.id().to_string()).unwrap_or_default();
            let name = name_of(&d);
            (d, id, name)
        })
        .collect();
    let keep = keep_listed(
        cfg!(target_os = "linux"),
        all.iter().map(|(_, i, n)| (i.clone(), n.clone())).collect(),
    );
    keep.into_iter()
        .filter_map(|(id, name)| {
            all.iter()
                .find(|(_, i, n)| *i == id && *n == name)
                .map(|(d, _, _)| (d.clone(), name))
        })
        .collect()
}

/// Linux (ALSA) gives every route to a card (hw, plughw, dmix, surround51, …) under the same name, so one laptop
/// listed 10 microphones and 34 speakers (2026-12-05). Kept: the sound server (PipeWire or Pulse, which also reaches
/// Bluetooth headsets), each card's own route (sysdefault, which converts formats and shares the card) and the HDMI
/// outputs; each name once. "default" is left out: no choice already follows the system's default. Other systems
/// list their devices as given.
fn keep_listed(linux: bool, devices: Vec<(String, String)>) -> Vec<(String, String)> {
    if !linux {
        return devices;
    }
    let mut seen = std::collections::HashSet::new();
    devices
        .into_iter()
        .filter(|(id, _)| {
            matches!(
                id.split(':').next().unwrap_or(""),
                "pipewire" | "pulse" | "sysdefault" | "hdmi"
            )
        })
        .filter(|(_, name)| seen.insert(name.clone()))
        .collect()
}

/// The system's default speaker or microphone as the real device of that name. cpal 0.18's own default is a stand-in
/// that Windows opens another way, and once Windows switches or loses a device (a Bluetooth headset connecting or
/// dropping) that way fails for the rest of the run: "Failed to get audio client: Cannot change thread mode after it
/// is set" (owner 2026-12-22, the voice talked and nothing was heard; cpal issue 1402). The stand-in is the last try.
fn real_default(
    listed_now: Option<impl Iterator<Item = cpal::Device>>,
    stand_in: Option<cpal::Device>,
) -> Option<cpal::Device> {
    let name = stand_in.as_ref().map(name_of).unwrap_or_default();
    (!name.is_empty() && name != "unknown")
        .then(|| listed_now.and_then(|ds| pick(ds, &name)))
        .flatten()
        .or(stand_in)
}

fn default_speaker(host: &cpal::Host) -> Option<cpal::Device> {
    real_default(host.output_devices().ok(), host.default_output_device())
}

fn default_microphone(host: &cpal::Host) -> Option<cpal::Device> {
    real_default(host.input_devices().ok(), host.default_input_device())
}

fn pick(devices: impl Iterator<Item = cpal::Device>, wanted: &str) -> Option<cpal::Device> {
    listed(devices)
        .into_iter()
        .find(|(_, n)| n == wanted)
        .map(|(d, _)| d)
}

/// A sound stream kept on a thread of its own; dropping this ends the stream and the thread. Each device is opened
/// on a fresh thread: on Windows, opening a device again on a thread that opened one before can fail with "Cannot
/// change thread mode after it is set" (owner, 2026-12-01: a headset turned off left the voice deaf).
pub struct Held {
    stop: Option<std::sync::mpsc::Sender<()>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
    }
}

fn on_own_thread<R: Send + 'static>(
    open: impl FnOnce() -> Result<(Stream, R), String> + Send + 'static,
) -> Result<(Held, R), String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || match open() {
        Ok((stream, r)) => {
            let _ = ready_tx.send(Ok(r));
            let _ = stop_rx.recv();
            drop(stream);
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
        }
    });
    let r = ready_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|_| "the sound device did not answer".to_string())??;
    Ok((
        Held {
            stop: Some(stop_tx),
        },
        r,
    ))
}

/// A running microphone. Dropping it stops it.
pub struct Mic {
    _held: Held,
    pub name: String,
    pub health: Arc<MicHealth>,
}

/// Whether a microphone stream's error means it stopped working. A buffer underrun or overrun is a passing glitch: a
/// Bluetooth headset reports dozens a minute while it works, and reopening on them every 10 s made the wake word late
/// (measured on Windows with an AWEI T80, 2026-12-21).
pub fn breaks_mic(kind: cpal::ErrorKind) -> bool {
    !matches!(kind, cpal::ErrorKind::Xrun)
}

/// How a running microphone is doing: when its stream last delivered anything, and whether it reported an error. A
/// device Windows dropped leaves an open stream that delivers nothing; the main loop reopens it from this (owner
/// 2026-12-21: "Hey Jagnar" unheard after a few quiet minutes). Silence is not a fault: a Bluetooth headset sends
/// exact zeros while nobody speaks, and reopening it every 10 s made the wake word late.
pub struct MicHealth {
    opened: std::time::Instant,
    /// Milliseconds after `opened` that the stream last delivered a piece.
    last_sound_ms: std::sync::atomic::AtomicU64,
    failed: AtomicBool,
}

impl MicHealth {
    pub fn new() -> MicHealth {
        MicHealth {
            opened: std::time::Instant::now(),
            last_sound_ms: std::sync::atomic::AtomicU64::new(0),
            failed: AtomicBool::new(false),
        }
    }

    /// A piece came in (silence included).
    pub fn heard(&self, mono: &[f32]) {
        if !mono.is_empty() {
            let ms = self.opened.elapsed().as_millis() as u64;
            self.last_sound_ms.store(ms, Ordering::Relaxed);
        }
    }

    pub fn fail(&self) {
        self.failed.store(true, Ordering::Relaxed);
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// How long since the stream last delivered anything (since opening, when nothing came yet).
    pub fn quiet_for(&self) -> std::time::Duration {
        let last = self.last_sound_ms.load(Ordering::Relaxed);
        self.opened
            .elapsed()
            .saturating_sub(std::time::Duration::from_millis(last))
    }
}

impl Default for MicHealth {
    fn default() -> Self {
        MicHealth::new()
    }
}

/// Start the microphone (the named one, or the system's default) and send 16 kHz mono pieces to `out`.
/// How room noise is taken out of the microphone (Settings, Voice, Clean room noise).
#[derive(Clone, Debug)]
pub enum Noise {
    Off,
    /// RNNoise (pure Rust, tiny).
    Light,
    /// DPDFNet (the model file given): stronger, costs more.
    Strong(String),
}

/// What the speakers played, as they played it (mono, at the speaker's rate): the echo canceller takes it out of
/// the microphone, so it does not hear itself on loud speakers (2026-12-05, the laptop stopped itself).
#[derive(Clone, Default)]
pub struct FarEnd(Arc<Mutex<Played>>);

#[derive(Default)]
struct Played {
    rate: i32,
    samples: VecDeque<f32>,
}

impl FarEnd {
    /// Samples just handed to the speaker.
    pub fn played(&self, rate: i32, mono: &[f32]) {
        let mut p = self.0.lock().unwrap();
        if p.rate != rate {
            p.samples.clear();
            p.rate = rate;
        }
        p.samples.extend(mono);
        // Nobody listening (microphone closed): only the last half second is worth keeping.
        let keep = (rate / 2) as usize;
        let len = p.samples.len();
        if len > keep {
            p.samples.drain(..len - keep);
        }
    }

    fn take(&self) -> (i32, Vec<f32>) {
        let mut p = self.0.lock().unwrap();
        (p.rate, p.samples.drain(..).collect())
    }
}

/// Sound levels kept in 10 ms blocks (docs/PLAN-VOICE-CHECK.md V1): the loudest sample, samples cut off at full
/// scale, and each block's loudness in dBFS.
#[derive(Default, Clone, Debug)]
pub struct Levels {
    pub peak: f32,
    pub clipped: u64,
    pub samples: u64,
    pub blocks_db: Vec<f32>,
}

/// Below this a block counts as silence: the room's own hiss is louder on any open microphone, so long stretches
/// of it mean the driver gates the sound itself (This PC's AMD array, 2026-12-05: -94 dBFS between words).
pub const SILENT_DB: f32 = -80.0;
/// At or above this a sample counts as cut off.
pub const CLIP: f32 = 0.985;

pub fn to_db(v: f32) -> f32 {
    20.0 * (v.max(1e-9)).log10()
}

impl Levels {
    pub fn peak_db(&self) -> f32 {
        to_db(self.peak)
    }

    /// The block loudness below which `p` (0..1) of the blocks lie; -120 with no blocks.
    pub fn percentile_db(&self, p: f32) -> f32 {
        if self.blocks_db.is_empty() {
            return -120.0;
        }
        let mut b = self.blocks_db.clone();
        b.sort_by(|a, c| a.total_cmp(c));
        b[((b.len() - 1) as f32 * p.clamp(0.0, 1.0)).round() as usize]
    }

    pub fn clipped_share(&self) -> f32 {
        self.clipped as f32 / self.samples.max(1) as f32
    }

    pub fn silent_share(&self) -> f32 {
        if self.blocks_db.is_empty() {
            return 0.0;
        }
        self.blocks_db.iter().filter(|d| **d < SILENT_DB).count() as f32
            / self.blocks_db.len() as f32
    }
}

/// Feeds Levels from sound pieces of any size; `take` hands them over and starts again. At most a minute of blocks
/// is kept.
#[derive(Default)]
pub struct Meter(Mutex<(Levels, f64, usize)>);

const KEEP_BLOCKS: usize = 6000;

impl Meter {
    pub fn feed(&self, x: &[f32], rate: i32) {
        let block = (rate / 100).max(1) as usize;
        let mut g = self.0.lock().unwrap();
        let (lv, sum, n) = &mut *g;
        for s in x {
            let a = s.abs();
            lv.peak = lv.peak.max(a);
            if a >= CLIP {
                lv.clipped += 1;
            }
            lv.samples += 1;
            *sum += (*s as f64) * (*s as f64);
            *n += 1;
            if *n >= block {
                lv.blocks_db.push(to_db((*sum / *n as f64).sqrt() as f32));
                if lv.blocks_db.len() > KEEP_BLOCKS {
                    lv.blocks_db.drain(..lv.blocks_db.len() - KEEP_BLOCKS);
                }
                *sum = 0.0;
                *n = 0;
            }
        }
    }

    pub fn take(&self) -> Levels {
        let mut g = self.0.lock().unwrap();
        g.1 = 0.0;
        g.2 = 0;
        std::mem::take(&mut g.0)
    }
}

/// `raw`: the microphone before cleaning (the voice check); `watch`: the same for the live watch (read on its own
/// clock); `left`: after the echo canceller, before the gain.
#[derive(Default)]
pub struct Meters {
    pub raw: Meter,
    pub watch: Meter,
    pub left: Meter,
}

pub fn meters() -> &'static Meters {
    static M: std::sync::OnceLock<Meters> = std::sync::OnceLock::new();
    M.get_or_init(Meters::default)
}

/// The one far end every speaker writes into and every microphone reads from.
pub fn far_end() -> FarEnd {
    static FAR: std::sync::OnceLock<FarEnd> = std::sync::OnceLock::new();
    FAR.get_or_init(FarEnd::default).clone()
}

pub fn start_mic(wanted: &str, noise: Noise, out: Sender<Vec<f32>>) -> Result<Mic, String> {
    let wanted = wanted.to_string();
    let health = Arc::new(MicHealth::new());
    let h = health.clone();
    let (held, name) = on_own_thread(move || open_mic(&wanted, noise, out, h))?;
    Ok(Mic {
        _held: held,
        name,
        health,
    })
}

fn open_mic(
    wanted: &str,
    noise: Noise,
    out: Sender<Vec<f32>>,
    health: Arc<MicHealth>,
) -> Result<(Stream, String), String> {
    free_threaded();
    let host = cpal::default_host();
    let device = if wanted.is_empty() {
        let (din, dout) = default_names();
        let follow = following_mic(&input_names(), &din, &dout);
        (follow != din)
            .then(|| host.input_devices().ok().and_then(|ds| pick(ds, &follow)))
            .flatten()
            .or_else(|| default_microphone(&host))
    } else {
        host.input_devices()
            .ok()
            .and_then(|ds| pick(ds, wanted))
            .or_else(|| default_microphone(&host))
    }
    .ok_or("no microphone found")?;
    let name = name_of(&device);
    let supported = device
        .default_input_config()
        .map_err(|e| format!("microphone: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels as usize;
    let rate = config.sample_rate as i32;
    // JAGNAR_VOICE_NO_ECHO=1 leaves the echo canceller out (to compare, or if it ever misbehaves on some computer).
    let far = std::env::var_os("JAGNAR_VOICE_NO_ECHO")
        .is_none()
        .then(far_end);
    let mut clean = Clean::new(rate, &noise, far)?;
    // The cleaning (resampling, echo, level, noise) runs on its own thread: inside the device's callback it was late
    // on a Bluetooth headset's small buffers, and Windows dropped the sound it had no room for ("buffer overrun",
    // dozens a minute: words with holes in them, 2026-12-21). The callback only hands the sound over. The thread ends
    // when the stream (and with it the sender) is dropped.
    let (raw_tx, raw_rx) = std::sync::mpsc::channel::<Vec<f32>>();
    let mut dump = Dump::start(&name, rate);
    std::thread::spawn(move || {
        for mono in raw_rx {
            // The microphone as it comes, before any cleaning: for the voice check and the live watch.
            meters().raw.feed(&mono, rate);
            meters().watch.feed(&mono, rate);
            if let Some(d) = dump.as_mut() {
                d.raw.add(&mono);
            }
            let piece = clean.take(mono);
            if let Some(d) = dump.as_mut() {
                d.clean.add(&piece);
            }
            if !piece.is_empty() {
                let _ = out.send(piece);
            }
        }
    });
    let fed = health.clone();
    let push = move |mono: Vec<f32>| {
        fed.heard(&mono);
        let _ = raw_tx.send(mono);
    };
    let err = move |e: cpal::Error| {
        eprintln!("microphone error: {e}");
        if breaks_mic(e.kind()) {
            health.fail();
        }
    };
    let stream = match format {
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], _: &_| push(to_mono(data, channels, |s| s)),
            err,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _: &_| push(to_mono(data, channels, |s| s as f32 / 32768.0)),
            err,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            config,
            move |data: &[i32], _: &_| push(to_mono(data, channels, |s| s as f32 / 2147483648.0)),
            err,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            config,
            move |data: &[u16], _: &_| {
                push(to_mono(data, channels, |s| (s as f32 - 32768.0) / 32768.0))
            },
            err,
            None,
        ),
        other => return Err(format!("microphone sample format {other} is not supported")),
    }
    .map_err(|e| format!("microphone: {e}"))?;
    stream.play().map_err(|e| format!("microphone: {e}"))?;
    Ok((stream, name))
}

/// A check only (JAGNAR_VOICE_DUMP=folder): the microphone's sound as it comes and after the cleaning, saved as two
/// WAV files per opening, to find which step spoils the words (a Bluetooth headset heard "Dhaka" as "Haka",
/// 2026-12-21). Off unless that variable is set.
struct Dump {
    raw: Wav,
    clean: Wav,
}

impl Dump {
    fn start(mic: &str, rate: i32) -> Option<Dump> {
        let dir = std::path::PathBuf::from(std::env::var_os("JAGNAR_VOICE_DUMP")?);
        std::fs::create_dir_all(&dir).ok()?;
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mic: String = mic
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        Some(Dump {
            raw: Wav::create(&dir.join(format!("{at}-{mic}-raw-{rate}.wav")), rate)?,
            clean: Wav::create(&dir.join(format!("{at}-{mic}-clean-16000.wav")), 16000)?,
        })
    }
}

/// A mono 16-bit WAV file written as the sound comes; its sizes are brought up to date about once a second.
struct Wav {
    file: std::fs::File,
    rate: u32,
    samples: u32,
    since: u32,
}

impl Wav {
    fn create(path: &std::path::Path, rate: i32) -> Option<Wav> {
        let mut w = Wav {
            file: std::fs::File::create(path).ok()?,
            rate: rate as u32,
            samples: 0,
            since: 0,
        };
        w.header();
        Some(w)
    }

    fn header(&mut self) {
        use std::io::{Seek, SeekFrom, Write};
        let data = self.samples * 2;
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&self.rate.to_le_bytes());
        h.extend_from_slice(&(self.rate * 2).to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data.to_le_bytes());
        let _ = self.file.seek(SeekFrom::Start(0));
        let _ = self.file.write_all(&h);
        let _ = self.file.seek(SeekFrom::End(0));
    }

    fn add(&mut self, x: &[f32]) {
        use std::io::Write;
        let bytes: Vec<u8> = x
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect();
        let _ = self.file.write_all(&bytes);
        self.samples += x.len() as u32;
        self.since += x.len() as u32;
        if self.since >= self.rate {
            self.since = 0;
            self.header();
        }
    }
}

/// The microphone's sound made ready for listening: raised when quiet (Gain), room noise taken out (RNNoise, the
/// pure-Rust nnnoiseless, at 48 kHz in 10 ms frames; or DPDFNet at 16 kHz; Settings, Voice, "Clean room noise"),
/// then 16 kHz mono.
pub struct Clean {
    rate: i32,
    to48: Option<LinearResampler>,
    from48: Option<LinearResampler>,
    direct: Option<LinearResampler>,
    denoise: Option<Box<nnnoiseless::DenoiseState<'static>>>,
    pending: Vec<f32>,
    gain: Gain,
    strong: Option<sherpa_onnx::OnlineSpeechDenoiser>,
    /// From the strong cleaner's rate to 16 kHz, when they differ.
    strong_back: Option<LinearResampler>,
    /// Its own voice taken out (first, before gain and noise cleaning change the sound).
    echo: Option<Echo>,
}

impl Clean {
    /// `far`: what the speakers play, taken out of the microphone (None: no echo cancelling).
    pub fn new(rate: i32, noise: &Noise, far: Option<FarEnd>) -> Result<Clean, String> {
        let den = matches!(noise, Noise::Light).then(nnnoiseless::DenoiseState::new);
        let strong = match noise {
            Noise::Strong(model) => Some(
                sherpa_onnx::OnlineSpeechDenoiser::create(
                    &sherpa_onnx::OnlineSpeechDenoiserConfig {
                        model: sherpa_onnx::OfflineSpeechDenoiserModelConfig {
                            dpdfnet: sherpa_onnx::OfflineSpeechDenoiserDpdfNetModelConfig {
                                model: Some(model.clone()),
                                attenuation_limit_db: 0.0,
                            },
                            num_threads: 1,
                            ..Default::default()
                        },
                    },
                )
                .ok_or("the strong noise cleaner (DPDFNet) did not load")?,
            ),
            _ => None,
        };
        let den_rate48 = den.is_some();
        let strong_back = strong
            .as_ref()
            .filter(|d| d.sample_rate() != RATE)
            .and_then(|d| LinearResampler::create(d.sample_rate(), RATE));
        Ok(Clean {
            rate,
            to48: (den.is_some() && rate != 48000)
                .then(|| LinearResampler::create(rate, 48000))
                .flatten(),
            from48: den
                .is_some()
                .then(|| LinearResampler::create(48000, RATE))
                .flatten(),
            direct: (den.is_none() && rate != RATE)
                .then(|| LinearResampler::create(rate, RATE))
                .flatten(),
            denoise: den,
            pending: Vec::new(),
            gain: Gain::default(),
            strong,
            strong_back,
            // At the rate the rest of the cleaning works at: 48 kHz for RNNoise, 16 kHz otherwise.
            echo: far.and_then(|f| Echo::new(f, if den_rate48 { 48000 } else { RATE })),
        })
    }

    /// Sound at the microphone's rate in, cleaned 16 kHz out.
    pub fn take(&mut self, mono: Vec<f32>) -> Vec<f32> {
        let Some(den) = self.denoise.as_mut() else {
            let piece = match self.direct.as_ref() {
                Some(r) => r.resample(&mono, false),
                None => mono,
            };
            let (mut piece, hold) = match self.echo.as_mut() {
                Some(e) => (e.cancel(piece), e.speaking()),
                None => (piece, false),
            };
            self.gain.apply(&mut piece, RATE, hold);
            if let Some(strong) = self.strong.as_ref() {
                let out = strong.run(&piece, RATE).samples;
                return match self.strong_back.as_ref() {
                    Some(r) if !out.is_empty() => r.resample(&out, false),
                    _ => out,
                };
            }
            return piece;
        };
        let x = match self.to48.as_ref() {
            Some(r) => r.resample(&mono, false),
            None => mono,
        };
        let (mut x, hold) = match self.echo.as_mut() {
            Some(e) => (e.cancel(x), e.speaking()),
            None => (x, false),
        };
        // Raised first: the noise remover works on speech at a normal level.
        self.gain.apply(&mut x, 48000, hold);
        self.pending.extend(x);
        let frame = nnnoiseless::DenoiseState::FRAME_SIZE;
        let mut cleaned = Vec::with_capacity(self.pending.len());
        let mut inp = vec![0.0f32; frame];
        let mut out = vec![0.0f32; frame];
        while self.pending.len() >= frame {
            for (i, s) in self.pending.drain(..frame).enumerate() {
                inp[i] = s * 32767.0;
            }
            den.process_frame(&mut out, &inp);
            cleaned.extend(out.iter().map(|s| (s / 32767.0).clamp(-1.0, 1.0)));
        }
        let _ = self.rate;
        match self.from48.as_ref() {
            Some(r) if !cleaned.is_empty() => r.resample(&cleaned, false),
            _ => Vec::new(),
        }
    }
}

/// The echo canceller in the microphone's path: what the speakers played (FarEnd) goes in as the far end, frame by
/// frame before the microphone's frames, which come out with it taken away. AEC3 finds the delay between the two
/// itself (the speaker's and the microphone's own buffering, the room).
struct Echo {
    aec: jagnar_aec::Aec,
    far: FarEnd,
    /// From the speaker's rate to the canceller's (made again when the speaker changes).
    to_rate: Option<(i32, LinearResampler)>,
    render: Vec<f32>,
    capture: Vec<f32>,
    /// Samples since the speakers last played something louder than a whisper.
    quiet: usize,
}

impl Echo {
    fn new(far: FarEnd, rate: i32) -> Option<Echo> {
        let aec = jagnar_aec::Aec::new(rate);
        if aec.is_none() {
            eprintln!("echo canceller did not start at {rate} Hz");
        }
        Some(Echo {
            aec: aec?,
            far,
            to_rate: None,
            render: Vec::new(),
            capture: Vec::new(),
            quiet: usize::MAX / 2,
        })
    }

    fn cancel(&mut self, x: Vec<f32>) -> Vec<f32> {
        let rate = self.aec.rate();
        let n = self.aec.frame_len();
        let (far_rate, played) = self.far.take();
        if !played.is_empty() {
            if far_rate == rate {
                self.render.extend(played);
            } else {
                if self.to_rate.as_ref().map(|(r, _)| *r) != Some(far_rate) {
                    self.to_rate = LinearResampler::create(far_rate, rate).map(|r| (far_rate, r));
                }
                if let Some((_, r)) = self.to_rate.as_ref() {
                    self.render.extend(r.resample(&played, false));
                }
            }
        }
        self.capture.extend(x);
        let mut out = Vec::with_capacity(self.capture.len());
        let mut frame = vec![0.0f32; n];
        while self.capture.len() >= n {
            // What the speaker played up to now goes in before the microphone's next frame.
            let mut fed = false;
            while self.render.len() >= n {
                let far: Vec<f32> = self.render.drain(..n).collect();
                if far.iter().any(|s| s.abs() > 0.003) {
                    self.quiet = 0;
                }
                self.aec.render(&far);
                fed = true;
            }
            if !fed {
                self.quiet = self.quiet.saturating_add(n);
            }
            frame.copy_from_slice(&self.capture[..n]);
            self.capture.drain(..n);
            self.aec.capture(&mut frame);
            // What is left after the canceller, before the gain: the voice check's "echo left".
            meters().left.feed(&frame, rate);
            out.extend_from_slice(&frame);
        }
        out
    }

    /// Whether it is speaking, or was within the last second (the room still rings with it).
    fn speaking(&self) -> bool {
        self.quiet < self.aec.rate() as usize
    }
}

/// Raises a quiet microphone (some laptop microphone arrays give speech at a hundredth of the usual level) so the
/// loudest recent sound reaches about a third of full scale; never more than 60 times, never lowers a loud one.
/// It follows the loudest sound of the last few seconds, so a pause does not raise the room's hiss.
#[derive(Default)]
pub struct Gain {
    peak: f32,
    now: f32,
}

impl Gain {
    /// `hold`: it is speaking; the gain is not raised then, or it would bring what is left of its own voice after
    /// the echo canceller (and the room's hiss) back up.
    pub fn apply(&mut self, piece: &mut [f32], rate: i32, hold: bool) {
        if piece.is_empty() {
            return;
        }
        let loudest = piece.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        // Measured in tenths of a second, whatever size the pieces come in.
        let tenths = piece.len() as f32 / (rate as f32 * 0.1);
        // The recent peak falls slowly (about 3 seconds to halve) and rises at once.
        self.peak = (self.peak * 0.977f32.powf(tenths)).max(loudest);
        let want = if self.peak > 1e-6 {
            (0.33 / self.peak).clamp(1.0, 60.0)
        } else {
            1.0
        };
        if self.now == 0.0 {
            self.now = want;
        }
        // Changes gently, so speech is not pumped.
        // While it speaks the gain may fall (the user talking over it is loud) but never rise.
        let want = if hold { want.min(self.now) } else { want };
        self.now += (want - self.now) * (1.0 - 0.8f32.powf(tenths));
        // Down at once when this piece would clip: after a quiet while the gain is high, and the first loud words
        // (most often the wake word) were cut flat (2026-12-01: 1095 clipped samples in a 1.4 s "Hey Jagnar").
        if loudest * self.now > 0.9 {
            self.now = (0.9 / loudest).max(1.0);
        }
        if self.now > 1.0 {
            for s in piece.iter_mut() {
                *s = (*s * self.now).clamp(-1.0, 1.0);
            }
        }
    }
}

fn to_mono<T: Copy>(data: &[T], channels: usize, f: impl Fn(T) -> f32) -> Vec<f32> {
    if channels <= 1 {
        return data.iter().map(|&s| f(s)).collect();
    }
    data.chunks(channels)
        .map(|c| c.iter().map(|&s| f(s)).sum::<f32>() / channels as f32)
        .collect()
}

/// Speech being played. `stop` ends it at once; `done` turns true when every sample was played.
pub struct Playing {
    _held: Held,
    queue: Arc<Mutex<VecDeque<f32>>>,
    finished: Arc<AtomicBool>,
    rate: i32,
    channels: usize,
    resampler: Option<LinearResampler>,
    src_rate: i32,
}

impl Playing {
    pub fn start(wanted: &str, src_rate: i32) -> Result<Playing, String> {
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let finished = Arc::new(AtomicBool::new(false));
        let (q, fin, wanted) = (queue.clone(), finished.clone(), wanted.to_string());
        let (held, (rate, channels)) = on_own_thread(move || open_speaker(&wanted, q, fin))?;
        let resampler = if src_rate != rate {
            LinearResampler::create(src_rate, rate)
        } else {
            None
        };
        Ok(Playing {
            _held: held,
            queue,
            finished,
            rate,
            channels,
            resampler,
            src_rate,
        })
    }
}

/// Windows: the sound device's thread joins COM's free-threaded mode before cpal touches it. In cpal's own
/// single-threaded mode a Bluetooth headset's call output ("Headset (AWEI T80 Hands-Free)") would not open: "Failed
/// to get audio client: Cannot change thread mode after it is set" (owner 2026-12-21, the voice talked and nothing
/// was heard). cpal accepts a thread already set up either way.
fn free_threaded() {
    #[cfg(target_os = "windows")]
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
}

/// The speaker asked for, else the system's default when that one will not open (never silent for a device error).
fn open_speaker(
    wanted: &str,
    q: Arc<Mutex<VecDeque<f32>>>,
    fin: Arc<AtomicBool>,
) -> Result<(Stream, (i32, usize)), String> {
    free_threaded();
    match open_speaker_named(wanted, q.clone(), fin.clone()) {
        Err(e) if !wanted.is_empty() => open_speaker_named("", q, fin).map_err(|_| e),
        r => r,
    }
}

fn open_speaker_named(
    wanted: &str,
    q: Arc<Mutex<VecDeque<f32>>>,
    fin: Arc<AtomicBool>,
) -> Result<(Stream, (i32, usize)), String> {
    {
        let host = cpal::default_host();
        let device = if wanted.is_empty() {
            default_speaker(&host)
        } else {
            host.output_devices()
                .ok()
                .and_then(|ds| pick(ds, wanted))
                .or_else(|| default_speaker(&host))
        }
        .ok_or("no speaker found")?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("speaker: {e}"))?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let channels = config.channels as usize;
        let rate = config.sample_rate as i32;
        // What is handed to the speaker is also told to the echo canceller, at the moment it goes out.
        let far = far_end();
        let mut played: Vec<f32> = Vec::with_capacity(8192);
        let mut fill = move |frames: usize, put: &mut dyn FnMut(usize, f32)| {
            let mut q = q.lock().unwrap();
            played.clear();
            for i in 0..frames {
                let s = q.pop_front().unwrap_or(0.0);
                played.push(s);
                for c in 0..channels {
                    put(i * channels + c, s);
                }
            }
            if q.is_empty() {
                fin.store(true, Ordering::SeqCst);
            }
            drop(q);
            far.played(rate, &played);
        };
        let err = |e: cpal::Error| eprintln!("speaker error: {e}");
        let stream = match format {
            SampleFormat::F32 => device.build_output_stream(
                config,
                move |data: &mut [f32], _: &_| fill(data.len() / channels, &mut |i, s| data[i] = s),
                err,
                None,
            ),
            SampleFormat::I16 => device.build_output_stream(
                config,
                move |data: &mut [i16], _: &_| {
                    fill(data.len() / channels, &mut |i, s| {
                        data[i] = (s.clamp(-1.0, 1.0) * 32767.0) as i16
                    })
                },
                err,
                None,
            ),
            SampleFormat::I32 => device.build_output_stream(
                config,
                move |data: &mut [i32], _: &_| {
                    fill(data.len() / channels, &mut |i, s| {
                        data[i] = (s.clamp(-1.0, 1.0) as f64 * 2147483647.0) as i32
                    })
                },
                err,
                None,
            ),
            other => return Err(format!("speaker sample format {other} is not supported")),
        }
        .map_err(|e| format!("speaker: {e}"))?;
        stream.play().map_err(|e| format!("speaker: {e}"))?;
        Ok((stream, (rate, channels)))
    }
}

impl Playing {
    /// Add speech (at the voice's own rate) to the end of what is playing.
    pub fn push(&mut self, samples: &[f32]) {
        let _ = (self.rate, self.channels, self.src_rate);
        let piece = match self.resampler.as_ref() {
            Some(r) => r.resample(samples, false),
            None => samples.to_vec(),
        };
        let mut q = self.queue.lock().unwrap();
        q.extend(piece);
        self.finished.store(false, Ordering::SeqCst);
    }

    pub fn stop(&self) {
        self.queue.lock().unwrap().clear();
    }

    pub fn done(&self) -> bool {
        self.finished.load(Ordering::SeqCst) && self.queue.lock().unwrap().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headsets_call_output_is_used_while_its_microphone_is() {
        let inputs = vec![
            "Microphone Array (AMD Audio Device)".to_string(),
            "Headset (AWEI T80)".to_string(),
        ];
        let outputs = vec![
            "Speaker (Realtek(R) Audio)".to_string(),
            "Headphones (AWEI T80)".to_string(),
            "Headset (AWEI T80 Hands-Free)".to_string(),
            "G27FC (NVIDIA High Definition Audio)".to_string(),
        ];
        let din = "Microphone Array (AMD Audio Device)";
        assert_eq!(
            following_speaker(&inputs, &outputs, din, "Headphones (AWEI T80)"),
            "Headset (AWEI T80 Hands-Free)"
        );
        // The laptop's own speaker: its microphone is the default, the speaker stays the default.
        assert_eq!(
            following_speaker(&inputs, &outputs, din, "Speaker (Realtek(R) Audio)"),
            ""
        );
        // Already on the call output: stays as it is.
        assert_eq!(
            following_speaker(&inputs, &outputs, din, "Headset (AWEI T80 Hands-Free)"),
            ""
        );
    }

    #[test]
    fn mic_glitches_do_not_break_it() {
        assert!(!breaks_mic(cpal::ErrorKind::Xrun));
        assert!(breaks_mic(cpal::ErrorKind::DeviceNotAvailable));
        assert!(breaks_mic(cpal::ErrorKind::StreamInvalidated));
    }

    #[test]
    fn mic_health_counts_silence_as_alive() {
        let h = MicHealth::new();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(h.quiet_for() >= std::time::Duration::from_millis(30));
        // A headset's digital silence is a working microphone.
        h.heard(&[0.0; 160]);
        assert!(h.quiet_for() < std::time::Duration::from_millis(20));
        assert!(!h.failed());
        h.fail();
        assert!(h.failed());
    }

    /// The laptop's routes (Zorin 18.1, PipeWire, 2026-12-05): `arecord -L` / `aplay -L` with cpal's descriptions.
    fn laptop(out: bool) -> Vec<(String, String)> {
        let card = "HDA Intel PCH, ALC257 Analog";
        let mut v = vec![
            (
                "null",
                "Discard all samples (playback) or generate zero samples (capture)",
            ),
            ("pipewire", "PipeWire Sound Server"),
            (
                "default",
                "Default ALSA Output (currently PipeWire Media Server)",
            ),
            ("hw:CARD=PCH,DEV=0", card),
            ("plughw:CARD=PCH,DEV=0", card),
            ("sysdefault:CARD=PCH", card),
            ("front:CARD=PCH,DEV=0", card),
        ];
        if out {
            v.extend([
                ("surround51:CARD=PCH,DEV=0", card),
                ("hdmi:CARD=PCH,DEV=0", "HDA Intel PCH, HDMI 0"),
                ("hdmi:CARD=PCH,DEV=1", "HDA Intel PCH, HDMI 1"),
                ("hw:CARD=PCH,DEV=3", "HDA Intel PCH, HDMI 0"),
                ("dmix:CARD=PCH,DEV=0", card),
            ]);
        } else {
            v.push(("dsnoop:CARD=PCH,DEV=0", card));
        }
        v.into_iter()
            .map(|(i, n)| (i.to_string(), n.to_string()))
            .collect()
    }

    #[test]
    fn linux_lists_each_real_device_once_through_its_own_route() {
        let ins = keep_listed(true, laptop(false));
        assert_eq!(
            ins,
            vec![
                ("pipewire".to_string(), "PipeWire Sound Server".to_string()),
                (
                    "sysdefault:CARD=PCH".to_string(),
                    "HDA Intel PCH, ALC257 Analog".to_string()
                ),
            ]
        );
        let outs: Vec<String> = keep_listed(true, laptop(true))
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        assert_eq!(
            outs,
            [
                "PipeWire Sound Server",
                "HDA Intel PCH, ALC257 Analog",
                "HDA Intel PCH, HDMI 0",
                "HDA Intel PCH, HDMI 1"
            ]
        );
    }

    fn peak(x: &mut [f32], to: f32) {
        let max = x.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        for s in x.iter_mut() {
            *s *= to / max;
        }
    }

    /// The microphone's whole cleaning, fed as a sound card would: 10 ms of what the speaker plays, then 10 ms of
    /// what the microphone heard, both at 48 kHz. Out: 16 kHz, as the listener gets it.
    fn through_clean(noise: &Noise, echo: bool, far: &[f32], mic: &[f32]) -> Vec<f32> {
        let rate = 48000;
        let fe = FarEnd::default();
        let mut clean = Clean::new(rate, noise, echo.then(|| fe.clone())).unwrap();
        let n = rate as usize / 100;
        let mut out = Vec::new();
        for (f, m) in far.chunks(n).zip(mic.chunks(n)) {
            fe.played(rate, f);
            out.extend(clean.take(m.to_vec()));
        }
        out
    }

    #[test]
    fn its_own_voice_from_the_speaker_is_taken_out_of_the_microphone() {
        // As in use: the user speaks first (2 s, the wake word and a question), then it answers for 10 s.
        let mut far = jagnar_aec::test_voice(1, 48000, 12.0, 3.5);
        peak(&mut far, 0.5);
        for s in far[..48000 * 2].iter_mut() {
            *s = 0.0;
        }
        let mut user = jagnar_aec::test_voice(5, 48000, 12.0, 2.7);
        peak(&mut user, 0.3);
        for s in user[48000 * 2..].iter_mut() {
            *s = 0.0;
        }
        let mic: Vec<f32> = jagnar_aec::test_room(&far, 48000, 60, 0.7)
            .iter()
            .zip(&user)
            .map(|(e, u)| e + u)
            .collect();
        for noise in [Noise::Off, Noise::Light] {
            let heard = through_clean(&noise, false, &far, &mic);
            let cleaned = through_clean(&noise, true, &far, &mic);
            // After it has settled (3 s into the answer); the gain must not raise what is left of the echo again.
            let from = RATE as usize * 5;
            let less =
                jagnar_aec::energy_db(&heard[from..]) - jagnar_aec::energy_db(&cleaned[from..]);
            // The user's own words before it answers are left as they were.
            let user_part = RATE as usize * 2;
            let user_change = jagnar_aec::energy_db(&cleaned[..user_part])
                - jagnar_aec::energy_db(&heard[..user_part]);
            eprintln!(
                "{noise:?}: its own voice {less:.1} dB less; the user before it {user_change:.1} dB"
            );
            assert!(
                less >= 20.0,
                "{noise:?}: its own voice only {less:.1} dB less"
            );
            assert!(
                user_change.abs() < 2.0,
                "{noise:?}: the user's own words changed {user_change:.1} dB"
            );
        }
    }

    #[test]
    fn the_user_talking_over_its_voice_stays_heard() {
        let mut far = jagnar_aec::test_voice(1, 48000, 12.0, 3.5);
        peak(&mut far, 0.5);
        let echo = jagnar_aec::test_room(&far, 48000, 60, 0.7);
        let mut user = jagnar_aec::test_voice(5, 48000, 12.0, 2.7);
        peak(&mut user, 0.4);
        for s in user[..48000 * 6].iter_mut() {
            *s = 0.0;
        }
        let mic: Vec<f32> = echo.iter().zip(&user).map(|(e, u)| e + u).collect();
        let silence = vec![0.0f32; far.len()];
        let alone = through_clean(&Noise::Off, true, &silence, &user);
        let over = through_clean(&Noise::Off, true, &far, &mic);
        let from = RATE as usize * 6;
        let kept = jagnar_aec::energy_db(&over[from..]) - jagnar_aec::energy_db(&alone[from..]);
        eprintln!("the user over its voice: {kept:.1} dB against the user alone");
        assert!(kept > -8.0, "the user lost {kept:.1} dB under its voice");
    }

    #[test]
    fn the_meter_gives_peak_loudness_clipping_and_silence() {
        let m = Meter::default();
        let rate = 48000;
        // 1 s of a sine peaking at half scale (-6 dBFS; loudness -9 dBFS), fed in odd-sized pieces.
        let sine: Vec<f32> = (0..rate)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin())
            .collect();
        for c in sine.chunks(333) {
            m.feed(c, rate);
        }
        let lv = m.take();
        assert!((lv.peak_db() + 6.0).abs() < 0.1, "peak {}", lv.peak_db());
        assert!(
            (lv.percentile_db(0.5) + 9.0).abs() < 0.3,
            "loudness {}",
            lv.percentile_db(0.5)
        );
        assert_eq!(lv.blocks_db.len(), 100);
        assert_eq!(lv.clipped, 0);
        // Taken: it starts again.
        assert_eq!(m.take().samples, 0);
        // The same sine made four times louder is cut off at full scale.
        let loud: Vec<f32> = sine.iter().map(|s| (s * 4.0).clamp(-1.0, 1.0)).collect();
        m.feed(&loud, rate);
        let lv = m.take();
        assert!(lv.clipped_share() > 0.5, "clipped {}", lv.clipped_share());
        // A gated driver: digital near-silence between words.
        m.feed(&vec![1e-6; rate as usize / 2], rate);
        m.feed(&sine[..rate as usize / 2], rate);
        let lv = m.take();
        assert!(
            (lv.silent_share() - 0.5).abs() < 0.02,
            "silent {}",
            lv.silent_share()
        );
    }

    /// Owner 2026-12-21: on Windows a Bluetooth headset gets the sound but the laptop's microphone stays the default,
    /// so the voice heard the user from across the room. With no microphone chosen, the headset's own one is used.
    #[test]
    fn a_headset_the_sound_goes_to_is_heard_through_its_own_microphone() {
        let windows = vec![
            "Microphone Array (AMD Audio Device)".to_string(),
            "Headset (AWEI T80 Hands-Free)".to_string(),
        ];
        assert_eq!(
            following_mic(
                &windows,
                "Microphone Array (AMD Audio Device)",
                "Headphones (AWEI T80)"
            ),
            "Headset (AWEI T80 Hands-Free)"
        );
        // The laptop's own speakers: the system's default microphone stays.
        assert_eq!(
            following_mic(
                &windows,
                "Microphone Array (AMD Audio Device)",
                "Speaker (Realtek(R) Audio)"
            ),
            "Microphone Array (AMD Audio Device)"
        );
        // A USB headset Windows calls "Speakers (…Headset)" is still a headset.
        let usb = vec!["Microphone (Logitech USB Headset)".to_string()];
        assert_eq!(
            following_mic(
                &usb,
                "Microphone Array (AMD Audio Device)",
                "Speakers (Logitech USB Headset)"
            ),
            "Microphone (Logitech USB Headset)"
        );
        // The Mac: both sides carry the headset's own name.
        let mac = vec!["MacBook Air Microphone".to_string(), "AWEI T80".to_string()];
        assert_eq!(
            following_mic(&mac, "MacBook Air Microphone", "AWEI T80"),
            "AWEI T80"
        );
        assert_eq!(
            following_mic(&mac, "MacBook Air Microphone", "MacBook Air Speakers"),
            "MacBook Air Microphone"
        );
        // Headphones with no microphone: the default stays.
        assert_eq!(
            following_mic(
                &windows,
                "Microphone Array (AMD Audio Device)",
                "Headphones (V8S)"
            ),
            "Microphone Array (AMD Audio Device)"
        );
        // The headset is the default already: nothing to change.
        assert_eq!(
            following_mic(
                &windows,
                "Headset (AWEI T80 Hands-Free)",
                "Headphones (AWEI T80)"
            ),
            "Headset (AWEI T80 Hands-Free)"
        );
    }

    #[test]
    fn other_systems_list_every_device_as_given() {
        let all = vec![
            ("a".to_string(), "Mic".to_string()),
            ("b".to_string(), "Headset".to_string()),
        ];
        assert_eq!(keep_listed(false, all.clone()), all);
    }
}
