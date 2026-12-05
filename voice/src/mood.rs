//! Hearing the user's mood from the sound of their voice (docs/PLAN-MOOD.md M2): SenseVoice-Small (int8, 2024-07-17;
//! picked in R1: precise when it names a mood, "unknown" otherwise). Only confident moods are said; the sleepy pattern
//! ("OTHER") is a soft "low"; laughing and crying come from its sound events. Loaded on its own thread when the
//! listener loads, so it never makes an answer wait; let go with the listener.

use serde_json::json;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::run::emit;

const RATE: i32 = 16000;

/// SenseVoice's emotion and sound event as a mood word, or None when it is not sure.
pub fn mood_of(emotion: &str, event: &str) -> Option<&'static str> {
    let tag = |s: &str| {
        s.trim()
            .trim_matches(|c| c == '<' || c == '>' || c == '|')
            .to_ascii_uppercase()
    };
    match tag(event).as_str() {
        "LAUGHTER" => return Some("laughing"),
        "CRY" => return Some("crying"),
        _ => {}
    }
    match tag(emotion).as_str() {
        "HAPPY" => Some("happy"),
        "SAD" => Some("sad"),
        "ANGRY" => Some("angry"),
        // EmoV-DB "sleepy" was heard as OTHER or unknown, never as neutral: only a soft hint.
        "OTHER" => Some("low"),
        _ => None,
    }
}

/// The talk's mood from its pieces: laughing or crying when heard; else the mood of at least half the pieces that
/// had one (and of more pieces than any other); else none.
pub fn talk_mood(pieces: &[Option<&'static str>]) -> Option<&'static str> {
    for strong in ["crying", "laughing"] {
        if pieces.contains(&Some(strong)) {
            return Some(strong);
        }
    }
    let said: Vec<&str> = pieces.iter().flatten().copied().collect();
    if said.is_empty() {
        return None;
    }
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for m in &said {
        match counts.iter_mut().find(|(k, _)| k == m) {
            Some(c) => c.1 += 1,
            None => counts.push((m, 1)),
        }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    let (top, n) = counts[0];
    let alone = counts.get(1).is_none_or(|c| c.1 < n);
    (alone && n * 2 >= said.len()).then_some(top)
}

/// The mood model, held while the listener is (loaded on its own thread).
#[derive(Default)]
pub struct WarmMood {
    rec: Arc<Mutex<Option<OfflineRecognizer>>>,
    loading: bool,
    used: Option<Instant>,
}

impl WarmMood {
    /// Starts loading it in the background, if it is not in memory or loading already.
    pub fn warm(&mut self, models: &Path) {
        self.used = Some(Instant::now());
        if self.loading || self.rec.lock().unwrap().is_some() {
            return;
        }
        let dir = models.join(crate::models::MOOD.dir);
        if !dir.join("model.int8.onnx").exists() {
            return;
        }
        self.loading = true;
        let slot = self.rec.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            let mut config = OfflineRecognizerConfig::default();
            config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                model: Some(dir.join("model.int8.onnx").to_string_lossy().into()),
                language: Some("auto".into()),
                use_itn: false,
            };
            config.model_config.tokens = Some(dir.join("tokens.txt").to_string_lossy().into());
            config.model_config.num_threads = 2;
            match OfflineRecognizer::create(&config) {
                Some(r) => {
                    *slot.lock().unwrap() = Some(r);
                    emit(
                        json!({"ev": "loaded", "what": "mood", "ms": t.elapsed().as_millis() as u64}),
                    );
                }
                None => emit(json!({"ev": "error", "msg": "the mood model did not load"})),
            }
        });
    }

    /// The mood of one piece of speech; None when the model is not ready yet (never waited for) or not sure.
    pub fn hear(&mut self, samples: &[f32]) -> Option<&'static str> {
        let g = self.rec.lock().unwrap();
        let rec = g.as_ref()?;
        self.loading = false;
        self.used = Some(Instant::now());
        // The last 6 s are enough to hear how it was said, and keep it quick.
        let tail = &samples[samples.len().saturating_sub(6 * RATE as usize)..];
        let s = rec.create_stream();
        s.accept_waveform(RATE, tail);
        rec.decode(&s);
        let r = s.get_result()?;
        mood_of(&r.emotion, &r.event)
    }

    /// Let go after the quiet while (with the listener).
    pub fn rest(&mut self, after: Duration) {
        if self.used.is_some_and(|u| u.elapsed() >= after) {
            let mut g = self.rec.lock().unwrap();
            if g.take().is_some() {
                emit(json!({"ev": "unloaded", "what": "mood"}));
            }
            self.loading = false;
            self.used = None;
        }
    }
}

/// M3 (docs/PLAN-MOOD.md): how an answer is said, picked by the thinking model for each answer. With today's voice a
/// tone is the pace and the pause after each sentence (the words themselves carry the rest).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tone {
    /// Times the user's own speed.
    pub speed: f32,
    /// Quiet after each sentence, in milliseconds.
    pub pause_ms: u32,
}

/// The tone for a name ("warm", "cheerful", "calm", "serious", "gentle"); anything else is the plain voice.
pub fn tone(name: &str) -> Tone {
    let (speed, pause_ms) = match name.trim().to_ascii_lowercase().as_str() {
        "cheerful" => (1.06, 60),
        "warm" => (1.0, 140),
        "calm" => (0.94, 260),
        "serious" => (0.97, 220),
        "gentle" => (0.91, 340),
        _ => (1.0, 100),
    };
    Tone { speed, pause_ms }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sure_moods_are_said() {
        assert_eq!(mood_of("<|HAPPY|>", "<|Speech|>"), Some("happy"));
        assert_eq!(mood_of("<|SAD|>", "<|Speech|>"), Some("sad"));
        assert_eq!(mood_of("<|ANGRY|>", ""), Some("angry"));
        assert_eq!(mood_of("<|OTHER|>", "<|Speech|>"), Some("low"));
        for unsure in [
            "<|NEUTRAL|>",
            "<|EMO_UNKNOWN|>",
            "<|SURPRISED|>",
            "<|FEARFUL|>",
            "",
        ] {
            assert_eq!(mood_of(unsure, "<|Speech|>"), None, "{unsure}");
        }
        // Laughing and crying are heard as sounds, whatever the emotion said.
        assert_eq!(mood_of("<|NEUTRAL|>", "<|Laughter|>"), Some("laughing"));
        assert_eq!(mood_of("<|EMO_UNKNOWN|>", "<|Cry|>"), Some("crying"));
    }

    #[test]
    fn a_talk_has_a_mood_only_when_its_pieces_agree() {
        assert_eq!(talk_mood(&[None, None]), None);
        assert_eq!(
            talk_mood(&[Some("happy"), None, Some("happy")]),
            Some("happy")
        );
        assert_eq!(
            talk_mood(&[Some("happy"), Some("sad")]),
            None,
            "they disagree"
        );
        assert_eq!(
            talk_mood(&[Some("sad"), Some("sad"), Some("low")]),
            Some("sad")
        );
        assert_eq!(
            talk_mood(&[Some("happy"), Some("laughing"), Some("sad")]),
            Some("laughing")
        );
        assert_eq!(
            talk_mood(&[Some("crying"), Some("laughing")]),
            Some("crying")
        );
    }

    #[test]
    fn a_gentle_answer_is_slower_with_longer_pauses_and_a_cheerful_one_livelier() {
        let (g, c, plain) = (tone("gentle"), tone("Cheerful"), tone(""));
        assert!(g.speed < plain.speed && g.pause_ms > plain.pause_ms);
        assert!(c.speed > plain.speed && c.pause_ms < plain.pause_ms);
        assert_eq!(tone("shouty"), plain);
    }
}
