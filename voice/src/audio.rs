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
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "unknown".into())
}

/// The system's default microphone and speaker now (a Bluetooth headset connecting changes them).
pub fn default_names() -> (String, String) {
    let host = cpal::default_host();
    (
        host.default_input_device().map(|d| name_of(&d)).unwrap_or_default(),
        host.default_output_device().map(|d| name_of(&d)).unwrap_or_default(),
    )
}

pub fn input_names() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices().map(|ds| listed(ds).into_iter().map(|(_, n)| n).collect()).unwrap_or_default()
}

pub fn output_names() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices().map(|ds| listed(ds).into_iter().map(|(_, n)| n).collect()).unwrap_or_default()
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
    let keep = keep_listed(cfg!(target_os = "linux"), all.iter().map(|(_, i, n)| (i.clone(), n.clone())).collect());
    keep.into_iter()
        .filter_map(|(id, name)| {
            all.iter().find(|(_, i, n)| *i == id && *n == name).map(|(d, _, _)| (d.clone(), name))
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
        .filter(|(id, _)| matches!(id.split(':').next().unwrap_or(""), "pipewire" | "pulse" | "sysdefault" | "hdmi"))
        .filter(|(_, name)| seen.insert(name.clone()))
        .collect()
}

fn pick(devices: impl Iterator<Item = cpal::Device>, wanted: &str) -> Option<cpal::Device> {
    listed(devices).into_iter().find(|(_, n)| n == wanted).map(|(d, _)| d)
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
    Ok((Held { stop: Some(stop_tx) }, r))
}

/// A running microphone. Dropping it stops it.
pub struct Mic {
    _held: Held,
    pub name: String,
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

pub fn start_mic(wanted: &str, noise: Noise, out: Sender<Vec<f32>>) -> Result<Mic, String> {
    let wanted = wanted.to_string();
    let (held, name) = on_own_thread(move || open_mic(&wanted, noise, out))?;
    Ok(Mic { _held: held, name })
}

fn open_mic(wanted: &str, noise: Noise, out: Sender<Vec<f32>>) -> Result<(Stream, String), String> {
    let host = cpal::default_host();
    let device = if wanted.is_empty() {
        host.default_input_device()
    } else {
        host.input_devices().ok().and_then(|ds| pick(ds, wanted)).or_else(|| host.default_input_device())
    }
    .ok_or("no microphone found")?;
    let name = name_of(&device);
    let supported = device.default_input_config().map_err(|e| format!("microphone: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels as usize;
    let rate = config.sample_rate as i32;
    let clean = Arc::new(Mutex::new(Clean::new(rate, &noise)?));
    let push = move |mono: Vec<f32>| {
        let piece = clean.lock().unwrap().take(mono);
        if !piece.is_empty() {
            let _ = out.send(piece);
        }
    };
    let err = |e: cpal::Error| eprintln!("microphone error: {e}");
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
            move |data: &[u16], _: &_| push(to_mono(data, channels, |s| (s as f32 - 32768.0) / 32768.0)),
            err,
            None,
        ),
        other => return Err(format!("microphone sample format {other} is not supported")),
    }
    .map_err(|e| format!("microphone: {e}"))?;
    stream.play().map_err(|e| format!("microphone: {e}"))?;
    Ok((stream, name))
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
}

impl Clean {
    pub fn new(rate: i32, noise: &Noise) -> Result<Clean, String> {
        let den = matches!(noise, Noise::Light).then(nnnoiseless::DenoiseState::new);
        let strong = match noise {
            Noise::Strong(model) => Some(
                sherpa_onnx::OnlineSpeechDenoiser::create(&sherpa_onnx::OnlineSpeechDenoiserConfig {
                    model: sherpa_onnx::OfflineSpeechDenoiserModelConfig {
                        dpdfnet: sherpa_onnx::OfflineSpeechDenoiserDpdfNetModelConfig {
                            model: Some(model.clone()),
                            attenuation_limit_db: 0.0,
                        },
                        num_threads: 1,
                        ..Default::default()
                    },
                })
                .ok_or("the strong noise cleaner (DPDFNet) did not load")?,
            ),
            _ => None,
        };
        let strong_back = strong
            .as_ref()
            .filter(|d| d.sample_rate() != RATE)
            .and_then(|d| LinearResampler::create(d.sample_rate(), RATE));
        Ok(Clean {
            rate,
            to48: (den.is_some() && rate != 48000).then(|| LinearResampler::create(rate, 48000)).flatten(),
            from48: den.is_some().then(|| LinearResampler::create(48000, RATE)).flatten(),
            direct: (den.is_none() && rate != RATE).then(|| LinearResampler::create(rate, RATE)).flatten(),
            denoise: den,
            pending: Vec::new(),
            gain: Gain::default(),
            strong,
            strong_back,
        })
    }

    /// Sound at the microphone's rate in, cleaned 16 kHz out.
    pub fn take(&mut self, mono: Vec<f32>) -> Vec<f32> {
        let Some(den) = self.denoise.as_mut() else {
            let mut piece = match self.direct.as_ref() {
                Some(r) => r.resample(&mono, false),
                None => mono,
            };
            self.gain.apply(&mut piece, RATE);
            if let Some(strong) = self.strong.as_ref() {
                let out = strong.run(&piece, RATE).samples;
                return match self.strong_back.as_ref() {
                    Some(r) if !out.is_empty() => r.resample(&out, false),
                    _ => out,
                };
            }
            return piece;
        };
        let mut x = match self.to48.as_ref() {
            Some(r) => r.resample(&mono, false),
            None => mono,
        };
        // Raised first: the noise remover works on speech at a normal level.
        self.gain.apply(&mut x, 48000);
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

/// Raises a quiet microphone (some laptop microphone arrays give speech at a hundredth of the usual level) so the
/// loudest recent sound reaches about a third of full scale; never more than 60 times, never lowers a loud one.
/// It follows the loudest sound of the last few seconds, so a pause does not raise the room's hiss.
#[derive(Default)]
pub struct Gain {
    peak: f32,
    now: f32,
}

impl Gain {
    pub fn apply(&mut self, piece: &mut [f32], rate: i32) {
        if piece.is_empty() {
            return;
        }
        let loudest = piece.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        // Measured in tenths of a second, whatever size the pieces come in.
        let tenths = piece.len() as f32 / (rate as f32 * 0.1);
        // The recent peak falls slowly (about 3 seconds to halve) and rises at once.
        self.peak = (self.peak * 0.977f32.powf(tenths)).max(loudest);
        let want = if self.peak > 1e-6 { (0.33 / self.peak).clamp(1.0, 60.0) } else { 1.0 };
        if self.now == 0.0 {
            self.now = want;
        }
        // Changes gently, so speech is not pumped.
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
    data.chunks(channels).map(|c| c.iter().map(|&s| f(s)).sum::<f32>() / channels as f32).collect()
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
        let resampler = if src_rate != rate { LinearResampler::create(src_rate, rate) } else { None };
        Ok(Playing { _held: held, queue, finished, rate, channels, resampler, src_rate })
    }
}

fn open_speaker(
    wanted: &str,
    q: Arc<Mutex<VecDeque<f32>>>,
    fin: Arc<AtomicBool>,
) -> Result<(Stream, (i32, usize)), String> {
    {
        let host = cpal::default_host();
        let device = if wanted.is_empty() {
            host.default_output_device()
        } else {
            host.output_devices().ok().and_then(|ds| pick(ds, wanted)).or_else(|| host.default_output_device())
        }
        .ok_or("no speaker found")?;
        let supported = device.default_output_config().map_err(|e| format!("speaker: {e}"))?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let channels = config.channels as usize;
        let rate = config.sample_rate as i32;
        let fill = move |frames: usize, put: &mut dyn FnMut(usize, f32)| {
            let mut q = q.lock().unwrap();
            for i in 0..frames {
                let s = q.pop_front().unwrap_or(0.0);
                for c in 0..channels {
                    put(i * channels + c, s);
                }
            }
            if q.is_empty() {
                fin.store(true, Ordering::SeqCst);
            }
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
                    fill(data.len() / channels, &mut |i, s| data[i] = (s.clamp(-1.0, 1.0) * 32767.0) as i16)
                },
                err,
                None,
            ),
            SampleFormat::I32 => device.build_output_stream(
                config,
                move |data: &mut [i32], _: &_| {
                    fill(data.len() / channels, &mut |i, s| data[i] = (s.clamp(-1.0, 1.0) as f64 * 2147483647.0) as i32)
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

    /// The laptop's routes (Zorin 18.1, PipeWire, 2026-12-05): `arecord -L` / `aplay -L` with cpal's descriptions.
    fn laptop(out: bool) -> Vec<(String, String)> {
        let card = "HDA Intel PCH, ALC257 Analog";
        let mut v = vec![
            ("null", "Discard all samples (playback) or generate zero samples (capture)"),
            ("pipewire", "PipeWire Sound Server"),
            ("default", "Default ALSA Output (currently PipeWire Media Server)"),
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
        v.into_iter().map(|(i, n)| (i.to_string(), n.to_string())).collect()
    }

    #[test]
    fn linux_lists_each_real_device_once_through_its_own_route() {
        let ins = keep_listed(true, laptop(false));
        assert_eq!(
            ins,
            vec![
                ("pipewire".to_string(), "PipeWire Sound Server".to_string()),
                ("sysdefault:CARD=PCH".to_string(), "HDA Intel PCH, ALC257 Analog".to_string()),
            ]
        );
        let outs: Vec<String> = keep_listed(true, laptop(true)).into_iter().map(|(_, n)| n).collect();
        assert_eq!(
            outs,
            ["PipeWire Sound Server", "HDA Intel PCH, ALC257 Analog", "HDA Intel PCH, HDMI 0", "HDA Intel PCH, HDMI 1"]
        );
    }

    #[test]
    fn other_systems_list_every_device_as_given() {
        let all = vec![("a".to_string(), "Mic".to_string()), ("b".to_string(), "Headset".to_string())];
        assert_eq!(keep_listed(false, all.clone()), all);
    }
}
