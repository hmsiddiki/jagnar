//! S5: what was said, matched by meaning against short descriptions of what Jagnar can do at once (stop, go on,
//! read replies aloud, open a part of the app, ...), on this computer and in any language. A small sentence model
//! (multilingual-e5-small, int8) turns each sentence into a vector; the closest description wins when it is clearly
//! closer than every other one and than the examples of other talk ("none" below). Not sure = the window asks the
//! fast model as before. The model is loaded on the first match of a talk and dropped when the talk ends.
//!
//! The engine is the ONNX Runtime already inside this helper (linked by sherpa-onnx), so no second copy is shipped.

use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::path::Path;
use tokenizers::Tokenizer;

pub const MODEL: &str = "model_quantized.onnx";
pub const TOKENIZER: &str = "tokenizer.json";
/// How close what was said must be to a choice, and how much closer than the next one, to be sure (measured on
/// sentences in English and Bangla, see the tests in the S5 notes). Keep listening uses stricter numbers: talk not
/// meant for Jagnar must not stop it or open things.
pub const MIN: f32 = 0.88;
pub const GAP: f32 = 0.03;
/// The model goes after this long without a question (it is loaded again on the next talk).
const IDLE_SECS: u64 = 90;
/// Longest sentence looked at, in pieces (the model takes 512; voice sentences are short).
const MAX_TOKENS: usize = 128;

pub struct Meaning {
    tok: Tokenizer,
    session: Session,
    /// Descriptions do not change within a talk: each is turned into a vector once.
    cache: HashMap<String, Vec<f32>>,
    type_ids: bool,
}

/// One thing that can be done, with one or more ways of saying it.
#[derive(serde::Deserialize, Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub says: Vec<String>,
}

#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct Matched {
    /// The choice that won, or "" when not sure.
    pub id: String,
    pub score: f32,
    /// The best other choice (or "none" talk), to see how clear the win was.
    pub next: String,
    pub next_score: f32,
}

impl Meaning {
    pub fn load(models: &Path) -> Result<Meaning, String> {
        if !crate::models::meaning_ready(models) {
            return Err("the model for deciding on this computer is not fetched".into());
        }
        let dir = models.join(crate::models::MEANING.dir);
        let tok = Tokenizer::from_file(
            models
                .join(crate::models::MEANING_WORDS.dir)
                .join(TOKENIZER),
        )
        .map_err(|e| format!("meaning tokenizer: {e}"))?;
        let env = ort::environment::init()
            .with_name("jagnar-meaning")
            .build()
            .map_err(|e| format!("meaning engine: {e}"))?;
        let session = Session::builder(&env)
            .and_then(|b| b.with_intra_threads(2).map_err(Into::into))
            .and_then(|mut b| b.commit_from_file(dir.join(MODEL)))
            .map_err(|e| format!("meaning model: {e}"))?;
        let type_ids = session
            .inputs()
            .iter()
            .any(|i| i.name() == "token_type_ids");
        Ok(Meaning {
            tok,
            session,
            cache: HashMap::new(),
            type_ids,
        })
    }

    /// The sentence as a vector of length one (e5: "query: " in front, the mean of the last layer).
    pub fn embed(&mut self, text: &str) -> Result<Vec<f32>, String> {
        let key = text.trim().to_lowercase();
        if let Some(v) = self.cache.get(&key) {
            return Ok(v.clone());
        }
        let enc = self
            .tok
            .encode(format!("query: {key}"), true)
            .map_err(|e| format!("meaning: {e}"))?;
        let mut ids: Vec<i64> = enc.get_ids().iter().map(|&i| i as i64).collect();
        if ids.len() > MAX_TOKENS {
            // Keep the end marker.
            let last = *ids.last().unwrap_or(&2);
            ids.truncate(MAX_TOKENS - 1);
            ids.push(last);
        }
        let n = ids.len();
        let mask = vec![1i64; n];
        let ids_t = Tensor::from_array(([1usize, n], ids)).map_err(|e| e.to_string())?;
        let mask_t = Tensor::from_array(([1usize, n], mask)).map_err(|e| e.to_string())?;
        let out = if self.type_ids {
            let tt = Tensor::from_array(([1usize, n], vec![0i64; n])).map_err(|e| e.to_string())?;
            self.session.run(ort::inputs!["input_ids" => ids_t, "attention_mask" => mask_t, "token_type_ids" => tt])
        } else {
            self.session.run(ort::inputs!["input_ids" => ids_t, "attention_mask" => mask_t])
        }
        .map_err(|e| format!("meaning run: {e}"))?;
        let (shape, data) = out[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let dim = *shape.last().ok_or("meaning: empty output")? as usize;
        let mut v = vec![0f32; dim];
        for t in 0..n {
            for (j, x) in v.iter_mut().enumerate() {
                *x += data[t * dim + j];
            }
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        for x in &mut v {
            *x /= norm;
        }
        self.cache.insert(key, v.clone());
        Ok(v)
    }

    /// The closest choice to what was said. `min` is how close it must be, `gap` how much closer than the next one
    /// (a choice with the id "none" holds examples of other talk: questions, work for the agent; it never wins).
    pub fn best(
        &mut self,
        text: &str,
        choices: &[Choice],
        min: f32,
        gap: f32,
    ) -> Result<Matched, String> {
        Ok(decide(self.scores(text, choices)?, min, gap))
    }

    /// Each choice's closeness to what was said (its closest way of saying it).
    pub fn scores(&mut self, text: &str, choices: &[Choice]) -> Result<Vec<(String, f32)>, String> {
        let said = self.embed(text)?;
        let mut scored: Vec<(String, f32)> = Vec::new();
        for c in choices {
            let mut top = f32::MIN;
            for s in &c.says {
                let v = self.embed(s)?;
                top = top.max(dot(&said, &v));
            }
            if let Some(e) = scored.iter_mut().find(|(id, _)| *id == c.id) {
                e.1 = e.1.max(top);
            } else {
                scored.push((c.id.clone(), top));
            }
        }
        Ok(scored)
    }
}

/// A question for the worker.
pub enum Ask {
    /// Turn the choices into vectors now (while the user is still talking), so the match itself is quick.
    Warm(Vec<Choice>),
    Match {
        id: String,
        text: String,
        choices: Vec<Choice>,
        min: f32,
        gap: f32,
    },
}

/// The worker: its own thread, so the sound loop never waits for it. Answers {"ev":"meaning","id",...} lines.
pub fn spawn(models: std::path::PathBuf) -> std::sync::mpsc::Sender<Ask> {
    let (tx, rx) = std::sync::mpsc::channel::<Ask>();
    std::thread::spawn(move || {
        let mut m: Option<Meaning> = None;
        let mut failed = String::new();
        loop {
            let ask = match rx.recv_timeout(std::time::Duration::from_secs(IDLE_SECS)) {
                Ok(a) => a,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Quiet a while: give the memory back.
                    m = None;
                    failed.clear();
                    continue;
                }
                Err(_) => return,
            };
            if m.is_none() && failed.is_empty() {
                match Meaning::load(&models) {
                    Ok(x) => m = Some(x),
                    Err(e) => failed = e,
                }
            }
            let started = std::time::Instant::now();
            match ask {
                Ask::Warm(choices) => {
                    if let Some(m) = m.as_mut() {
                        for c in &choices {
                            for s in &c.says {
                                let _ = m.embed(s);
                            }
                        }
                    }
                }
                Ask::Match {
                    id,
                    text,
                    choices,
                    min,
                    gap,
                } => {
                    let r = match m.as_mut() {
                        Some(m) => m.best(&text, &choices, min, gap),
                        None => Err(failed.clone()),
                    };
                    let ms = started.elapsed().as_millis() as u64;
                    crate::run::emit(match r {
                        Ok(x) => {
                            serde_json::json!({"ev": "meaning", "id": id, "pick": x.id, "score": x.score,
                            "next": x.next, "next_score": x.next_score, "ms": ms})
                        }
                        Err(e) => {
                            serde_json::json!({"ev": "meaning", "id": id, "pick": "", "error": e, "ms": ms})
                        }
                    });
                }
            }
        }
    });
    tx
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Sure only when the best is close enough, is not "none", and is clearly ahead of the next best.
pub fn decide(mut scored: Vec<(String, f32)>, min: f32, gap: f32) -> Matched {
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (id, score) = scored.first().cloned().unwrap_or_default();
    let (next, next_score) = scored.get(1).cloned().unwrap_or_default();
    let sure = id != "none" && !id.is_empty() && score >= min && score - next_score >= gap;
    Matched {
        id: if sure { id } else { String::new() },
        score,
        next,
        next_score,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[(&str, f32)]) -> Vec<(String, f32)> {
        v.iter().map(|(a, b)| (a.to_string(), *b)).collect()
    }

    #[test]
    fn a_clear_close_win_is_sure() {
        let m = decide(
            s(&[("end", 0.93), ("go_on", 0.84), ("none", 0.85)]),
            0.88,
            0.04,
        );
        assert_eq!(m.id, "end");
    }

    #[test]
    fn other_talk_or_a_near_tie_is_not_sure() {
        assert_eq!(
            decide(s(&[("none", 0.95), ("end", 0.90)]), 0.88, 0.04).id,
            ""
        );
        assert_eq!(
            decide(s(&[("end", 0.92), ("go_on", 0.90)]), 0.88, 0.04).id,
            ""
        );
        assert_eq!(
            decide(s(&[("end", 0.85), ("go_on", 0.70)]), 0.88, 0.04).id,
            ""
        );
        assert_eq!(decide(vec![], 0.88, 0.04).id, "");
    }
}
