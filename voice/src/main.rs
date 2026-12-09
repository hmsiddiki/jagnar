//! jagnar-voice: Jagnar's voice on this computer. A separate small program so the engine (a large C++ library) is only
//! on computers whose user turned voice on, never in servers or the app itself, and a fault in it cannot take Jagnar
//! down. Jagnar's background part starts it and talks to it over stdin/stdout (see run.rs).
//!
//!   jagnar-voice version
//!   jagnar-voice setup  --models DIR [--mirror URL] [--extended] [--lang L] [--noise strong] [--meaning]
//!                       fetch the models (JSON progress lines); the extended listener's models depend on the
//!                       language; --meaning adds the model for deciding simple things on this computer (S5);
//!                       --mood the one that hears the user's mood (M2)
//!                       --listen-only: only what the chat's microphone needs with the voice off
//!   jagnar-voice run    --models DIR [--settings JSON] [--input-wav FILE] [--no-speaker]
//!   jagnar-voice say    --models DIR [--settings JSON] [--out FILE] TEXT
//!   jagnar-voice hear   --models DIR [--settings JSON] FILE
//!   jagnar-voice devices
//!   jagnar-voice mic-level [CHANGE_DB | set DB]   the system level of the default microphone (V4): read, changed by
//!                       CHANGE_DB, or set to DB; says the level before and after
//!   jagnar-voice match  --models DIR --choices FILE TEXT   S5 scores for each choice (development: thresholds)

mod audio;
mod check;
mod cloud;
mod engine;
mod meaning;
mod models;
mod mood;
mod run;
mod spot;
mod syslevel;
mod voxlock;
mod warm;

use serde_json::json;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().cloned().unwrap_or_default();
    let mut models: Option<PathBuf> = None;
    let mut mirror = models::MIRROR.to_string();
    let mut settings = run::Settings::default();
    let mut input_wav = None;
    let mut no_speaker = false;
    let mut extended = false;
    let mut lang: Option<String> = None;
    let mut noise = String::new();
    let mut meaning = false;
    let mut mood = false;
    let mut listen_only = false;
    let mut choices: Option<PathBuf> = None;
    let mut out_file = None;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        let next = args.get(i + 1).cloned();
        match a {
            "--models" => {
                models = next.map(PathBuf::from);
                i += 1;
            }
            "--mirror" => {
                mirror = next.unwrap_or(mirror);
                i += 1;
            }
            "--settings" => {
                match serde_json::from_str(&next.unwrap_or_default()) {
                    Ok(s) => settings = s,
                    Err(e) => fail(&format!("bad --settings: {e}")),
                }
                i += 1;
            }
            "--input-wav" => {
                input_wav = next.map(PathBuf::from);
                i += 1;
            }
            "--out" => {
                out_file = next.map(PathBuf::from);
                i += 1;
            }
            "--no-speaker" => no_speaker = true,
            "--extended" => extended = true,
            "--meaning" => meaning = true,
            "--mood" => mood = true,
            "--listen-only" => listen_only = true,
            "--choices" => {
                choices = next.map(PathBuf::from);
                i += 1;
            }
            "--lang" => {
                lang = Some(next.unwrap_or_default());
                i += 1;
            }
            "--noise" => {
                noise = next.unwrap_or_default();
                i += 1;
            }
            _ => rest.push(args[i].clone()),
        }
        i += 1;
    }
    let want = models::Want {
        extended,
        lang: lang.clone().unwrap_or_else(|| settings.listen_lang.clone()),
        strong_noise: noise == "strong",
        meaning,
        mood,
        listen_only: listen_only || settings.listen_only,
    };
    let need_models = || {
        models
            .clone()
            .unwrap_or_else(|| fail("--models DIR is needed"))
    };
    let result = match cmd.as_str() {
        "version" => {
            run::emit(
                json!({"ev": "version", "version": env!("CARGO_PKG_VERSION"), "models_total": models::total_size()}),
            );
            Ok(())
        }
        "devices" => {
            run::emit(
                json!({"ev": "devices", "inputs": audio::input_names(), "outputs": audio::output_names()}),
            );
            Ok(())
        }
        "status" => {
            let m = need_models();
            run::emit(
                json!({"ev": "status", "ready": models::all_ready(&m, &want), "total": models::total_size()}),
            );
            Ok(())
        }
        "setup" => models::setup(&need_models(), &mirror, &want, &run::emit),
        "run" => {
            let m = need_models();
            if !models::all_ready(&m, &run::want_of(&settings)) {
                Err("the voice models are not set up yet".into())
            } else {
                run::run(run::Options {
                    models: m,
                    settings,
                    input_wav,
                    no_speaker,
                })
            }
        }
        "say" => run::say(
            &need_models(),
            &rest.join(" "),
            &settings,
            out_file.as_deref(),
        ),
        "hear" if rest.is_empty() => Err("a sound file is needed".into()),
        "hear" => run::hear(
            &need_models(),
            &rest.iter().map(PathBuf::from).collect::<Vec<_>>(),
            &settings,
        ),
        "mic-level" => mic_level_cmd(&rest),
        // RAM: the memory the helper keeps after its big models are let go (measuring only).
        "memtest" => memtest(
            &need_models(),
            &lang.clone().unwrap_or_else(|| "en".into()),
            extended,
        ),
        "match" => match_cmd(&need_models(), choices.as_deref(), &rest.join(" ")),
        _ => Err(format!(
            "unknown command {cmd:?} (version, devices, status, setup, run, say, hear, mic-level, match)"
        )),
    };
    if let Err(e) = result {
        fail(&e);
    }
}

/// The process's private memory in MB (Windows; 0 elsewhere).
fn private_mb() -> u64 {
    #[cfg(windows)]
    if let Ok(o) = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "[math]::Round((Get-Process -Id {}).PrivateMemorySize64/1MB)",
                std::process::id()
            ),
        ])
        .output()
    {
        return String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse()
            .unwrap_or(0);
    }
    0
}

/// Each big part loaded alone and let go, with the memory it holds; then all together (RAM, 2026-12-06).
fn memtest(models: &std::path::Path, lang: &str, extended: bool) -> Result<(), String> {
    let base = private_mb();
    let part = |what: &str, held: u64| {
        run::emit(
            json!({"ev": "mem", "part": what, "held_mb": held.saturating_sub(base), "after_mb": private_mb()}),
        )
    };
    {
        let x = engine::Ears::new(models, lang, false)?;
        part("listener simple (whisper)", private_mb());
        drop(x);
    }
    if extended {
        let x = engine::Ears::new(models, lang, true)?;
        part(&format!("listener extended ({lang})"), private_mb());
        drop(x);
    }
    {
        let x = engine::Mouth::new(models)?;
        let _ = x.say("Hello there, this is a memory test.", 0, 1.0, "en");
        part("voice (speaking)", private_mb());
        drop(x);
    }
    {
        let mut x = crate::mood::WarmMood::default();
        x.warm(models);
        std::thread::sleep(std::time::Duration::from_secs(8));
        part("mood", private_mb());
        drop(x);
    }
    if let Ok(x) = crate::meaning::Meaning::load(models) {
        part("meaning (decide here)", private_mb());
        drop(x);
    }
    if let Ok(x) = crate::voxlock::Prints::new(models) {
        part("voice prints", private_mb());
        drop(x);
    }
    let all = (
        engine::Ears::new(models, lang, extended)?,
        engine::Mouth::new(models)?,
        crate::meaning::Meaning::load(models).ok(),
        crate::voxlock::Prints::new(models).ok(),
    );
    let mut mood = crate::mood::WarmMood::default();
    mood.warm(models);
    std::thread::sleep(std::time::Duration::from_secs(8));
    part("all of a talk", private_mb());
    drop(all);
    drop(mood);
    std::thread::sleep(std::time::Duration::from_secs(2));
    part("all let go", private_mb());
    Ok(())
}

fn mic_level_cmd(rest: &[String]) -> Result<(), String> {
    let level = |l: syslevel::Level| json!({"db": l.db, "min_db": l.min_db, "max_db": l.max_db});
    let (before, after) = match rest {
        [] => {
            let now = syslevel::get()?;
            (now, now)
        }
        [s, db] if s == "set" => {
            let before = syslevel::get()?;
            (
                before,
                syslevel::set(db.parse().map_err(|_| "set needs a number of dB")?)?,
            )
        }
        [change] => syslevel::change(
            change
                .parse()
                .map_err(|_| "the change must be a number of dB")?,
        )?,
        _ => return Err("mic-level [CHANGE_DB | set DB]".into()),
    };
    run::emit(json!({"ev": "mic_level", "before": level(before), "after": level(after)}));
    Ok(())
}

fn fail(msg: &str) -> ! {
    run::emit(json!({"ev": "error", "msg": msg, "fatal": true}));
    std::process::exit(1);
}

/// S5 thresholds by hand: every choice's score for one sentence, best first, and the decision with the usual numbers.
fn match_cmd(
    models: &std::path::Path,
    choices: Option<&std::path::Path>,
    text: &str,
) -> Result<(), String> {
    let file = choices.ok_or("--choices FILE is needed")?;
    let list: Vec<meaning::Choice> =
        serde_json::from_str(&std::fs::read_to_string(file).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut m = meaning::Meaning::load(models)?;
    let started = std::time::Instant::now();
    let mut scores = m.scores(text, &list)?;
    let first_ms = started.elapsed().as_millis() as u64;
    let again = std::time::Instant::now();
    m.scores(text, &list)?;
    let warm_ms = again.elapsed().as_millis() as u64;
    let pick = meaning::decide(scores.clone(), meaning::MIN, meaning::GAP);
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    run::emit(
        json!({"ev": "match", "text": text, "pick": pick.id, "scores": scores, "first_ms": first_ms, "warm_ms": warm_ms}),
    );
    Ok(())
}
