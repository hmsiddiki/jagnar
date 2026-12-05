//! R1 (docs/PLAN-MOOD.md): SenseVoice's emotion and sound events, how long each takes, and the memory it holds.
//!   cargo run --release --example mood -- <model dir> <wav>...
//! Prints one JSON line per file, then holds for 5 s so the process's memory can be read from outside.

use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, Wave};
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = &a[1];
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
        model: Some(format!("{dir}/model.int8.onnx")),
        language: Some("auto".into()),
        use_itn: true,
    };
    config.model_config.tokens = Some(format!("{dir}/tokens.txt"));
    config.model_config.num_threads = 2;
    let t = Instant::now();
    let r = OfflineRecognizer::create(&config).expect("load");
    println!("{{\"load_ms\": {}}}", t.elapsed().as_millis());
    for f in &a[2..] {
        let w = Wave::read(f).expect("wav");
        let s = r.create_stream();
        s.accept_waveform(w.sample_rate(), w.samples());
        let t = Instant::now();
        r.decode(&s);
        let ms = t.elapsed().as_millis();
        let res = s.get_result().expect("result");
        println!(
            "{}",
            serde_json::json!({"file": f, "secs": w.samples().len() as f32 / w.sample_rate() as f32, "ms": ms,
                "lang": res.lang, "emotion": res.emotion, "event": res.event, "text": res.text})
        );
    }
    std::thread::sleep(std::time::Duration::from_secs(5));
}
