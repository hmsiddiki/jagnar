//! R1 (docs/PLAN-MOOD.md): which local model hears the user's mood, how well, how fast, and the memory it holds.
//!   cargo run --release --example mood -- sv <SenseVoice dir> <test dir> [per]
//!   cargo run --release --example mood -- e8 <emotion model dir> <test dir> [per]
//! The test dir holds one folder per true mood, named <speaker>_<Mood> (EmoV-DB: Amused, Angry, Neutral, Sleepy);
//! `per` sound files of each folder are heard (default 30). Prints what was heard for each true mood, the time per
//! file, then holds 5 s so the process's memory can be read from outside.

use ort::session::Session;
use ort::value::Tensor;
use sherpa_onnx::{
    LinearResampler, OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

const RATE: i32 = 16000;

trait Ear {
    fn hear(&mut self, samples: &[f32]) -> String;
}

struct Sv(OfflineRecognizer);

impl Ear for Sv {
    fn hear(&mut self, samples: &[f32]) -> String {
        let s = self.0.create_stream();
        s.accept_waveform(RATE, samples);
        self.0.decode(&s);
        s.get_result()
            .map(|r| {
                r.emotion
                    .trim_matches(|c| c == '<' || c == '>' || c == '|')
                    .to_string()
            })
            .unwrap_or_default()
    }
}

/// A wav2vec2 classifier (input_values -> logits); the sound normalised to zero mean, unit variance first.
struct E8 {
    session: Session,
    labels: Vec<String>,
}

impl Ear for E8 {
    fn hear(&mut self, samples: &[f32]) -> String {
        let n = samples.len() as f32;
        let mean = samples.iter().sum::<f32>() / n;
        let var = samples.iter().map(|s| (s - mean) * (s - mean)).sum::<f32>() / n;
        let sd = (var + 1e-7).sqrt();
        let x: Vec<f32> = samples.iter().map(|s| (s - mean) / sd).collect();
        let t = Tensor::from_array(([1usize, x.len()], x)).unwrap();
        let out = self.session.run(ort::inputs!["input_values" => t]).unwrap();
        let (_, data) = out[0].try_extract_tensor::<f32>().unwrap();
        let best = data
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.labels[best].clone()
    }
}

fn load_e8(dir: &Path) -> E8 {
    let cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
    let map = cfg["id2label"].as_object().unwrap();
    let mut labels = vec![String::new(); map.len()];
    for (k, v) in map {
        labels[k.parse::<usize>().unwrap()] = v.as_str().unwrap().to_string();
    }
    let env = ort::environment::init().with_name("mood").build().unwrap();
    let session = Session::builder(&env)
        .and_then(|b| b.with_intra_threads(2).map_err(Into::into))
        .and_then(|mut b| b.commit_from_file(dir.join("model_int8.onnx")))
        .unwrap();
    E8 { session, labels }
}

fn load_sv(dir: &Path) -> Sv {
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
        model: Some(dir.join("model.int8.onnx").to_string_lossy().into()),
        language: Some("en".into()),
        use_itn: false,
    };
    config.model_config.tokens = Some(dir.join("tokens.txt").to_string_lossy().into());
    config.model_config.num_threads = 2;
    Sv(OfflineRecognizer::create(&config).expect("load SenseVoice"))
}

/// A wav file as mono samples and its rate: 8/16/24/32-bit integer or 32/64-bit float (EmoV-DB has 64-bit float,
/// which the library's reader refuses).
fn read_wav(path: &Path) -> Option<(Vec<f32>, i32)> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut fmt, mut ch, mut rate, mut bits) = (0u16, 0u16, 0u32, 0u16);
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let size = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &b[i + 8..(i + 8 + size).min(b.len())];
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            ch = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
            if fmt == 0xFFFE && body.len() >= 26 {
                fmt = u16::from_le_bytes([body[24], body[25]]);
            }
        } else if id == b"data" {
            let step = (bits / 8) as usize;
            if step == 0 || ch == 0 {
                return None;
            }
            let frames = body.len() / step / ch as usize;
            let get = |k: usize| -> f32 {
                let s = &body[k * step..k * step + step];
                match (fmt, bits) {
                    (3, 32) => f32::from_le_bytes(s.try_into().unwrap()),
                    (3, 64) => f64::from_le_bytes(s.try_into().unwrap()) as f32,
                    (1, 8) => (s[0] as f32 - 128.0) / 128.0,
                    (1, 16) => i16::from_le_bytes(s.try_into().unwrap()) as f32 / 32768.0,
                    (1, 24) => {
                        ((i32::from_le_bytes([0, s[0], s[1], s[2]])) >> 8) as f32 / 8_388_608.0
                    }
                    (1, 32) => i32::from_le_bytes(s.try_into().unwrap()) as f32 / 2_147_483_648.0,
                    _ => 0.0,
                }
            };
            let out = (0..frames)
                .map(|f| {
                    (0..ch as usize)
                        .map(|c| get(f * ch as usize + c))
                        .sum::<f32>()
                        / ch as f32
                })
                .collect();
            return Some((out, rate as i32));
        }
        i += 8 + size + (size & 1);
    }
    None
}

fn wavs(dir: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav")) {
                v.push(p);
            }
        }
    }
    v.sort();
    v
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (kind, model, test) = (&a[1], Path::new(&a[2]), Path::new(&a[3]));
    let per: usize = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(30);
    let t = Instant::now();
    let mut ear: Box<dyn Ear> = if kind == "sv" {
        Box::new(load_sv(model))
    } else {
        Box::new(load_e8(model))
    };
    println!("model {kind}: loaded in {} ms", t.elapsed().as_millis());
    let mut table: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let (mut ms_all, mut secs_all, mut n_all) = (0u128, 0f32, 0u32);
    let mut folders: Vec<PathBuf> = std::fs::read_dir(test)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    folders.sort();
    for f in folders {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let mood = name.rsplit('_').next().unwrap_or(&name).to_string();
        for w in wavs(&f).into_iter().take(per) {
            let Some((raw, rate)) = read_wav(&w) else {
                eprintln!("skipped (unreadable): {}", w.display());
                continue;
            };
            let samples = match LinearResampler::create(rate, RATE) {
                Some(r) if rate != RATE => r.resample(&raw, true),
                _ => raw,
            };
            let t = Instant::now();
            let heard = ear.hear(&samples);
            ms_all += t.elapsed().as_millis();
            secs_all += samples.len() as f32 / RATE as f32;
            n_all += 1;
            *table
                .entry(mood.clone())
                .or_default()
                .entry(heard)
                .or_default() += 1;
        }
    }
    for (mood, heard) in &table {
        let total: u32 = heard.values().sum();
        let mut v: Vec<_> = heard.iter().collect();
        v.sort_by(|x, y| y.1.cmp(x.1));
        let line: Vec<String> = v.iter().map(|(k, c)| format!("{k} {c}")).collect();
        println!("{mood:8} ({total}): {}", line.join(", "));
    }
    println!(
        "{n_all} files, {:.1} s of speech, {} ms in all: {:.0} ms per second of speech",
        secs_all,
        ms_all,
        ms_all as f32 / secs_all.max(0.001)
    );
    std::thread::sleep(std::time::Duration::from_secs(5));
}
