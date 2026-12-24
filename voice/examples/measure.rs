//! Measuring the listeners side by side (development only, not shipped): each model hears the same clips clean,
//! "from the chair" (quieter, room echo, fan noise) and from the chair cleaned by DPDFNet; the time each takes is
//! printed too. Usage: cargo run --release --example measure -- MEASURE_DIR MODELS_DIR [extra.wav ...]
//! MEASURE_DIR holds the unpacked upstream archives; MODELS_DIR is a Jagnar voice models folder (Whisper, tts).

use sherpa_onnx::*;
use std::time::Instant;

const RATE: i32 = 16000;

fn p(dir: &str, f: &str) -> Option<String> {
    Some(format!("{dir}/{f}"))
}

fn resample(x: &[f32], from: i32) -> Vec<f32> {
    if from == RATE {
        return x.to_vec();
    }
    let n = (x.len() as f64 * RATE as f64 / from as f64) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 * from as f64 / RATE as f64;
            let a = t.floor() as usize;
            let f = (t - a as f64) as f32;
            let x0 = x.get(a).copied().unwrap_or(0.0);
            let x1 = x.get(a + 1).copied().unwrap_or(x0);
            x0 + (x1 - x0) * f
        })
        .collect()
}

/// "From the chair": 18 dB quieter, a small room's echo, steady fan-like noise at about 8 dB below the speech.
fn far(x: &[f32]) -> Vec<f32> {
    let mut seed: u32 = 12345;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let mut y = vec![0.0f32; x.len() + RATE as usize / 2];
    // Echo: many decaying taps over 400 ms.
    for (i, &s) in x.iter().enumerate() {
        y[i] += s;
    }
    let taps: Vec<(usize, f32)> = (1..40)
        .map(|k| {
            (
                (k * 160 + (k * 37) % 90) as usize,
                0.6 * (-(k as f32) / 9.0).exp(),
            )
        })
        .collect();
    let echo = std::env::var("NOECHO").is_err();
    let dry = y.clone();
    for (d, g) in taps.iter().filter(|_| echo) {
        for i in 0..x.len() {
            y[i + d] += dry[i] * g * if d % 2 == 0 { 1.0 } else { -1.0 };
        }
    }
    let speech_rms = (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt();
    let gain = 0.125; // -18 dB
    let mut lp = 0.0f32;
    let noise_rms = speech_rms
        * gain
        * std::env::var("NOISE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.4);
    for v in y.iter_mut() {
        lp = 0.9 * lp + 0.1 * rnd();
        *v = *v * gain + lp * noise_rms * 4.0;
    }
    y
}

enum Model {
    Off(OfflineRecognizer),
    On(OnlineRecognizer),
}

fn hear(m: &Model, x: &[f32]) -> String {
    match m {
        Model::Off(r) => {
            let s = r.create_stream();
            s.accept_waveform(RATE, x);
            r.decode(&s);
            s.get_result()
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default()
        }
        Model::On(r) => {
            let s = r.create_stream();
            s.accept_waveform(RATE, x);
            s.accept_waveform(RATE, &vec![0.0; RATE as usize]);
            s.input_finished();
            while r.is_ready(&s) {
                r.decode(&s);
            }
            r.get_result(&s)
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default()
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = a[1].clone();
    let qm = a[2].clone();
    let threads = 4;
    let only: Option<String> = std::env::var("ONLY").ok();

    let pk = format!("{m}/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
    let o3 = format!("{m}/sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05");
    let o1 = format!("{m}/sherpa-onnx-omnilingual-asr-1600-languages-1B-ctc-v2-int8-2026-02-05");
    let bn = format!("{m}/sherpa-onnx-streaming-zipformer-bn-vosk-2026-02-09");

    // Clips: the upstream test clips, the Bangla ones, our own voice saying the wake word, and any given.
    let mut clips: Vec<(String, Vec<f32>)> = Vec::new();
    for (name, f) in [
        ("en", format!("{pk}/test_wavs/en.wav")),
        ("de", format!("{pk}/test_wavs/de.wav")),
        ("bn0", format!("{bn}/test_wavs/0.wav")),
        ("bn1", format!("{bn}/test_wavs/1.wav")),
    ] {
        let w = Wave::read(&f).expect("clip");
        clips.push((name.into(), resample(w.samples(), w.sample_rate())));
    }
    {
        let c = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                supertonic: OfflineTtsSupertonicModelConfig {
                    duration_predictor: p(&format!("{qm}/tts"), "duration_predictor.onnx"),
                    text_encoder: p(&format!("{qm}/tts"), "text_encoder.onnx"),
                    vector_estimator: p(&format!("{qm}/tts"), "vector_estimator.onnx"),
                    vocoder: p(&format!("{qm}/tts"), "vocoder.onnx"),
                    tts_json: p(&format!("{qm}/tts"), "tts.json"),
                    unicode_indexer: p(&format!("{qm}/tts"), "unicode_indexer.bin"),
                    voice_style: p(&format!("{qm}/tts"), "voice.bin"),
                },
                num_threads: threads,
                ..Default::default()
            },
            ..Default::default()
        };
        let tts = OfflineTts::create(&c).expect("tts");
        for (sid, text) in [
            (0, "Hey Jagnar, how many files are in this project?"),
            (6, "Hey Jagnar. Open the last chat and read me the summary."),
            (3, "Hey Jagnar, what is running now?"),
            (8, "Hey Jaagnar, open my project."),
            (1, "Jagnar, open my project."),
            (2, "Hey Jugnar, what is running now?"),
            (4, "Hey Jag Nar, open the last chapter."),
        ] {
            let mut extra = std::collections::HashMap::new();
            extra.insert("lang".to_string(), serde_json::json!("en"));
            let g = GenerationConfig {
                sid,
                num_steps: 6,
                speed: 1.0,
                extra: Some(extra),
                ..Default::default()
            };
            let au = tts
                .generate_with_config(text, &g, None::<fn(&[f32], f32) -> bool>)
                .expect("say");
            clips.push((
                format!("wake{sid}"),
                resample(au.samples(), au.sample_rate()),
            ));
        }
    }
    for f in a.iter().skip(3) {
        let w = Wave::read(f).expect("extra clip");
        clips.push((
            f.rsplit(['/', '\\']).next().unwrap().into(),
            resample(w.samples(), w.sample_rate()),
        ));
    }

    let den = OfflineSpeechDenoiser::create(&OfflineSpeechDenoiserConfig {
        model: OfflineSpeechDenoiserModelConfig {
            dpdfnet: OfflineSpeechDenoiserDpdfNetModelConfig {
                model: p(&m, "dpdfnet2.onnx"),
                attenuation_limit_db: 0.0,
            },
            num_threads: 2,
            ..Default::default()
        },
    })
    .expect("denoiser");
    let mut sets: Vec<(String, String, Vec<f32>)> = Vec::new();
    for (n, x) in &clips {
        sets.push((n.clone(), "clean".into(), x.clone()));
        let f = far(x);
        let t = Instant::now();
        let d = den.run(&f, RATE);
        let dms = t.elapsed().as_millis();
        let d = resample(&d.samples, d.sample_rate);
        // Raise the cleaned far voice back up, as the helper does for a quiet microphone.
        let peak = d.iter().fold(0.0f32, |a, b| a.max(b.abs())).max(1e-4);
        let d: Vec<f32> = d.iter().map(|s| s * (0.5 / peak)).collect();
        eprintln!(
            "dpdfnet {n}: {dms} ms for {:.1} s",
            x.len() as f32 / RATE as f32
        );
        let peakf = f.iter().fold(0.0f32, |a, b| a.max(b.abs())).max(1e-4);
        let fr: Vec<f32> = f.iter().map(|s| s * (0.5 / peakf)).collect();
        sets.push((n.clone(), "far".into(), fr));
        sets.push((n.clone(), "far+dpdf".into(), d));
    }
    if std::env::var("SAVE").is_ok() {
        for (n, k, x) in &sets {
            sherpa_onnx::write(&format!("{m}/out-{n}-{k}.wav"), x, RATE);
        }
    }

    let mut models: Vec<(&str, Box<dyn Fn() -> Model>)> = Vec::new();
    let qm2 = qm.clone();
    models.push((
        "whisper-base",
        Box::new(move || whisper(&format!("{qm2}/whisper"), threads)),
    ));
    let qm3 = qm.clone();
    models.push((
        "whisper-small",
        Box::new(move || whisper(&format!("{qm3}/whisper-small"), threads)),
    ));
    let pk2 = pk.clone();
    models.push((
        "parakeet",
        Box::new(move || {
            let mut c = OfflineRecognizerConfig::default();
            c.model_config.transducer.encoder = p(&pk2, "encoder.int8.onnx");
            c.model_config.transducer.decoder = p(&pk2, "decoder.int8.onnx");
            c.model_config.transducer.joiner = p(&pk2, "joiner.int8.onnx");
            c.model_config.tokens = p(&pk2, "tokens.txt");
            c.model_config.model_type = Some("nemo_transducer".into());
            c.model_config.num_threads = threads;
            c.decoding_method = Some("greedy_search".into());
            Model::Off(OfflineRecognizer::create(&c).expect("parakeet"))
        }),
    ));
    for (name, dir) in [("omni-300m", o3.clone()), ("omni-1b", o1.clone())] {
        models.push((
            name,
            Box::new(move || {
                let mut c = OfflineRecognizerConfig::default();
                c.model_config.omnilingual.model = p(&dir, "model.int8.onnx");
                c.model_config.tokens = p(&dir, "tokens.txt");
                c.model_config.num_threads = threads;
                c.decoding_method = Some("greedy_search".into());
                Model::Off(OfflineRecognizer::create(&c).expect("omni"))
            }),
        ));
    }
    let bn2 = bn.clone();
    models.push((
        "vosk-bn",
        Box::new(move || {
            let mut c = OnlineRecognizerConfig::default();
            c.model_config.transducer.encoder = p(&bn2, "encoder.onnx");
            c.model_config.transducer.decoder = p(&bn2, "decoder.onnx");
            c.model_config.transducer.joiner = p(&bn2, "joiner.onnx");
            c.model_config.tokens = p(&bn2, "tokens.txt");
            c.model_config.num_threads = threads;
            c.decoding_method = Some("greedy_search".into());
            Model::On(OnlineRecognizer::create(&c).expect("vosk"))
        }),
    ));

    for (name, make) in &models {
        if only
            .as_ref()
            .is_some_and(|o| !o.split(',').any(|x| x == *name))
        {
            continue;
        }
        let t = Instant::now();
        let model = make();
        println!("\n### {name} (load {} ms)", t.elapsed().as_millis());
        for (n, k, x) in &sets {
            if *name == "vosk-bn" && !n.starts_with("bn") {
                continue;
            }
            let t = Instant::now();
            let text = hear(&model, x);
            let ms = t.elapsed().as_millis();
            println!(
                "{n:>8} {k:>9} {:>5} ms rtf {:.2} | {text}",
                ms,
                ms as f32 / 1000.0 / (x.len() as f32 / RATE as f32)
            );
        }
    }
}

fn whisper(dir: &str, threads: i32) -> Model {
    let mut c = OfflineRecognizerConfig::default();
    c.model_config.whisper.encoder = p(dir, "encoder.onnx");
    c.model_config.whisper.decoder = p(dir, "decoder.onnx");
    c.model_config.whisper.language = Some(String::new());
    c.model_config.whisper.task = Some("transcribe".into());
    c.model_config.whisper.tail_paddings = -1;
    c.model_config.tokens = p(dir, "tokens.txt");
    c.model_config.num_threads = threads;
    c.decoding_method = Some("greedy_search".into());
    Model::Off(OfflineRecognizer::create(&c).expect("whisper"))
}
