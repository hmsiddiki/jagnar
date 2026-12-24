//! Telling the user's voice from Jagnar's own (development only, not shipped): voice fingerprints of the owner's kept
//! clips and of the assistant's voice, and how each test piece compares, also the owner talking over the assistant's
//! voice coming back from the speakers.
//! spk <fingerprint model> <owner clips list> <assistant clips list>

use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig, Wave};

fn read(path: &str) -> Vec<f32> {
    let w = Wave::read(path).expect("clip");
    let s = w.samples().to_vec();
    if w.sample_rate() == 16000 {
        return s;
    }
    let r = sherpa_onnx::LinearResampler::create(w.sample_rate(), 16000).unwrap();
    r.resample(&s, true)
}

/// The assistant's voice as the microphone hears it from the speakers: quieter, with room echo.
fn from_speakers(s: &[f32], gain: f32) -> Vec<f32> {
    let mut out = vec![0.0; s.len()];
    for (i, x) in s.iter().enumerate() {
        out[i] += x * gain;
        for (d, g) in [(800, 0.35), (2100, 0.2), (4300, 0.1)] {
            if i + d < out.len() {
                out[i + d] += x * gain * g;
            }
        }
    }
    out
}

fn cos(a: &[f32], b: &[f32]) -> f32 {
    let d: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    d / (na * nb + 1e-9)
}

fn mean(v: &[Vec<f32>]) -> Vec<f32> {
    let mut m = vec![0.0; v[0].len()];
    for e in v {
        for (a, b) in m.iter_mut().zip(e) {
            *a += b / v.len() as f32;
        }
    }
    m
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let ex = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
        model: Some(a[1].clone()),
        num_threads: 2,
        ..Default::default()
    })
    .expect("extractor");
    let emb = |s: &[f32]| -> Option<Vec<f32>> {
        let st = ex.create_stream()?;
        st.accept_waveform(16000, s);
        st.input_finished();
        if !ex.is_ready(&st) {
            return None;
        }
        ex.compute(&st)
    };
    let list = |f: &str| -> Vec<Vec<f32>> {
        std::fs::read_to_string(f)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(read)
            .collect()
    };
    // At least 0.8 s of speech, as a talk-over check would have.
    let owner: Vec<Vec<f32>> = list(&a[2])
        .into_iter()
        .filter(|s| s.len() >= 12800)
        .collect();
    let bot = list(&a[3]);
    let (o_enroll, o_test) = owner.split_at(10);
    let (b_enroll, b_test) = bot.split_at(2);
    let o_print = mean(&o_enroll.iter().filter_map(|s| emb(s)).collect::<Vec<_>>());
    let b_print = mean(&b_enroll.iter().filter_map(|s| emb(s)).collect::<Vec<_>>());
    println!("owner vs assistant prints: {:.3}", cos(&o_print, &b_print));
    let show = |name: &str, set: Vec<Vec<f32>>| {
        let mut user = 0;
        let mut sims = Vec::new();
        for s in &set {
            // The first 1.0 s only: a talk-over check decides that soon.
            let piece = &s[..s.len().min(16000)];
            let Some(e) = emb(piece) else { continue };
            let (so, sb) = (cos(&e, &o_print), cos(&e, &b_print));
            if so > sb {
                user += 1;
            }
            sims.push(format!("{so:.2}/{sb:.2}"));
        }
        println!(
            "{name}: {user}/{} closer to the owner  (owner/assistant: {})",
            set.len(),
            sims.iter().take(12).cloned().collect::<Vec<_>>().join(" ")
        );
    };
    show("owner alone", o_test.to_vec());
    show("assistant clean", b_test.to_vec());
    show(
        "assistant from speakers",
        b_test.iter().map(|s| from_speakers(s, 0.3)).collect(),
    );
    for gain in [0.15, 0.3, 0.6] {
        let mixed: Vec<Vec<f32>> = o_test
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let b = from_speakers(&b_test[i % b_test.len()], gain);
                o.iter()
                    .enumerate()
                    .map(|(j, x)| x + b.get(j).copied().unwrap_or(0.0))
                    .collect()
            })
            .collect();
        show(
            &format!("owner over assistant (speaker gain {gain})"),
            mixed,
        );
    }
}
