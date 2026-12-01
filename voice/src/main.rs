//! jagnar-voice: Jagnar's voice on this computer. A separate small program so the engine (a large C++ library) is only
//! on computers whose user turned voice on, never in servers or the app itself, and a fault in it cannot take Jagnar
//! down. Jagnar's background part starts it and talks to it over stdin/stdout (see run.rs).
//!
//!   jagnar-voice version
//!   jagnar-voice setup  --models DIR [--mirror URL] [--extended] [--lang L] [--noise strong]   fetch the models
//!                       (JSON progress lines); the extended listener's models depend on the language
//!   jagnar-voice run    --models DIR [--settings JSON] [--input-wav FILE] [--no-speaker]
//!   jagnar-voice say    --models DIR [--settings JSON] [--out FILE] TEXT
//!   jagnar-voice hear   --models DIR [--settings JSON] FILE
//!   jagnar-voice devices

mod audio;
mod cloud;
mod engine;
mod models;
mod run;
mod spot;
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
    };
    let need_models = || models.clone().unwrap_or_else(|| fail("--models DIR is needed"));
    let result = match cmd.as_str() {
        "version" => {
            run::emit(json!({"ev": "version", "version": env!("CARGO_PKG_VERSION"), "models_total": models::total_size()}));
            Ok(())
        }
        "devices" => {
            run::emit(json!({"ev": "devices", "inputs": audio::input_names(), "outputs": audio::output_names()}));
            Ok(())
        }
        "status" => {
            let m = need_models();
            run::emit(json!({"ev": "status", "ready": models::all_ready(&m, &want), "total": models::total_size()}));
            Ok(())
        }
        "setup" => models::setup(&need_models(), &mirror, &want, &run::emit),
        "run" => {
            let m = need_models();
            if !models::all_ready(&m, &run::want_of(&settings)) {
                Err("the voice models are not set up yet".into())
            } else {
                run::run(run::Options { models: m, settings, input_wav, no_speaker })
            }
        }
        "say" => run::say(&need_models(), &rest.join(" "), &settings, out_file.as_deref()),
        "hear" if rest.is_empty() => Err("a sound file is needed".into()),
        "hear" => run::hear(&need_models(), &rest.iter().map(PathBuf::from).collect::<Vec<_>>(), &settings),
        _ => Err(format!("unknown command {cmd:?} (version, devices, status, setup, run, say, hear)")),
    };
    if let Err(e) = result {
        fail(&e);
    }
}

fn fail(msg: &str) -> ! {
    run::emit(json!({"ev": "error", "msg": msg, "fatal": true}));
    std::process::exit(1);
}
