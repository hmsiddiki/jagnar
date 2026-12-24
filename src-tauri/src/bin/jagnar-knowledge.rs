//! `jagnar-knowledge`: makes the key pair, puts a knowledge release together and signs Jagnar's knowledge files
//! (24c, O1-K). The private key file stays with the publisher, never in a repository or the published folder.
//!
//! jagnar-knowledge keygen <private-key-file>     writes a new private key, prints the public key
//! jagnar-knowledge build <jagnar-brain folder> <out.json>   puts the release together and checks it (format 2)
//! jagnar-knowledge sign <knowledge.json> <private-key-file>   checks the JSON and writes <knowledge.json>.sig
//! jagnar-knowledge verify <knowledge.json>   checks <knowledge.json>.sig against the key built into Jagnar
//!
//! The jagnar-brain folder: `release.json` (`{"version": 3, "note": "what is new"}`), `data/guides.json`,
//! `data/free-providers.json`, `data/local-models.json`, `data/model-notes.json`, `data/claude-models.json`, `data/paid-roles.json`,
//! `data/relays.json` (each relay `{"address": "wss://...", "name", "region": {"country": "SG", "place": "Singapore"},
//! "stopped"?: true}`) (each
//! `{"needs": "0.1.60", "checkedOn": "2026-11-30", "items": [...]}`, any may be missing) and `responses/*.json`
//! (each `{"needs", "items"}`;
//! all put together into one part that needs the highest of their versions).

use jagnar_lib::{knowledge, knowledge_pack};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keygen", key] => keygen(Path::new(key)),
        ["build", dir, out] => build(Path::new(dir), Path::new(out)),
        ["sign", file, key] => sign(Path::new(file), Path::new(key)),
        ["verify", file] => verify(Path::new(file)),
        _ => Err("Usage: jagnar-knowledge keygen <private-key-file> | build <jagnar-brain folder> <out.json> | sign <knowledge.json> <private-key-file> | verify <knowledge.json>".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn keygen(key: &Path) -> Result<(), String> {
    if key.exists() {
        return Err(format!(
            "{} exists already; it is not replaced.",
            key.display()
        ));
    }
    let (secret, public) = knowledge::keygen()?;
    if let Some(dir) = key.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(key, secret).map_err(|e| e.to_string())?;
    println!(
        "Private key written to {}. Public key:\n{public}",
        key.display()
    );
    Ok(())
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", path.display()))
}

fn build(dir: &Path, out: &Path) -> Result<(), String> {
    let release = read_json(&dir.join("release.json"))?;
    let mut parts = Map::new();
    for (file, part) in [
        ("guides.json", "guides"),
        ("free-providers.json", "freeProviders"),
        ("local-models.json", "localModels"),
        ("model-notes.json", "modelNotes"),
        ("model-strength.json", "modelStrength"),
        ("claude-models.json", "claudeModels"),
        ("paid-roles.json", "paidRoles"),
        ("relays.json", "relays"),
    ] {
        let path = dir.join("data").join(file);
        if path.exists() {
            parts.insert(part.into(), read_json(&path)?);
        }
    }
    let responses = dir.join("responses");
    if responses.is_dir() {
        let mut files: Vec<_> = fs::read_dir(&responses)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        let (mut needs, mut items) = (String::from("0.0.0"), Vec::new());
        for f in &files {
            let v = read_json(f)?;
            let n = v["needs"].as_str().unwrap_or("").to_string();
            if n.is_empty() {
                return Err(format!("{}: \"needs\" is missing.", f.display()));
            }
            if jagnar_lib::claude_update::is_newer(&n, &needs) {
                needs = n;
            }
            items.extend(v["items"].as_array().cloned().unwrap_or_default());
        }
        if !items.is_empty() {
            parts.insert("responses".into(), json!({"needs": needs, "items": items}));
        }
    }
    let published = jiff::Zoned::now().date().to_string();
    let body = json!({
        "format": knowledge_pack::FORMAT,
        "version": release["version"],
        "published": published,
        "note": release["note"],
        "parts": parts,
    });
    let text = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())? + "\n";
    let pack = knowledge_pack::parse(&text, env!("CARGO_PKG_VERSION"))?;
    // What the release brings for the newest Jagnar (this one may be older than the parts need).
    let all = knowledge_pack::parse(&text, "999.0.0")?;
    fs::write(out, &text).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "Release {} put together in {}: {}.",
        all.version,
        out.display(),
        all.summary()
    );
    if !pack.skipped.is_empty() {
        println!(
            "Needs a newer Jagnar than this one ({}): {}.",
            env!("CARGO_PKG_VERSION"),
            pack.skipped.join(", ")
        );
    }
    Ok(())
}

fn sign(file: &Path, key: &Path) -> Result<(), String> {
    let body = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_slice::<serde_json::Value>(&body)
        .map_err(|e| format!("{} is not JSON: {e}", file.display()))?;
    let secret = fs::read_to_string(key).map_err(|e| format!("{}: {e}", key.display()))?;
    let sig = knowledge::sign(&body, &secret)?;
    let out = format!("{}.sig", file.display());
    fs::write(&out, sig).map_err(|e| e.to_string())?;
    println!("Signed: {out}");
    Ok(())
}

fn verify(file: &Path) -> Result<(), String> {
    let body = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sig_file = format!("{}.sig", file.display());
    let sig = fs::read_to_string(&sig_file).map_err(|e| format!("{sig_file}: {e}"))?;
    knowledge::verify(&body, &sig, knowledge::PUBLIC_KEY)?;
    println!("The signature matches the key built into Jagnar.");
    Ok(())
}
