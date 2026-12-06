//! Voice fingerprints (B1, and later VoxLock "only my voice"): while the assistant speaks through speakers the
//! microphone hears it too, so plain speech cannot stop it; a fingerprint tells the user's voice from its own.
//! The user's print is learned from the pieces that woke it (the user said the name) and kept in the voice folder
//! (never sent anywhere); the assistant's print from its own speech. Measured 2026-12-01 (voice/examples/spk.rs):
//! the owner over the assistant's voice from the speakers was closer to the owner in 46-47 of 47 pieces.

use crate::audio::RATE;
use sherpa_onnx::{LinearResampler, SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How many of the user's pieces the print is made of (the newest kept).
const KEEP: usize = 20;
/// "Only my voice" works once the user's print holds this many pieces (wakes).
pub const READY: usize = 3;
/// How close (cosine) speech must be to the user's print to be theirs. CAM++ puts one speaker at ~0.5-0.8 and
/// different speakers at ~0.0-0.3; 0.4 lets a tired or far voice through and keeps a TV out.
pub const ME_MIN: f32 = 0.4;
/// Speech needed before a print is taken (s).
pub const PRINT_SECS: f32 = 0.7;

pub struct Prints {
    ex: SpeakerEmbeddingExtractor,
    me: Vec<Vec<f32>>,
    /// The assistant's voice, from up to five of its sentences per voice (one short greeting alone was weak).
    bot: HashMap<i32, Vec<Vec<f32>>>,
    file: PathBuf,
}

impl Prints {
    pub fn new(models: &Path) -> Result<Prints, String> {
        let ex = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
            model: Some(
                models
                    .join("spk")
                    .join("wespeaker_en_voxceleb_CAM++_LM.onnx")
                    .to_string_lossy()
                    .into_owned(),
            ),
            num_threads: 1,
            ..Default::default()
        })
        .ok_or("the voice fingerprint model did not load")?;
        let file = models.parent().unwrap_or(models).join("my-voice.json");
        let me: Vec<Vec<f32>> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Ok(Prints {
            ex,
            me,
            bot: HashMap::new(),
            file,
        })
    }

    fn embed(&self, s: &[f32]) -> Option<Vec<f32>> {
        let st = self.ex.create_stream()?;
        st.accept_waveform(RATE as i32, s);
        st.input_finished();
        if !self.ex.is_ready(&st) {
            return None;
        }
        self.ex.compute(&st)
    }

    /// A piece the user said (it woke it): added to the user's print and kept.
    pub fn learn_me(&mut self, piece: &[f32]) {
        let piece = &piece[..piece.len().min(3 * RATE as usize)];
        // A spoken name is often only 0.7-0.8 s long.
        if (piece.len() as f32) < 0.6 * RATE as f32 {
            return;
        }
        let Some(e) = self.embed(piece) else { return };
        self.me.push(e);
        if self.me.len() > KEEP {
            self.me.remove(0);
        }
        if let Ok(t) = serde_json::to_string(&self.me) {
            let _ = std::fs::write(&self.file, t);
        }
    }

    /// The assistant's own voice (made once per voice from what it says).
    pub fn learn_bot(&mut self, voice: i32, samples: &[f32], rate: i32) {
        if self.bot.get(&voice).is_some_and(|v| v.len() >= 5) || samples.len() < rate as usize {
            return;
        }
        let s = match LinearResampler::create(rate, RATE) {
            Some(r) if rate != RATE => r.resample(samples, true),
            _ => samples.to_vec(),
        };
        if let Some(e) = self.embed(&s[..s.len().min(4 * RATE as usize)]) {
            self.bot.entry(voice).or_default().push(e);
        }
    }

    /// Whether this speech is the user's rather than the assistant's own voice; None while a print is missing (it
    /// has not been woken by name yet, or has not spoken yet).
    pub fn is_user(&self, voice: i32, speech: &[f32]) -> Option<bool> {
        self.closeness(voice, speech)
            .map(|(to_me, to_bot)| to_me > 0.3 && to_me > to_bot + 0.05)
    }

    /// "Only my voice": whether this speech is the user's. None while the print is not ready (fewer than READY pieces
    /// learned) or the speech is too short to tell (under PRINT_SECS): then it is taken as theirs.
    pub fn is_me(&self, speech: &[f32]) -> Option<bool> {
        let score = self.me_score(speech)?;
        Some(score >= ME_MIN)
    }

    /// How close (cosine) this speech is to the user's print; None while the print is not ready or the speech is too
    /// short to tell.
    pub fn me_score(&self, speech: &[f32]) -> Option<f32> {
        if self.me.len() < READY || (speech.len() as f32) < PRINT_SECS * RATE as f32 {
            return None;
        }
        let e = self.embed(speech)?;
        Some(cos(&e, &mean(&self.me)))
    }

    /// How close this speech is to the user's print and to the assistant's.
    pub fn closeness(&self, voice: i32, speech: &[f32]) -> Option<(f32, f32)> {
        if self.me.is_empty() {
            return None;
        }
        let bot = mean(self.bot.get(&voice)?);
        let e = self.embed(speech)?;
        let me = mean(&self.me);
        Some((cos(&e, &me), cos(&e, &bot)))
    }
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

fn cos(a: &[f32], b: &[f32]) -> f32 {
    let d: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    d / (na * nb + 1e-9)
}
