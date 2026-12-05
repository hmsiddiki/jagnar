//! The engine parts: speech detection, listening (Whisper, or the extended Parakeet and Omnilingual; the listener
//! also finds the wake word) and speaking (Supertonic).

use crate::audio::RATE;
use crate::models::path;
use sherpa_onnx::{
    GenerationConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineTts, OfflineTtsConfig,
    OfflineTtsModelConfig, OfflineTtsSupertonicModelConfig, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};
use std::collections::HashMap;
use std::path::Path;

fn threads() -> i32 {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 4) as i32)
        .unwrap_or(2)
}

/// The name, Jagnar, said "JAG-nar", as the listeners write it (measured 2026-12-01 with Whisper, Parakeet and
/// Omnilingual: a made voice close and far, and the owner's own voice from the chair): Jagner, Jagnair, Jugnar,
/// Jucknar, Jackner, Jackno, Jacgner, Jackmer, Jegnar, Jagna, Jagma, Jinar, JnR, Jangar, Jaguar, "Jag nar"; and from
/// the owner's voice the N heard as L (Jagler, Jaggler, jaglar, Daglan, Dangler) and the J as D or G (Dagner, Diagnos,
/// Gagner). Its shapes: a J (or D, G, CH), a short vowel, a G or K sound, an N, M or L, a short end; or the G dropped
/// with the R kept (Jinar, JnR); or N and G swapped (Jangar, Dangler). Owner: as wide as it can be. Words of other
/// scripts are made Latin first (`latin_of`).
fn name_word(w: &str) -> bool {
    use std::sync::OnceLock;
    static LATIN: OnceLock<regex::Regex> = OnceLock::new();
    let latin = LATIN.get_or_init(|| {
        regex::Regex::new(
            r"^(?:(?:j|dj|d|g|ch)[aeiu]{0,3}(?:gg?d?|ck|cg|c|k|j|d)[nml]+[aeiou]{0,2}[rmnks]?|j[aeiu]{0,2}n+[ae]{0,2}r+m?|j[aeiu]{1,2}ngl?[ae]r|[dg][aeiu]{1,2}ngl[ae]r|jaguar)$",
        )
        .unwrap()
    });
    w.len() <= 12 && latin.is_match(w)
}

/// A word in Latin letters: Omnilingual writes speech in Bengali, Devanagari or Arabic script, often mixed inside
/// one word ("جagna", "जakनa", "heজiagnar"); the sounds that matter for the name and the greetings are kept, the
/// rest dropped. Latin letters stay as they are.
fn latin_of(w: &str) -> String {
    let mut out = String::new();
    for c in w.chars() {
        let s: &str = match c {
            'a'..='z' | '0'..='9' => {
                out.push(c);
                continue;
            }
            // Bengali.
            'জ' => "j",
            'ঝ' => "jh",
            'গ' => "g",
            'ঘ' => "gh",
            'ক' => "k",
            'খ' => "kh",
            'ন' | 'ণ' => "n",
            'র' | 'ড়' => "r",
            'ল' => "l",
            'ম' => "m",
            'ড' | 'দ' => "d",
            'হ' => "h",
            'স' | 'শ' | 'ষ' => "s",
            'অ' | 'আ' | 'া' => "a",
            'ই' | 'ঈ' | 'ি' | 'ী' => "i",
            'উ' | 'ঊ' | 'ু' | 'ূ' => "u",
            'এ' | 'ে' => "e",
            'ঐ' | 'ৈ' => "oi",
            'ও' | 'ো' => "o",
            'ং' => "ng",
            // Devanagari.
            'ज' => "j",
            'झ' => "jh",
            'ग' => "g",
            'घ' => "gh",
            'क' => "k",
            'ख' => "kh",
            'न' | 'ण' => "n",
            'र' => "r",
            'ल' => "l",
            'म' => "m",
            'ड' | 'द' => "d",
            'ह' => "h",
            'स' | 'श' => "s",
            'व' => "v",
            'अ' | 'आ' | 'ा' => "a",
            'इ' | 'ई' | 'ि' | 'ी' => "i",
            'उ' | 'ऊ' | 'ु' | 'ू' => "u",
            'ए' | 'े' => "e",
            'ऐ' | 'ै' => "ai",
            'ओ' | 'ो' => "o",
            'ं' => "n",
            // Arabic and Urdu.
            'ج' => "j",
            'چ' => "ch",
            'ک' | 'ك' | 'ق' => "k",
            'گ' => "g",
            'ن' => "n",
            'ر' => "r",
            'ل' => "l",
            'م' => "m",
            'ا' | 'آ' | 'ع' => "a",
            'ی' | 'ي' | 'ى' => "i",
            'ے' => "e",
            'ه' | 'ہ' | 'ح' => "h",
            'د' | 'ڈ' => "d",
            'و' => "o",
            'ب' => "b",
            'س' => "s",
            'ش' => "sh",
            _ => "",
        };
        out.push_str(s);
    }
    out
}

/// A greeting written together with what follows ("hayjagnar", "hejagnar", "HJNAR", "rejegnar", "mijagna":
/// Omnilingual and Whisper leave no space there): what follows it.
fn after_glued_greeting(w: &str) -> Option<&str> {
    [
        "hey", "hay", "hai", "hei", "he", "ha", "hi", "re", "mi", "h",
    ]
    .iter()
    .find_map(|g| w.strip_prefix(g).filter(|r| r.chars().count() >= 2))
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The words after a greeting, joined and plain ("Hey, can you see" -> "canyousee"): how the user's own way of
/// saying the name is kept when they teach it (Settings, Voice, Teach it my voice). None without a greeting or with
/// more than three words after it.
pub fn spelling_of(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| latin_of(&w.to_lowercase()))
        .filter(|w| !w.is_empty())
        .collect();
    let (first, rest) = words.split_first()?;
    if !is_greeting(first) || rest.is_empty() || rest.len() > 3 {
        return None;
    }
    Some(rest.concat())
}

fn is_greeting(w: &str) -> bool {
    matches!(
        w,
        // "the", "re", "mi", "e", "we", "vey": how the listeners wrote the owner's "Hey" from the chair.
        "hey"
            | "hi"
            | "hay"
            | "heh"
            | "hai"
            | "hei"
            | "he"
            | "ha"
            | "h"
            | "hik"
            | "hick"
            | "pay"
            | "ok"
            | "okay"
            | "hello"
            | "a"
            | "eh"
            | "e"
            | "the"
            | "re"
            | "mi"
            | "we"
            | "vey"
            | "ei"
            | "oke"
    )
}

/// The user's taught spellings: a greeting and then only one of them (or one letter off for a longer one). Said
/// alone only, so "hey, can you see this?" in ordinary talk does not wake it.
pub fn taught_wake(text: &str, taught: &[String]) -> bool {
    let Some(said) = spelling_of(text) else {
        return false;
    };
    taught
        .iter()
        .any(|t| *t == said || (t.len() >= 6 && distance(t, &said) <= 1))
}

/// The wake word, found in what the listener heard: the name by its shape (see `name_word`) over one to three words
/// after a greeting ("Quacks go"), alone as one word, or written together with the greeting. Returns what was said
/// after it (may be empty).
pub fn wake_split(text: &str) -> Option<String> {
    let words: Vec<(String, usize)> = {
        let mut v = Vec::new();
        let mut pos = 0;
        for w in text.split_whitespace() {
            let at = text[pos..].find(w).map(|i| pos + i).unwrap_or(pos);
            pos = at + w.len();
            let clean = latin_of(&w.to_lowercase());
            if !clean.is_empty() {
                v.push((clean, pos));
            }
        }
        v
    };
    let mut words = words;
    // A greeting written together with the name is taken apart, so the name (or its first piece) is a word of its own.
    if let Some((first, end)) = words.first().cloned()
        && !is_greeting(&first)
        && let Some(rest) = after_glued_greeting(&first)
    {
        words[0] = (rest.to_string(), end);
        words.insert(0, (String::from("hey"), 0));
    }
    let greet = is_greeting;
    let start = match words.first() {
        Some((w, _)) if greet(w) => 1,
        Some(_) => 0,
        None => return None,
    };
    // Without a greeting only the name as one word counts, so ordinary speech is not taken.
    let spans = if start == 1 { 3 } else { 1 };
    // The shortest match first, so the word after the name stays the user's ("Jagnar. I want..."); a name the listener
    // split in pieces ("Jag nar") still matches whole, as its first pieces alone do not.
    for n in 1..=spans {
        if start + n > words.len() {
            continue;
        }
        let joined: String = words[start..start + n]
            .iter()
            .map(|(w, _)| w.as_str())
            .collect();
        if name_word(&joined) {
            let end = words[start + n - 1].1;
            let rest = text[end..]
                .trim_start_matches(|c: char| c.is_whitespace() || ",.!?;:-।".contains(c));
            return Some(rest.trim().to_string());
        }
    }
    None
}

pub struct Vad {
    vad: VoiceActivityDetector,
}

impl Vad {
    pub fn new(models: &Path, end_silence: f32) -> Result<Vad, String> {
        let c = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(path(models, "vad", "silero_vad_v5.onnx")),
                threshold: 0.5,
                min_silence_duration: end_silence,
                min_speech_duration: 0.25,
                window_size: 512,
                max_speech_duration: 30.0,
            },
            sample_rate: RATE,
            num_threads: 1,
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&c, 60.0)
            .ok_or("the speech detection model did not load")?;
        Ok(Vad { vad })
    }

    /// Feed audio; returns finished pieces of speech.
    pub fn feed(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.vad.accept_waveform(samples);
        let mut out = Vec::new();
        while !self.vad.is_empty() {
            if let Some(seg) = self.vad.front() {
                out.push(seg.samples().to_vec());
            }
            self.vad.pop();
        }
        out
    }

    /// Someone is speaking right now.
    pub fn speaking(&self) -> bool {
        self.vad.detected()
    }

    pub fn reset(&mut self) {
        self.vad.reset();
    }
}

/// The listener. Simple: Whisper (in the first download). Extended (measured 2026-12-01): Parakeet for English and
/// the European languages, Omnilingual for Bangla and the rest; with the language found by itself, Omnilingual hears
/// first and, when it wrote a Latin, Cyrillic or Greek script, Parakeet hears it again (it is better there).
pub struct Ears {
    whisper: Option<OfflineRecognizer>,
    parakeet: Option<OfflineRecognizer>,
    omni: Option<OfflineRecognizer>,
    /// The language chosen ("" = found by itself).
    lang: String,
}

pub struct Heard {
    pub text: String,
    pub lang: String,
}

fn whisper(models: &Path, lang: &str) -> Result<OfflineRecognizer, String> {
    let mut c = OfflineRecognizerConfig::default();
    c.model_config.whisper.encoder = Some(path(models, "whisper", "encoder.onnx"));
    c.model_config.whisper.decoder = Some(path(models, "whisper", "decoder.onnx"));
    c.model_config.whisper.language = Some(lang.to_string());
    c.model_config.whisper.task = Some("transcribe".into());
    c.model_config.whisper.tail_paddings = -1;
    c.model_config.tokens = Some(path(models, "whisper", "tokens.txt"));
    c.model_config.num_threads = threads();
    c.decoding_method = Some("greedy_search".into());
    OfflineRecognizer::create(&c).ok_or_else(|| "the listening model did not load".into())
}

fn parakeet(models: &Path) -> Result<OfflineRecognizer, String> {
    let d = crate::models::PARAKEET.dir;
    let mut c = OfflineRecognizerConfig::default();
    c.model_config.transducer.encoder = Some(path(models, d, "encoder.onnx"));
    c.model_config.transducer.decoder = Some(path(models, d, "decoder.onnx"));
    c.model_config.transducer.joiner = Some(path(models, d, "joiner.onnx"));
    c.model_config.tokens = Some(path(models, d, "tokens.txt"));
    c.model_config.model_type = Some("nemo_transducer".into());
    c.model_config.num_threads = threads();
    c.decoding_method = Some("greedy_search".into());
    OfflineRecognizer::create(&c)
        .ok_or_else(|| "the extended listener (Parakeet) did not load".into())
}

fn omni(models: &Path) -> Result<OfflineRecognizer, String> {
    let d = crate::models::OMNI.dir;
    let mut c = OfflineRecognizerConfig::default();
    c.model_config.omnilingual.model = Some(path(models, d, "model.onnx"));
    c.model_config.tokens = Some(path(models, d, "tokens.txt"));
    c.model_config.num_threads = threads();
    c.decoding_method = Some("greedy_search".into());
    OfflineRecognizer::create(&c)
        .ok_or_else(|| "the extended listener (Omnilingual) did not load".into())
}

fn decode(r: &OfflineRecognizer, samples: &[f32]) -> (String, String) {
    let s = r.create_stream();
    s.accept_waveform(RATE, samples);
    r.decode(&s);
    let res = s.get_result();
    (
        res.as_ref()
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default(),
        res.map(|r| {
            r.lang
                .trim_matches(|c| c == '<' || c == '>' || c == '|')
                .to_string()
        })
        .unwrap_or_default(),
    )
}

/// The script most of the letters are in, as a language guess where one script means one language here ("bn" for
/// Bengali); "latin", "cyrillic", "greek" for the scripts Parakeet reads; "" when unknown.
pub fn script_of(text: &str) -> &'static str {
    let mut counts = [0usize; 8];
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        let i = match c as u32 {
            0x41..=0x24F => 0,
            0x400..=0x4FF => 1,
            0x370..=0x3FF => 2,
            0x980..=0x9FF => 3,
            0x900..=0x97F => 4,
            0x600..=0x6FF => 5,
            0x3040..=0x30FF | 0x4E00..=0x9FFF => 6,
            _ => 7,
        };
        counts[i] += 1;
    }
    let (best, n) = counts.iter().enumerate().max_by_key(|(_, n)| **n).unwrap();
    if *n == 0 {
        return "";
    }
    ["latin", "cyrillic", "greek", "bn", "hi", "ar", "ja", ""][best]
}

impl Ears {
    /// `lang` is a language code ("en", "bn", ...) or empty to let it find the language.
    pub fn new(models: &Path, lang: &str, extended: bool) -> Result<Ears, String> {
        let mut e = Ears {
            whisper: None,
            parakeet: None,
            omni: None,
            lang: lang.to_string(),
        };
        if !extended {
            e.whisper = Some(whisper(models, lang)?);
            return Ok(e);
        }
        for item in crate::models::extended_items(lang) {
            if item.dir == crate::models::PARAKEET.dir {
                e.parakeet = Some(parakeet(models)?);
            } else {
                e.omni = Some(omni(models)?);
            }
        }
        Ok(e)
    }

    pub fn hear(&self, samples: &[f32]) -> Heard {
        if let Some(w) = &self.whisper {
            let (text, lang) = decode(w, samples);
            return Heard { text, lang };
        }
        match (&self.parakeet, &self.omni) {
            (Some(p), None) => Heard {
                text: decode(p, samples).0,
                lang: self.lang.clone(),
            },
            (None, Some(o)) => Heard {
                text: decode(o, samples).0,
                lang: self.lang.clone(),
            },
            (Some(p), Some(o)) => {
                let (text, _) = decode(o, samples);
                let script = script_of(&text);
                if matches!(script, "latin" | "cyrillic" | "greek") {
                    let (better, _) = decode(p, samples);
                    if !better.is_empty() {
                        return Heard {
                            text: better,
                            lang: String::new(),
                        };
                    }
                }
                let lang = if matches!(script, "latin" | "cyrillic" | "greek") {
                    ""
                } else {
                    script
                };
                Heard {
                    text,
                    lang: lang.to_string(),
                }
            }
            (None, None) => Heard {
                text: String::new(),
                lang: String::new(),
            },
        }
    }

    /// The start of a piece as each loaded listener writes it, Parakeet first: the wake check tries them all. With the
    /// language found by itself Omnilingual alone mixed scripts in the name for the owner's voice ("e جagna",
    /// 2026-12-01) while Parakeet wrote "Hey Jagner".
    pub fn hear_each(&self, samples: &[f32]) -> Vec<Heard> {
        let mut all = Vec::new();
        for r in [&self.parakeet, &self.omni, &self.whisper]
            .into_iter()
            .flatten()
        {
            let (text, lang) = decode(r, samples);
            all.push(Heard {
                text,
                lang: if lang.is_empty() {
                    self.lang.clone()
                } else {
                    lang
                },
            });
        }
        all
    }
}

/// Whisper writes these for noise, breathing or silence; they are not something the user said.
/// What was heard without Whisper's sound tags ("[BLANK_AUDIO]", "[MUSIC]", "(speaking in foreign language)"), also a
/// tag cut off at the end ("... to me. [BLANK_AUDIO"): they are not the user's words (owner, 2026-12-01: a tag went
/// to the model, which then said it heard blank audio).
pub fn without_tags(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn is_noise(text: &str) -> bool {
    let t: String = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let t = t.trim();
    t.is_empty()
        || matches!(
            t,
            "thank you"
                | "thanks for watching"
                | "thank you for watching"
                | "you"
                | "bye"
                | "the end"
                | "so"
                | "um"
                | "uh"
                | "hmm"
                | "music"
                | "applause"
                | "silence"
        )
        || text.trim().starts_with('[') && text.trim().ends_with(']')
        || text.trim().starts_with('(') && text.trim().ends_with(')')
}

pub struct Mouth {
    tts: OfflineTts,
}

impl Mouth {
    pub fn new(models: &Path) -> Result<Mouth, String> {
        let c = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                supertonic: OfflineTtsSupertonicModelConfig {
                    duration_predictor: Some(path(models, "tts", "duration_predictor.onnx")),
                    text_encoder: Some(path(models, "tts", "text_encoder.onnx")),
                    vector_estimator: Some(path(models, "tts", "vector_estimator.onnx")),
                    vocoder: Some(path(models, "tts", "vocoder.onnx")),
                    tts_json: Some(path(models, "tts", "tts.json")),
                    unicode_indexer: Some(path(models, "tts", "unicode_indexer.bin")),
                    voice_style: Some(path(models, "tts", "voice.bin")),
                },
                num_threads: threads(),
                debug: false,
                ..Default::default()
            },
            ..Default::default()
        };
        let tts = OfflineTts::create(&c).ok_or("the speaking model did not load")?;
        Ok(Mouth { tts })
    }

    pub fn rate(&self) -> i32 {
        self.tts.sample_rate()
    }

    pub fn voices(&self) -> i32 {
        self.tts.num_speakers()
    }

    pub fn say(&self, text: &str, voice: i32, speed: f32, lang: &str) -> Vec<f32> {
        let mut extra = HashMap::new();
        extra.insert(
            "lang".to_string(),
            serde_json::json!(if lang.is_empty() { "en" } else { lang }),
        );
        let g = GenerationConfig {
            sid: voice,
            num_steps: 6,
            speed,
            extra: Some(extra),
            ..Default::default()
        };
        self.tts
            .generate_with_config(text, &g, None::<fn(&[f32], f32) -> bool>)
            .map(|a| a.samples().to_vec())
            .unwrap_or_default()
    }
}

/// Text cut into pieces of whole sentences, so the first one is heard while the next ones are made.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
            continue;
        }
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | ';' | '।' | '。') && cur.trim().len() > 8 {
            out.push(cur.trim().to_string());
            cur.clear();
        } else if cur.len() > 260 && ch == ',' {
            out.push(cur.trim().to_string());
            cur.clear();
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_cut_at_ends_and_lines() {
        let s = sentences("Hello there. This is a test!\nNew line here and short. Ok");
        assert_eq!(
            s,
            vec![
                "Hello there.",
                "This is a test!",
                "New line here and short.",
                "Ok"
            ]
        );
    }

    #[test]
    fn the_wake_word_is_found_in_the_ways_the_listeners_write_it() {
        // Written by Whisper, Parakeet and Omnilingual for "Hey Jagnar" (measured 2026-12-01).
        let heard = [
            "Hey Jagnar, how many files are in this project?",
            "Hey Jagner, how many files are in this project?",
            "Hey Jagnair, how many files are in this project?",
            "Hey Jagnaar how many files are in this project?",
            "Hey, Jugnar, how many files are in this project?",
            "Hick Jucknar, how many files are in this project?",
            "hay jackner how many files are in this project",
            "Hey Jackno. how many files are in this project?",
            "hay jegnar how many files are in this project",
            "pay jegnam how many files are in this project",
            "Hey Jagna, how many files are in this project?",
            "Hey, Jagma. how many files are in this project?",
            "Hey Jinar, how many files are in this project?",
            "Hey Jainar, how many files are in this project?",
            "Hey JnR, how many files are in this project?",
            "Hey J-Narm, how many files are in this project?",
            "ha jinr how many files are in this project",
            "h jinar how many files are in this project",
            "HJNAR how many files are in this project",
            "Hey Jag Nar, how many files are in this project?",
            "hey jag nar how many files are in this project",
            "Heyja Ignar how many files are in this project",
            "Hey J Ignar, how many files are in this project?",
            "hayjagnar how many files are in this project",
            "hejagnar how many files are in this project",
            "Jagnar how many files are in this project",
            "Jangar how many files are in this project",
            "Janger how many files are in this project",
            "Jaguar how many files are in this project",
        ];
        for h in heard {
            assert_eq!(
                wake_split(h).as_deref().map(|r| r.trim_end_matches('?')),
                Some("how many files are in this project"),
                "{h}"
            );
        }
        // The owner's own voice from the chair (2026-12-01), as Parakeet, Whisper and Omnilingual wrote it; Omnilingual
        // mixes scripts inside the name.
        let owner = [
            "The Jackner.",
            "A Jagler.",
            "The Jaggler.",
            "A Jagner.",
            "Hey, Jagna.",
            "Diagnos?",
            "Gagner?",
            "Daglan.",
            "Jagler?",
            "Dagner.",
            "Hey, Dangler.",
            "Hey Jagner?",
            "A Jagna.",
            "We Jadna",
            "a Jagdna",
            "rejegnar",
            "he jacgner",
            "mijagna",
            "e جagna",
            "hey jackna",
            "hey جack la",
            "जakनa",
            "e jackmer",
            "mi جagna",
            "جاجنار",
            "heজiagnar",
            "hejeagna",
            "hey jaglar",
            "हey جakनa",
            "e جek nar",
            "جیکنر",
            "है जैग ना",
            "hey jacknar",
            "he jag nak",
            "vey jagd na",
        ];
        for h in owner {
            assert_eq!(wake_split(h).as_deref(), Some(""), "{h}");
        }
        assert_eq!(wake_split("Hey Jagnar.").as_deref(), Some(""));
        assert_eq!(
            wake_split("Hey Jagnar. I want to brief you.").as_deref(),
            Some("I want to brief you.")
        );
        // Bangla, written in Bengali script.
        assert_eq!(
            wake_split("হেই জাগনার, কয়টা ফাইল আছে").as_deref(),
            Some("কয়টা ফাইল আছে")
        );
        assert_eq!(wake_split("হে জ্যাগনার").as_deref(), Some(""));
        assert_eq!(wake_split("এই জগনার").as_deref(), Some(""));
    }

    #[test]
    fn other_words_do_not_wake_it() {
        assert_eq!(wake_split("Hey John, open the project."), None);
        assert_eq!(wake_split("Hey Jane, open my project."), None);
        assert_eq!(wake_split("Hey junior"), None);
        assert_eq!(wake_split("Hey Johnny"), None);
        assert_eq!(wake_split("Hey Jack, open the file"), None);
        assert_eq!(wake_split("Hey Jack and Nora"), None);
        assert_eq!(wake_split("Jam"), None);
        assert_eq!(wake_split("Join the call"), None);
        assert_eq!(wake_split("Jungle"), None);
        assert_eq!(wake_split("Hey Ginger"), None);
        assert_eq!(wake_split("Hey danger"), None);
        assert_eq!(wake_split("Hey Jack"), None);
        assert_eq!(wake_split("They diagnose the bug"), None);
        assert_eq!(wake_split("Diagnose this error"), None);
        assert_eq!(wake_split("We decline"), None);
        assert_eq!(wake_split("The jacket is blue"), None);
        assert_eq!(wake_split("A jigsaw"), None);
        assert_eq!(wake_split("The dignity"), None);
        assert_eq!(wake_split("হেই জন"), None);
        assert_eq!(wake_split("Hey Costco, open my project."), None);
        assert_eq!(wake_split("Hey Pascal, open the project."), None);
        assert_eq!(wake_split("Hey, Taro"), None);
        assert_eq!(wake_split("Hey Canvas"), None);
        assert_eq!(wake_split("Hey can you see this"), None);
        assert_eq!(wake_split("Cast the vote"), None);
        assert_eq!(wake_split("Please open the project"), None);
        assert_eq!(wake_split("He gave a talk"), None);
        assert_eq!(wake_split("heaven is near"), None);
        assert_eq!(wake_split("Pay the cask now"), None);
        assert_eq!(wake_split("হেই কেমন আছো"), None);
        assert_eq!(wake_split(""), None);
    }

    #[test]
    fn taught_spellings_wake_only_when_said_alone() {
        assert_eq!(spelling_of("Hey, Cask Oh?").as_deref(), Some("caskoh"));
        assert_eq!(spelling_of("Hey, Tasko.").as_deref(), Some("tasko"));
        assert_eq!(spelling_of("Tasko"), None);
        assert_eq!(spelling_of("Hey"), None);
        let taught = vec!["tasko".to_string(), "caskoh".to_string()];
        assert!(taught_wake("Hey, Tasko.", &taught));
        assert!(taught_wake("Hey Cask Oh", &taught));
        assert!(taught_wake("Hey, cask of", &taught));
        assert!(!taught_wake("Hey, Tasko, open this file", &taught));
        assert!(!taught_wake("tasko", &taught));
        assert!(!taught_wake("Hey Carlos", &taught));
    }

    #[test]
    fn sound_tags_are_taken_out() {
        assert_eq!(
            without_tags("You are not listening to me. [BLANK_AUDIO"),
            "You are not listening to me."
        );
        assert_eq!(
            without_tags("[MUSIC] Play it again (laughs) now"),
            "Play it again now"
        );
        assert_eq!(without_tags("(speaking in foreign language)"), "");
        assert_eq!(without_tags("Plain words."), "Plain words.");
    }

    #[test]
    fn whisper_noise_is_not_speech() {
        assert!(is_noise(" Thank you."));
        assert!(is_noise("[BLANK_AUDIO]"));
        assert!(is_noise("(music)"));
        assert!(!is_noise("How many files are in this project?"));
    }
}
