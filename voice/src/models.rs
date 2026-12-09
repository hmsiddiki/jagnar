//! The voice models: which ones, where they come from, and putting them in place. Each one is fetched from Jagnar's
//! mirror on jagnar.com first and from its upstream release when the mirror does not have it; both are the very same
//! file, so one sha256 checks either. Archives are unpacked keeping only the files the helper uses, then deleted.

use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MIRROR: &str = "https://download.jagnar.com/voice/models/";
const UPSTREAM: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/";

pub struct Item {
    /// The folder it goes to under the models folder.
    pub dir: &'static str,
    /// The file name (the same on the mirror and upstream, unless `upstream` is given).
    pub file: &'static str,
    /// The upstream release tag.
    pub tag: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    /// The whole upstream address when it is not a sherpa-onnx release ("" = built from the tag).
    pub upstream: &'static str,
    /// The name a plain file is kept as ("" = its file name).
    pub save_as: &'static str,
    /// (name inside the archive, name it is kept as). Empty for a plain file kept as is.
    pub keep: &'static [(&'static str, &'static str)],
}

pub const ITEMS: &[Item] = &[
    Item {
        dir: "vad",
        file: "silero_vad_v5.onnx",
        tag: "asr-models",
        sha256: "6b99cbfd39246b6706f98ec13c7c50c6b299181f2474fa05cbc8046acc274396",
        size: 2_313_101,
        upstream: "",
        save_as: "",
        keep: &[],
    },
    Item {
        dir: "whisper",
        file: "sherpa-onnx-whisper-base.tar.bz2",
        tag: "asr-models",
        sha256: "911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de",
        size: 207_557_382,
        upstream: "",
        save_as: "",
        keep: &[
            ("base-encoder.int8.onnx", "encoder.onnx"),
            ("base-decoder.int8.onnx", "decoder.onnx"),
            ("base-tokens.txt", "tokens.txt"),
        ],
    },
    Item {
        dir: "tts",
        file: "sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2",
        tag: "tts-models",
        sha256: "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427",
        size: 128_774_318,
        upstream: "",
        save_as: "",
        keep: &[
            ("duration_predictor.int8.onnx", "duration_predictor.onnx"),
            ("text_encoder.int8.onnx", "text_encoder.onnx"),
            ("vector_estimator.int8.onnx", "vector_estimator.onnx"),
            ("vocoder.int8.onnx", "vocoder.onnx"),
            ("tts.json", "tts.json"),
            ("unicode_indexer.bin", "unicode_indexer.bin"),
            ("voice.bin", "voice.bin"),
            ("LICENSE", "LICENSE"),
        ],
    },
    // The wake word, heard by its sounds (W1): a keyword spotter, English zipformer gigaspeech 3.3M. Upstream lists
    // no digest for it; this sha256 is of the file fetched 2026-12-01.
    Item {
        dir: "kws",
        file: "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2",
        tag: "kws-models",
        sha256: "f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a",
        size: 17_626_723,
        upstream: "",
        save_as: "",
        keep: &[
            (
                "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                "encoder.onnx",
            ),
            (
                "decoder-epoch-12-avg-2-chunk-16-left-64.onnx",
                "decoder.onnx",
            ),
            (
                "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                "joiner.onnx",
            ),
            ("tokens.txt", "tokens.txt"),
            ("bpe.model", "bpe.model"),
        ],
    },
    // Voice fingerprints (B1, VoxLock): the user's voice told from the assistant's own while it speaks. wespeaker
    // CAM++ trained on VoxCeleb (many accents).
    Item {
        dir: "spk",
        file: "wespeaker_en_voxceleb_CAM++_LM.onnx",
        tag: "speaker-recongition-models",
        sha256: "231fe146b6ee64ffc39042e9953a1640fa3bd28c043ff3fcf0ea619e3aacb7ae",
        size: 29_281_639,
        upstream: "",
        save_as: "",
        keep: &[],
    },
];

/// Languages the Parakeet listener knows (NVIDIA parakeet-tdt-0.6b-v3): English and 24 European languages.
pub const PARAKEET_LANGS: &[&str] = &[
    "en", "bg", "hr", "cs", "da", "nl", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

/// The extended listener for English and the European languages: Parakeet TDT 0.6B v3 (measured 2026-12-01: the
/// best of all on English, near and far, at 0.07 of real time).
pub const PARAKEET: Item = Item {
    dir: "parakeet",
    file: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
    tag: "asr-models",
    sha256: "1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9",
    size: 487_211_443,
    upstream: "",
    save_as: "",
    keep: &[
        ("encoder.int8.onnx", "encoder.onnx"),
        ("decoder.int8.onnx", "decoder.onnx"),
        ("joiner.int8.onnx", "joiner.onnx"),
        ("tokens.txt", "tokens.txt"),
    ],
};

/// The extended listener for Bangla and every other language: Meta's Omnilingual ASR 300M (1600 languages;
/// measured 2026-12-01: good Bangla near and far at 0.10 of real time; the 1B was only a little better and 2.5
/// times slower).
pub const OMNI: Item = Item {
    dir: "omni",
    file: "sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05.tar.bz2",
    tag: "asr-models",
    sha256: "951b32409aade32bd525310bb39e9666773ba3fc611a39e817f620936d76c631",
    size: 292_313_120,
    upstream: "",
    save_as: "",
    keep: &[
        ("model.int8.onnx", "model.onnx"),
        ("tokens.txt", "tokens.txt"),
        ("LICENSE", "LICENSE"),
    ],
};

/// Strong room-noise cleaning (Settings, Voice, Clean room noise: Strong): DPDFNet, 16 kHz.
pub const DPDFNET: Item = Item {
    dir: "dpdfnet",
    file: "dpdfnet2.onnx",
    tag: "speech-enhancement-models",
    sha256: "ce35d6025fc71df0ef10d1540e1b7916837bbfe5f6896deb744508d2cad487a9",
    size: 10_249_356,
    upstream: "",
    save_as: "",
    keep: &[],
};

/// M2, hearing the user's mood (docs/PLAN-MOOD.md): SenseVoice-Small int8 2024-07-17 (picked in R1; the 2025 build
/// hears every mood as neutral). Fetched when "Hear my mood" is on; never needed for the voice to start.
pub const MOOD: Item = Item {
    dir: "mood",
    file: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2",
    tag: "asr-models",
    sha256: "7d1efa2138a65b0b488df37f8b89e3d91a60676e416f515b952358d83dfd347e",
    size: 163_002_883,
    upstream: "",
    save_as: "",
    keep: &[
        ("model.int8.onnx", "model.int8.onnx"),
        ("tokens.txt", "tokens.txt"),
        ("LICENSE", "LICENSE"),
    ],
};

/// S5, deciding simple things on this computer: multilingual-e5-small (MIT; about 100 languages, Bangla too), int8.
/// Optional: without it every sentence goes to the model as before. Upstream is pinned to one revision.
pub const MEANING: Item = Item {
    dir: "meaning",
    file: "multilingual-e5-small-int8.onnx",
    tag: "",
    sha256: "f80102d3f2a1229f387d3c81909990d8945513e347b0eab049f7de3c6f98c193",
    size: 118_308_185,
    upstream: "https://huggingface.co/Xenova/multilingual-e5-small/resolve/761b726dd34fb83930e26aab4e9ac3899aa1fa78/onnx/model_quantized.onnx",
    save_as: crate::meaning::MODEL,
    keep: &[],
};

pub const MEANING_WORDS: Item = Item {
    dir: "meaning-words",
    file: "multilingual-e5-small-tokenizer.json",
    tag: "",
    sha256: "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
    size: 17_082_730,
    upstream: "https://huggingface.co/Xenova/multilingual-e5-small/resolve/761b726dd34fb83930e26aab4e9ac3899aa1fa78/tokenizer.json",
    save_as: crate::meaning::TOKENIZER,
    keep: &[],
};

pub fn meaning_ready(models: &Path) -> bool {
    is_ready(models, &MEANING) && is_ready(models, &MEANING_WORDS)
}

/// What the user chose that decides which models are needed.
#[derive(Clone, Debug, Default)]
pub struct Want {
    pub extended: bool,
    /// The language listened for; empty = found by itself.
    pub lang: String,
    pub strong_noise: bool,
    /// S5 (fetched by "setup --meaning"; never needed for the voice to start).
    pub meaning: bool,
    /// M2, hearing the mood (fetched by "setup --mood"; never needed for the voice to start).
    pub mood: bool,
    /// Only listening (the chat's microphone with the voice off): the speech finder and the listener only.
    pub listen_only: bool,
}

pub fn is_parakeet_lang(lang: &str) -> bool {
    PARAKEET_LANGS.contains(&lang)
}

/// The extended listener's models for a language: Parakeet for its languages, Omnilingual for the others, both when
/// the language is found by itself.
pub fn extended_items(lang: &str) -> Vec<&'static Item> {
    match lang {
        "" => vec![&PARAKEET, &OMNI],
        l if is_parakeet_lang(l) => vec![&PARAKEET],
        _ => vec![&OMNI],
    }
}

/// The models only listening needs (the chat's microphone with the voice off).
pub const LISTEN_DIRS: &[&str] = &["vad", "whisper"];

/// The models the user's choices need.
pub fn items(w: &Want) -> Vec<&'static Item> {
    let mut v: Vec<&Item> = ITEMS
        .iter()
        .filter(|i| !w.listen_only || LISTEN_DIRS.contains(&i.dir))
        .collect();
    if w.extended {
        v.extend(extended_items(&w.lang));
    }
    if w.strong_noise {
        v.push(&DPDFNET);
    }
    if w.meaning {
        v.push(&MEANING);
        v.push(&MEANING_WORDS);
    }
    if w.mood {
        v.push(&MOOD);
    }
    v
}

pub fn total_size() -> u64 {
    ITEMS.iter().map(|i| i.size).sum()
}

fn done_mark(models: &Path, item: &Item) -> PathBuf {
    models.join(item.dir).join(".done")
}

pub fn is_ready(models: &Path, item: &Item) -> bool {
    fs::read_to_string(done_mark(models, item)).is_ok_and(|s| s.trim() == item.sha256)
}

pub fn all_ready(models: &Path, w: &Want) -> bool {
    items(w).iter().all(|i| is_ready(models, i))
}

pub fn path(models: &Path, dir: &str, name: &str) -> String {
    models.join(dir).join(name).to_string_lossy().into_owned()
}

/// Fetch and put in place every model that is not there yet, saying progress as JSON lines.
pub fn setup(
    models: &Path,
    mirror: &str,
    w: &Want,
    emit: &dyn Fn(serde_json::Value),
) -> Result<(), String> {
    fs::create_dir_all(models).map_err(|e| format!("cannot make {}: {e}", models.display()))?;
    // The extended listener before 2026-12-01 (Whisper small, 640 MB) is not used any more.
    let _ = fs::remove_dir_all(models.join("whisper-small"));
    let total: u64 = items(w).iter().map(|i| i.size).sum();
    let mut before: u64 = items(w)
        .iter()
        .filter(|i| is_ready(models, i))
        .map(|i| i.size)
        .sum();
    for item in items(w) {
        if is_ready(models, item) {
            continue;
        }
        let part = models.join(format!("{}.part", item.file));
        // "+" in a file name ("CAM++") is written %2B in the address, as the release pages write it.
        let name = item.file.replace('+', "%2B");
        let mirror_url = format!("{}{}", mirror.trim_end_matches('/').to_string() + "/", name);
        let upstream_url = if item.upstream.is_empty() {
            format!("{UPSTREAM}{}/{}", item.tag, name)
        } else {
            item.upstream.to_string()
        };
        let mut last_err = String::new();
        let mut got = false;
        for (from, url) in [
            ("jagnar.com", mirror_url.as_str()),
            ("upstream", upstream_url.as_str()),
        ] {
            match download(url, &part, item, |done| {
                emit(
                    json!({"ev": "setup", "file": item.dir, "from": from, "done": before + done, "total": total}),
                )
            }) {
                Ok(()) => {
                    got = true;
                    break;
                }
                Err(e) => {
                    let _ = fs::remove_file(&part);
                    last_err = format!("{from}: {e}");
                    emit(json!({"ev": "setup_note", "file": item.dir, "msg": last_err}));
                }
            }
        }
        if !got {
            // S5's model is optional: without it every sentence goes to the model, so the rest goes on.
            if item.dir == MEANING.dir || item.dir == MEANING_WORDS.dir {
                emit(
                    json!({"ev": "setup_note", "file": item.dir, "msg": format!("optional, skipped: {last_err}")}),
                );
                continue;
            }
            return Err(format!(
                "could not fetch a part of the voice; check the internet connection and try again ({last_err})"
            ));
        }
        let dest = models.join(item.dir);
        let _ = fs::remove_dir_all(&dest);
        fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        if item.keep.is_empty() {
            let keep_as = if item.save_as.is_empty() {
                item.file
            } else {
                item.save_as
            };
            fs::rename(&part, dest.join(keep_as)).map_err(|e| e.to_string())?;
        } else {
            unpack(&part, &dest, item)?;
            let _ = fs::remove_file(&part);
        }
        fs::write(done_mark(models, item), item.sha256).map_err(|e| e.to_string())?;
        before += item.size;
    }
    emit(json!({"ev": "setup_done", "total": total}));
    Ok(())
}

fn download(url: &str, part: &Path, item: &Item, progress: impl Fn(u64)) -> Result<(), String> {
    let resp = ureq::get(url).call().map_err(|e| e.to_string())?;
    let mut reader = resp.into_body().into_reader();
    let mut out = fs::File::create(part).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done: u64 = 0;
    let mut last = Instant::now();
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if done > item.size + 1024 * 1024 {
            return Err("the file is larger than expected".into());
        }
        if last.elapsed().as_millis() >= 300 {
            progress(done);
            last = Instant::now();
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != item.sha256 {
        return Err(format!("checksum does not match ({got})"));
    }
    progress(done);
    Ok(())
}

fn unpack(archive: &Path, dest: &Path, item: &Item) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(std::io::BufReader::new(file)));
    let mut kept = 0;
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .path()
            .ok()
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
            .unwrap_or_default();
        if let Some((_, keep_as)) = item.keep.iter().find(|(inside, _)| *inside == name) {
            let mut out = fs::File::create(dest.join(keep_as)).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            kept += 1;
        }
    }
    if kept != item.keep.len() {
        return Err(format!(
            "a part of the voice arrived incomplete ({kept} of {} files); try again",
            item.keep.len()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(listen_only: bool, extended: bool) -> Want {
        Want {
            extended,
            lang: "en".into(),
            strong_noise: false,
            meaning: false,
            mood: false,
            listen_only,
        }
    }

    fn dirs(w: &Want) -> Vec<&'static str> {
        items(w).iter().map(|i| i.dir).collect()
    }

    #[test]
    fn listen_only_fetches_only_the_listener() {
        assert_eq!(dirs(&want(true, false)), vec!["vad", "whisper"]);
        let size: u64 = items(&want(true, false)).iter().map(|i| i.size).sum();
        assert!(size < 220_000_000, "{size}");
        // The extended listener chosen in Settings still comes with it.
        assert_eq!(dirs(&want(true, true)), vec!["vad", "whisper", "parakeet"]);
    }

    #[test]
    fn the_whole_voice_keeps_every_model() {
        assert_eq!(
            dirs(&want(false, false)),
            vec!["vad", "whisper", "tts", "kws", "spk"]
        );
    }
}
