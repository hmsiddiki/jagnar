//! The wake word heard by its sounds (W1, docs/PLAN-O4.md "Wake names"): a small keyword spotter compares a piece of
//! speech with the sound pieces of "Hey Jagnar" (and the ways the owner says it) and of the user's own calling name.
//! Written words snap a new name to known ones (Exactly, Jacob, Jaguar); the spotter does not write words at all.
//! Measured 2026-12-01 on the owner's kept tries: with the text match, 26 of 33 woke (text match alone 21), and the
//! ordinary speech it woke on was nearly all the owner saying the name.

use crate::audio::RATE;
use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OnlineModelConfig, OnlineTransducerModelConfig,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// "Hey Jagnar" as the owner's voice was written by the listeners (2026-12-01); each is a way the name can sound.
const JAGNAR: &[&str] = &[
    "HEY JAGNAR",
    "HEY JAGNER",
    "HEY JAGLER",
    "HEY JACKNAR",
    "HEY JACKNER",
    "HEY JAGNA",
    "A JAGNER",
    "JAGNAR",
    "JAGNER",
    "JAGLER",
    "JACKNER",
    "JAGNA",
];

/// How strongly the names are favoured and how sure it must be (tried on the owner's tries and ordinary speech).
const SCORE: f32 = 4.0;
const THRESHOLD: f32 = 0.1;

/// Short words that stop it while it speaks.
const STOP_WORDS: &[&str] = &[
    "STOP",
    "WAIT",
    "HOLD ON",
    "HANG ON",
    "ENOUGH",
    "OKAY STOP",
    "JAGNAR STOP",
];

pub struct Spotter {
    kws: KeywordSpotter,
}

impl Spotter {
    /// The spotter for "Hey Jagnar" and, when given, the user's own calling name (letters A-Z only; a name it cannot
    /// split into its sound pieces is left out and said so).
    pub fn new(models: &Path, own_name: &str) -> Result<(Spotter, Option<String>), String> {
        Spotter::build(models, own_name, &[])
    }

    /// While it speaks: the names and the short words that stop it at once ("stop", "wait"), found in about 0.3 s,
    /// where telling the user's voice from its own needs about a second of speech (owner, 2026-12-01: a short word
    /// did not stop it).
    pub fn stopper(models: &Path, own_name: &str) -> Result<Spotter, String> {
        Spotter::build(models, own_name, STOP_WORDS).map(|(s, _)| s)
    }

    fn build(
        models: &Path,
        own_name: &str,
        extra: &[&str],
    ) -> Result<(Spotter, Option<String>), String> {
        let dir = models.join("kws");
        let p = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let tokens = std::fs::read_to_string(dir.join("tokens.txt"))
            .map_err(|e| format!("kws tokens: {e}"))?;
        let vocab: HashSet<String> = tokens
            .lines()
            .filter_map(|l| l.split_whitespace().next().map(String::from))
            .collect();
        let scores = scores(
            &std::fs::read(dir.join("bpe.model")).map_err(|e| format!("kws bpe.model: {e}"))?,
        );
        let mut lines: Vec<String> = JAGNAR
            .iter()
            .filter_map(|k| pieces(k, &vocab, &scores).map(|p| format!("{p} @jagnar")))
            .collect();
        lines.extend(
            extra
                .iter()
                .filter_map(|k| pieces(k, &vocab, &scores).map(|p| format!("{p} @stop"))),
        );
        let mut problem = None;
        let name: String = own_name
            .trim()
            .to_uppercase()
            .chars()
            .filter(|c| c.is_ascii_alphabetic() || *c == ' ')
            .collect();
        if !name.trim().is_empty() {
            match (
                pieces(&format!("HEY {name}"), &vocab, &scores),
                pieces(&name, &vocab, &scores),
            ) {
                (Some(a), Some(b)) => {
                    lines.push(format!("{a} @own"));
                    lines.push(format!("{b} @own"));
                }
                _ => {
                    problem = Some(format!(
                        "The name {own_name:?} cannot be listened for; use English letters."
                    ))
                }
            }
        } else if !own_name.trim().is_empty() {
            problem = Some(format!(
                "The name {own_name:?} cannot be listened for; use English letters."
            ));
        }
        let c = KeywordSpotterConfig {
            model_config: OnlineModelConfig {
                transducer: OnlineTransducerModelConfig {
                    encoder: p("encoder.onnx"),
                    decoder: p("decoder.onnx"),
                    joiner: p("joiner.onnx"),
                },
                tokens: p("tokens.txt"),
                num_threads: 1,
                ..Default::default()
            },
            keywords_score: SCORE,
            keywords_threshold: THRESHOLD,
            keywords_buf: Some(lines.join("\n")),
            ..Default::default()
        };
        let kws = KeywordSpotter::create(&c).ok_or("the wake word spotter did not start")?;
        Ok((Spotter { kws }, problem))
    }

    /// Whether the name is in this piece of speech; when it is, where it ends (in samples from the piece's start).
    pub fn find(&self, piece: &[f32]) -> Option<usize> {
        let pad = (RATE / 2) as usize;
        let st = self.kws.create_stream();
        st.accept_waveform(RATE as i32, &vec![0.0; pad]);
        st.accept_waveform(RATE as i32, piece);
        st.accept_waveform(RATE as i32, &vec![0.0; pad]);
        st.input_finished();
        while self.kws.is_ready(&st) {
            self.kws.decode(&st);
            if let Some(r) = self.kws.get_result(&st)
                && !r.keyword.is_empty()
            {
                // The last sound piece starts at its time; the name ends a little after it.
                let last = r.timestamps.last().copied().unwrap_or(r.start_time) + 0.08;
                let end = ((last * RATE as f32) as usize).saturating_sub(pad);
                return Some(end.min(piece.len()));
            }
        }
        None
    }
}

/// The merge scores of the model's pieces, from its bpe.model (a protobuf: field 1 = a piece; inside it field 1 = the
/// text, field 2 = the score).
fn scores(b: &[u8]) -> HashMap<String, f32> {
    fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
        let mut v = 0u64;
        let mut s = 0;
        loop {
            let x = *b.get(*i)?;
            *i += 1;
            v |= ((x & 0x7f) as u64) << s;
            if x < 0x80 {
                return Some(v);
            }
            s += 7;
            if s > 63 {
                return None;
            }
        }
    }
    fn skip(b: &[u8], i: &mut usize, kind: u64) -> Option<()> {
        match kind {
            0 => {
                varint(b, i)?;
            }
            1 => *i += 8,
            2 => {
                let l = varint(b, i)? as usize;
                *i += l;
            }
            5 => *i += 4,
            _ => return None,
        }
        Some(())
    }
    let mut out = HashMap::new();
    let mut i = 0;
    while i < b.len() {
        let Some(tag) = varint(b, &mut i) else { break };
        if tag >> 3 == 1 && tag & 7 == 2 {
            let Some(len) = varint(b, &mut i) else { break };
            let Some(m) = b.get(i..i + len as usize) else {
                break;
            };
            let (mut j, mut text, mut score) = (0, String::new(), 0f32);
            while j < m.len() {
                let Some(t) = varint(m, &mut j) else { break };
                match (t >> 3, t & 7) {
                    (1, 2) => {
                        let Some(l) = varint(m, &mut j) else { break };
                        let Some(s) = m.get(j..j + l as usize) else {
                            break;
                        };
                        text = String::from_utf8_lossy(s).into_owned();
                        j += l as usize;
                    }
                    (2, 5) => {
                        let Some(s) = m.get(j..j + 4) else { break };
                        score = f32::from_le_bytes(s.try_into().unwrap_or([0; 4]));
                        j += 4;
                    }
                    (_, k) => {
                        if skip(m, &mut j, k).is_none() {
                            break;
                        }
                    }
                }
            }
            out.insert(text, score);
            i += len as usize;
        } else if skip(b, &mut i, tag & 7).is_none() {
            break;
        }
    }
    out
}

/// A name in the model's sound pieces, cut the way the model was trained (sentencepiece unigram: of all ways to cut a
/// word into known pieces, the one with the best total score): "LIGHT UP" -> "▁ L IGHT ▁UP".
fn pieces(text: &str, vocab: &HashSet<String>, scores: &HashMap<String, f32>) -> Option<String> {
    let mut out = Vec::new();
    for word in text.to_uppercase().split_whitespace() {
        let chars: Vec<char> = format!("▁{word}").chars().collect();
        let n = chars.len();
        let mut best: Vec<Option<(f32, usize)>> = vec![None; n + 1];
        best[0] = Some((0.0, 0));
        for end in 1..=n {
            for st in 0..end {
                let Some((s0, _)) = best[st] else { continue };
                let piece: String = chars[st..end].iter().collect();
                if !vocab.contains(&piece) {
                    continue;
                }
                let s = s0 + scores.get(&piece).copied().unwrap_or(-20.0);
                if best[end].is_none_or(|(b, _)| s > b) {
                    best[end] = Some((s, st));
                }
            }
        }
        best[n]?;
        let mut parts = Vec::new();
        let mut end = n;
        while end > 0 {
            let (_, st) = best[end]?;
            parts.push(chars[st..end].iter().collect::<String>());
            end = st;
        }
        parts.reverse();
        out.extend(parts);
    }
    Some(out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces as the model's own keyword files cut them (sherpa-onnx gigaspeech kws test_keywords.txt), on a
    /// small vocabulary with the model's scores for these pieces.
    #[test]
    fn names_are_cut_like_the_model_cuts_them() {
        let models = std::env::var("JAGNAR_KWS_DIR");
        let Ok(dir) = models else { return };
        let dir = Path::new(&dir);
        let vocab: HashSet<String> = std::fs::read_to_string(dir.join("tokens.txt"))
            .unwrap()
            .lines()
            .filter_map(|l| l.split_whitespace().next().map(String::from))
            .collect();
        let sc = scores(&std::fs::read(dir.join("bpe.model")).unwrap());
        assert_eq!(
            pieces("LIGHT UP", &vocab, &sc).as_deref(),
            Some("▁ L IGHT ▁UP")
        );
        assert_eq!(
            pieces("LOVELY CHILD", &vocab, &sc).as_deref(),
            Some("▁LOVE LY ▁CHI L D")
        );
        assert_eq!(
            pieces("FOREVER", &vocab, &sc).as_deref(),
            Some("▁FOR E VER")
        );
        assert_eq!(
            pieces("HEY SIRI", &vocab, &sc).as_deref(),
            Some("▁HE Y ▁S I RI")
        );
        assert_eq!(
            pieces("HEY JAGNAR", &vocab, &sc).as_deref(),
            Some("▁HE Y ▁JA G N AR")
        );
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    /// A short stop word said while it speaks (a kept piece, JAGNAR_STOP_WAV) is found by the stop spotter.
    #[test]
    fn a_short_stop_word_is_found() {
        let (Ok(models), Ok(wav)) = (
            std::env::var("JAGNAR_MODELS"),
            std::env::var("JAGNAR_STOP_WAV"),
        ) else {
            return;
        };
        let st = Spotter::stopper(Path::new(&models), "").unwrap();
        let w = sherpa_onnx::Wave::read(&wav).unwrap();
        assert!(st.find(w.samples()).is_some());
    }
}
