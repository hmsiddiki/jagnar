//! The big models held only while they are used (M1, docs/PLAN-O4.md): the listener (Parakeet alone is ~650 MB of
//! RAM) and the speaking voice (~140 MB) load when they are first needed (the wake word, something to say) and are
//! let go after a quiet while; waiting for the name holds only the small parts (spotter, speech detection, noise
//! cleaning). Owner, 2026-12-01: the helper held 1.1-1.5 GB while only waiting.

use crate::engine::{Ears, Mouth};
use crate::run::emit;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the big models stay after their last use, so a follow-up is answered at once.
pub fn warm_for() -> Duration {
    let secs = std::env::var("JAGNAR_VOICE_WARM_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600);
    Duration::from_secs(secs)
}

pub struct WarmEars {
    models: PathBuf,
    lang: String,
    extended: bool,
    ears: Option<Ears>,
    used: Instant,
    /// The last load error, said once.
    failed: String,
}

impl WarmEars {
    pub fn new(models: &Path, lang: &str, extended: bool) -> WarmEars {
        WarmEars {
            models: models.to_path_buf(),
            lang: lang.to_string(),
            extended,
            ears: None,
            used: Instant::now(),
            failed: String::new(),
        }
    }

    /// The listener when it is in memory (not loaded for this). Not counted as use: the wake check runs on every bit
    /// of speech in the room, and counting it kept the listener (~650-930 MB) in memory forever wherever people talk
    /// (RAM, 2026-12-06: 1.6 GB held after hours of waiting). Only a talk (`get`) keeps it warm.
    pub fn loaded(&self) -> Option<&Ears> {
        self.ears.as_ref()
    }

    /// The listener, loaded now when it is not in memory (the audio that comes meanwhile waits in the queue).
    pub fn get(&mut self) -> Option<&Ears> {
        if self.ears.is_none() {
            let t = Instant::now();
            match Ears::new(&self.models, &self.lang, self.extended) {
                Ok(e) => {
                    emit(
                        json!({"ev": "loaded", "what": "listener", "ms": t.elapsed().as_millis() as u64}),
                    );
                    self.failed.clear();
                    self.ears = Some(e);
                }
                Err(e) => {
                    if e != self.failed {
                        emit(json!({"ev": "error", "msg": e}));
                        self.failed = e;
                    }
                    return None;
                }
            }
        }
        self.used = Instant::now();
        self.ears.as_ref()
    }

    pub fn is_loaded(&self) -> bool {
        self.ears.is_some()
    }

    /// Another language or listener chosen: the one in memory goes, the new one loads when needed.
    pub fn change(&mut self, lang: &str, extended: bool) {
        if lang != self.lang || extended != self.extended {
            self.lang = lang.to_string();
            self.extended = extended;
            self.ears = None;
            self.failed.clear();
        }
    }

    /// Let it go after the quiet while.
    pub fn rest(&mut self, after: Duration) {
        if self.ears.is_some() && self.used.elapsed() >= after {
            self.ears = None;
            emit(json!({"ev": "unloaded", "what": "listener"}));
        }
    }
}

pub struct WarmMouth {
    models: PathBuf,
    mouth: Option<Mouth>,
    used: Instant,
    /// Its sample rate and number of voices, read once at the start.
    pub rate: i32,
    pub voices: i32,
}

impl WarmMouth {
    /// Loads the voice once to learn its rate and voices, then lets it go until something is said.
    pub fn new(models: &Path) -> Result<WarmMouth, String> {
        let m = Mouth::new(models)?;
        Ok(WarmMouth {
            models: models.to_path_buf(),
            rate: m.rate(),
            voices: m.voices(),
            mouth: None,
            used: Instant::now(),
        })
    }

    /// Only listening: no voice model is there, so nothing is loaded; the chime plays at this rate.
    pub fn silent(models: &Path) -> WarmMouth {
        WarmMouth {
            models: models.to_path_buf(),
            rate: 44_100,
            voices: 0,
            mouth: None,
            used: Instant::now(),
        }
    }

    pub fn get(&mut self) -> Option<&Mouth> {
        if self.mouth.is_none() {
            match Mouth::new(&self.models) {
                Ok(m) => self.mouth = Some(m),
                Err(e) => {
                    emit(json!({"ev": "error", "msg": e}));
                    return None;
                }
            }
        }
        self.used = Instant::now();
        self.mouth.as_ref()
    }

    pub fn rest(&mut self, after: Duration) {
        if self.mouth.is_some() && self.used.elapsed() >= after {
            self.mouth = None;
            emit(json!({"ev": "unloaded", "what": "voice"}));
        }
    }
}
