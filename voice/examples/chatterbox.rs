//! R2 (docs/PLAN-MOOD.md M3): how fast Chatterbox (onnx-community/chatterbox-ONNX, 4-bit language model) speaks a
//! sentence on this computer's processor, how much memory it holds, and how its feeling setting ("exaggeration")
//! sounds.
//!   cargo run --release --example chatterbox -- <model dir> <out dir> [threads] [voice.wav]
//! The model dir holds tokenizer.json, default_voice.wav and onnx/. Each test sentence is said at each feeling level
//! into <out dir>/<n>-<level>.wav; prints the time per part and per sentence against the sound's length, then the
//! process's peak memory.

use ort::session::Session;
use ort::value::{DynValue, Tensor};
use std::path::Path;
use std::time::Instant;
use tokenizers::Tokenizer;

const RATE: u32 = 24000;
const START_SPEECH: i64 = 6561;
const STOP_SPEECH: i64 = 6562;
const LAYERS: usize = 30;
const KV_HEADS: usize = 16;
const HEAD_DIM: usize = 64;
const MAX_TOKENS: usize = 1000;
const PENALTY: f32 = 1.2;

/// One sentence for each tone the voice uses (voice/src/mood.rs).
const SENTENCES: [(&str, &str); 5] = [
    (
        "cheerful",
        "Oh, that is wonderful news! You did it, and I am so happy for you.",
    ),
    (
        "warm",
        "Good morning. It is nice to hear from you again, how did you sleep?",
    ),
    (
        "calm",
        "It's okay. Take a breath, we will fix the build one step at a time.",
    ),
    (
        "serious",
        "Your server is down and customers cannot order. We need to look at it now.",
    ),
    (
        "gentle",
        "I'm sorry you had such a hard day. I'm here, and we can take it slowly.",
    ),
];
const LEVELS: [f32; 3] = [0.3, 0.6, 1.0];

fn session(env: &ort::environment::Environment, path: &Path, threads: usize) -> Session {
    let s = Session::builder(env)
        .and_then(|b| b.with_intra_threads(threads).map_err(Into::into))
        .and_then(|mut b| b.commit_from_file(path))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if std::env::var_os("SHOW_IO").is_some() {
        for i in s.inputs() {
            eprintln!("  in  {} {:?}", i.name(), i.dtype());
        }
        for o in s.outputs().iter().take(3) {
            eprintln!("  out {} {:?}", o.name(), o.dtype());
        }
    }
    s
}

fn f32s(v: &DynValue) -> (Vec<usize>, Vec<f32>) {
    let (shape, data) = v.try_extract_tensor::<f32>().unwrap();
    (shape.iter().map(|&d| d as usize).collect(), data.to_vec())
}

struct Model {
    tok: Tokenizer,
    encoder: Session,
    embed: Session,
    lm: Session,
    decoder: Session,
}

struct Voice {
    cond: (Vec<usize>, Vec<f32>),
    prompt_tokens: Vec<i64>,
    x_vector: DynValue,
    feat: DynValue,
}

#[derive(Default)]
struct Took {
    embed: f64,
    lm: f64,
    decode: f64,
    tokens: usize,
}

impl Model {
    fn voice(&mut self, samples: Vec<f32>) -> Voice {
        let n = samples.len();
        let t = Tensor::from_array(([1usize, n], samples)).unwrap();
        let mut out = self.encoder.run(ort::inputs!["audio_values" => t]).unwrap();
        let names: Vec<String> = out.keys().map(str::to_string).collect();
        let cond = f32s(&out[names[0].as_str()]);
        let (_, p) = out[names[1].as_str()].try_extract_tensor::<i64>().unwrap();
        let prompt_tokens = p.to_vec();
        let x_vector = out.remove(names[2].as_str()).unwrap();
        let feat = out.remove(names[3].as_str()).unwrap();
        Voice {
            cond,
            prompt_tokens,
            x_vector,
            feat,
        }
    }

    fn embed(&mut self, ids: Vec<i64>, positions: Vec<i64>, level: f32) -> (Vec<usize>, Vec<f32>) {
        let n = ids.len();
        let out = self
            .embed
            .run(ort::inputs![
                "input_ids" => Tensor::from_array(([1usize, n], ids)).unwrap(),
                "position_ids" => Tensor::from_array(([1usize, n], positions)).unwrap(),
                "exaggeration" => Tensor::from_array(([1usize], vec![level])).unwrap(),
            ])
            .unwrap();
        f32s(&out[0])
    }

    /// The sentence as sound (24 kHz) and the time each part took.
    fn say(&mut self, voice: &Voice, text: &str, level: f32) -> (Vec<f32>, Took) {
        let mut took = Took::default();
        let ids: Vec<i64> = self
            .tok
            .encode(text, true)
            .unwrap()
            .get_ids()
            .iter()
            .map(|&i| i as i64)
            .collect();
        let positions: Vec<i64> = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| if id >= START_SPEECH { 0 } else { i as i64 - 1 })
            .collect();
        let t0 = Instant::now();
        let (eshape, emb) = self.embed(ids, positions, level);
        took.embed += t0.elapsed().as_secs_f64();
        // The voice's conditioning first, then the text.
        let dim = eshape[2];
        let mut first = voice.cond.1.clone();
        first.extend(emb);
        let first_seq = voice.cond.0[1] + eshape[1];
        let mut embeds = Tensor::from_array(([1usize, first_seq, dim], first))
            .unwrap()
            .into_dyn();
        let mut past: Vec<DynValue> = (0..LAYERS * 2)
            .map(|_| {
                Tensor::from_array(([1usize, KV_HEADS, 0, HEAD_DIM], Vec::<f32>::new()))
                    .unwrap()
                    .into_dyn()
            })
            .collect();
        let mut made: Vec<i64> = vec![START_SPEECH];
        for (seq, step) in (first_seq..).zip(0..MAX_TOKENS) {
            let t = Instant::now();
            let mut inputs: Vec<(String, ort::session::SessionInputValue)> = vec![
                ("inputs_embeds".into(), (&embeds).into()),
                (
                    "attention_mask".into(),
                    Tensor::from_array(([1usize, seq], vec![1i64; seq]))
                        .unwrap()
                        .into(),
                ),
            ];
            for (k, v) in past.iter().enumerate() {
                let kv = if k % 2 == 0 { "key" } else { "value" };
                inputs.push((format!("past_key_values.{}.{kv}", k / 2), v.into()));
            }
            let mut out = self.lm.run(inputs).unwrap();
            let (lshape, logits) = out["logits"].try_extract_tensor::<f32>().unwrap();
            let vocab = lshape[2] as usize;
            let last = &logits[logits.len() - vocab..];
            let mut scores = last.to_vec();
            for &id in &made {
                let s = &mut scores[id as usize];
                *s = if *s < 0.0 { *s * PENALTY } else { *s / PENALTY };
            }
            let next = scores
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i as i64)
                .unwrap();
            let names: Vec<String> = (0..LAYERS * 2)
                .map(|k| {
                    format!(
                        "present.{}.{}",
                        k / 2,
                        if k % 2 == 0 { "key" } else { "value" }
                    )
                })
                .collect();
            past = names
                .iter()
                .map(|n| out.remove(n.as_str()).unwrap())
                .collect();
            drop(out);
            took.lm += t.elapsed().as_secs_f64();
            made.push(next);
            if next == STOP_SPEECH {
                break;
            }
            let t = Instant::now();
            let (s, e) = self.embed(vec![next], vec![step as i64 + 1], level);
            took.embed += t.elapsed().as_secs_f64();
            embeds = Tensor::from_array(([1usize, 1, s[2]], e))
                .unwrap()
                .into_dyn();
        }
        let mut tokens = voice.prompt_tokens.clone();
        let spoken: Vec<i64> = made[1..]
            .iter()
            .copied()
            .filter(|&t| t != STOP_SPEECH)
            .collect();
        took.tokens = spoken.len();
        tokens.extend(spoken);
        let n = tokens.len();
        let t = Instant::now();
        let out = self
            .decoder
            .run(ort::inputs![
                "speech_tokens" => Tensor::from_array(([1usize, n], tokens)).unwrap(),
                "speaker_embeddings" => &voice.x_vector,
                "speaker_features" => &voice.feat,
            ])
            .unwrap();
        let (_, wav) = out[0].try_extract_tensor::<f32>().unwrap();
        let wav = wav.to_vec();
        took.decode = t.elapsed().as_secs_f64();
        (wav, took)
    }
}

/// A 16-bit mono wav at RATE.
fn write_wav(path: &Path, s: &[f32]) {
    let mut b = Vec::with_capacity(44 + s.len() * 2);
    let data = (s.len() * 2) as u32;
    b.extend(b"RIFF");
    b.extend((36 + data).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(RATE.to_le_bytes());
    b.extend((RATE * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    for v in s {
        b.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// A 16-bit PCM mono wav (the reference voice), as samples at RATE (the speech engine's resampler links the
/// onnxruntime this tool runs on).
fn read_wav(path: &Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    let rate = u32::from_le_bytes(b[24..28].try_into().unwrap());
    let (ch, bits) = (
        u16::from_le_bytes([b[22], b[23]]),
        u16::from_le_bytes([b[34], b[35]]),
    );
    let float = u16::from_le_bytes([b[20], b[21]]) == 3;
    assert!(
        ch == 1 && (bits == 16 || (float && bits == 32)),
        "the voice must be mono, 16-bit or 32-bit float"
    );
    let at = b.windows(4).position(|w| w == b"data").unwrap() + 8;
    let raw: Vec<f32> = if float {
        b[at..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    } else {
        b[at..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect()
    };
    match sherpa_onnx::LinearResampler::create(rate as i32, RATE as i32) {
        Some(r) if rate != RATE => r.resample(&raw, true),
        _ => raw,
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(&a[1]);
    let out = Path::new(&a[2]);
    let threads: usize = a.get(3).and_then(|t| t.parse().ok()).unwrap_or(4);
    std::fs::create_dir_all(out).unwrap();
    let env = ort::environment::init()
        .with_name("chatterbox")
        .build()
        .unwrap();
    let onnx = dir.join("onnx");
    let t = Instant::now();
    let mut m = Model {
        tok: Tokenizer::from_file(dir.join("tokenizer.json")).unwrap(),
        encoder: session(&env, &onnx.join("speech_encoder.onnx"), threads),
        embed: session(&env, &onnx.join("embed_tokens.onnx"), threads),
        lm: session(&env, &onnx.join("language_model_q4.onnx"), threads),
        decoder: session(&env, &onnx.join("conditional_decoder.onnx"), threads),
    };
    println!(
        "loaded in {:.1} s, {threads} threads",
        t.elapsed().as_secs_f64()
    );
    let voice_path = a
        .get(4)
        .map(Path::new)
        .map(Path::to_path_buf)
        .unwrap_or(dir.join("default_voice.wav"));
    let t = Instant::now();
    let voice = m.voice(read_wav(&voice_path));
    println!(
        "voice read in {:.2} s (done once per voice)",
        t.elapsed().as_secs_f64()
    );
    // A first sentence to warm up, not counted.
    let _ = m.say(&voice, "Hello.", 0.5);
    println!(
        "sentence | level | sound s | made in s | lm s | embed s | decode s | tokens | x real time"
    );
    let (mut sound, mut made) = (0.0, 0.0);
    for (n, (tone, text)) in SENTENCES.iter().enumerate() {
        for level in LEVELS {
            let t = Instant::now();
            let (wav, took) = m.say(&voice, text, level);
            let secs = t.elapsed().as_secs_f64();
            let len = wav.len() as f64 / RATE as f64;
            write_wav(&out.join(format!("{}-{tone}-{level}.wav", n + 1)), &wav);
            println!(
                "{} {tone} | {level} | {len:.2} | {secs:.2} | {:.2} | {:.2} | {:.2} | {} | {:.2}",
                n + 1,
                took.lm,
                took.embed,
                took.decode,
                took.tokens,
                secs / len
            );
            sound += len;
            made += secs;
        }
    }
    println!(
        "all: {sound:.1} s of sound made in {made:.1} s ({:.2} x real time)",
        made / sound
    );
    #[cfg(windows)]
    if let Ok(o) = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "[math]::Round((Get-Process -Id {}).PeakWorkingSet64/1MB)",
                std::process::id()
            ),
        ])
        .output()
    {
        println!(
            "peak memory: {} MB",
            String::from_utf8_lossy(&o.stdout).trim()
        );
    }
}
