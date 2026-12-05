//! B1 (docs/PLAN-BANGLA.md): how a sherpa-onnx VITS voice says Bangla on this computer: time per sentence, memory,
//! and wav files to judge by ear.
//!   cargo run --release --example bangla -- <voice dir> <model file name> <out dir> [speakers]
//! Each test sentence goes to <out dir>/<speaker>-<n>.wav; `speakers` (default 1) tries the first few voices of a
//! voice with several speakers.

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsVitsModelConfig,
};
use std::path::Path;
use std::time::Instant;

/// Everyday answers the voice gives, short to long, with numbers, English words and a question.
const SENTENCES: [&str; 6] = [
    "জি, বলুন। আমি শুনছি।",
    "আজকের আবহাওয়া বেশ ভালো, ঢাকায় তাপমাত্রা প্রায় ছাব্বিশ ডিগ্রি।",
    "আপনার প্রজেক্টে তিনটি ফাইল বদলেছে, আর সব টেস্ট পাস করেছে।",
    "দুঃখিত, আমি ঠিক বুঝতে পারিনি। আরেকবার বলবেন?",
    "আমি Vivaldi খুলছি, এক মুহূর্ত মাউস থেকে হাত সরিয়ে রাখুন।",
    "শুভ সকাল! অনেকদিন পর কথা হলো, কেমন আছেন? আজ আপনার জন্য কী করতে পারি?",
];

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(&a[1]);
    let model = dir.join(&a[2]);
    let out = Path::new(&a[3]);
    let speakers: i32 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);
    std::fs::create_dir_all(out).unwrap();
    let espeak = dir.join("espeak-ng-data");
    let c = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            vits: OfflineTtsVitsModelConfig {
                model: Some(model.to_string_lossy().into()),
                tokens: Some(dir.join("tokens.txt").to_string_lossy().into()),
                data_dir: espeak.exists().then(|| espeak.to_string_lossy().into()),
                ..Default::default()
            },
            num_threads: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let t = Instant::now();
    let tts = OfflineTts::create(&c).expect("the voice did not load");
    println!(
        "loaded in {:.2} s, {} Hz, {} speakers",
        t.elapsed().as_secs_f64(),
        tts.sample_rate(),
        tts.num_speakers()
    );
    let _ = tts.generate_with_config(
        "হ্যালো।",
        &GenerationConfig::default(),
        None::<fn(&[f32], f32) -> bool>,
    );
    println!("speaker | sentence | sound s | made in s | x real time");
    let (mut sound, mut made) = (0.0, 0.0);
    for sid in 0..speakers.min(tts.num_speakers().max(1)) {
        for (n, text) in SENTENCES.iter().enumerate() {
            let g = GenerationConfig {
                sid,
                ..Default::default()
            };
            let t = Instant::now();
            let Some(audio) = tts.generate_with_config(text, &g, None::<fn(&[f32], f32) -> bool>)
            else {
                println!("{sid} | {} | nothing made", n + 1);
                continue;
            };
            let secs = t.elapsed().as_secs_f64();
            let len = audio.samples().len() as f64 / audio.sample_rate() as f64;
            audio.save(&out.join(format!("{sid}-{}.wav", n + 1)).to_string_lossy());
            println!(
                "{sid} | {} | {len:.2} | {secs:.2} | {:.2}",
                n + 1,
                secs / len.max(0.01)
            );
            sound += len;
            made += secs;
        }
    }
    println!(
        "all: {sound:.1} s of sound made in {made:.1} s ({:.2} x real time)",
        made / sound.max(0.01)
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
