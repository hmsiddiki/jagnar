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

pub fn input_names() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices().map(|ds| ds.map(|d| name_of(&d)).collect()).unwrap_or_default()
}

pub fn output_names() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices().map(|ds| ds.map(|d| name_of(&d)).collect()).unwrap_or_default()
}

fn pick(devices: impl Iterator<Item = cpal::Device>, wanted: &str) -> Option<cpal::Device> {
    devices.into_iter().find(|d| name_of(d) == wanted)
}

/// A running microphone. Dropping it stops it.
pub struct Mic {
    _stream: Stream,
    pub name: String,
}

/// Start the microphone (the named one, or the system's default) and send 16 kHz mono pieces to `out`.
pub fn start_mic(wanted: &str, out: Sender<Vec<f32>>) -> Result<Mic, String> {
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
    let resampler = if rate != RATE { LinearResampler::create(rate, RATE) } else { None };
    let resampler = Arc::new(Mutex::new(resampler));
    let gain = Arc::new(Mutex::new(Gain::default()));
    let push = move |mono: Vec<f32>| {
        let r = resampler.lock().unwrap();
        let mut piece = match r.as_ref() {
            Some(r) => r.resample(&mono, false),
            None => mono,
        };
        gain.lock().unwrap().apply(&mut piece);
        let _ = out.send(piece);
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
    Ok(Mic { _stream: stream, name })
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
    pub fn apply(&mut self, piece: &mut [f32]) {
        let loudest = piece.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        // The recent peak falls slowly (about 3 seconds to halve at 16 kHz in 100 ms pieces) and rises at once.
        self.peak = (self.peak * 0.977).max(loudest);
        let want = if self.peak > 1e-6 { (0.33 / self.peak).clamp(1.0, 60.0) } else { 1.0 };
        if self.now == 0.0 {
            self.now = want;
        }
        // Changes gently, so speech is not pumped.
        self.now += (want - self.now) * 0.2;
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
    _stream: Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    finished: Arc<AtomicBool>,
    rate: i32,
    channels: usize,
    resampler: Option<LinearResampler>,
    src_rate: i32,
}

impl Playing {
    pub fn start(wanted: &str, src_rate: i32) -> Result<Playing, String> {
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
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let finished = Arc::new(AtomicBool::new(false));
        let q = queue.clone();
        let fin = finished.clone();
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
        let resampler = if src_rate != rate { LinearResampler::create(src_rate, rate) } else { None };
        Ok(Playing { _stream: stream, queue, finished, rate, channels, resampler, src_rate })
    }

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
