//! Claude Code's models without a Jagnar update for each new one (owner 2026-12-23). The installed Claude Code is
//! asked which models it offers (its `initialize` answer: no model is called, so no tokens are spent), at the master's
//! start and again whenever its version changes; the answer is kept in Jagnar's data folder so the picker shows it at
//! once next time. Without Claude Code, with one too old to answer, or when the question fails, the built-in list
//! below is used.
//!
//! Earlier versions of each family ("More models"), their prices and whether they are still served come from the
//! knowledge release's `claudeModels` part first and the built-in table second (`src/lib/agents/claudeModels.ts` has
//! the same table for the window).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// The longest the question to Claude Code may take (it starts in a few seconds).
const ASK_LIMIT: Duration = Duration::from_secs(20);
/// The kept answer, in Jagnar's data folder.
const KEPT_FILE: &str = "claude-models.json";
/// The id of the one question asked.
const REQUEST_ID: &str = "jagnar-models";

/// The families strongest first; a family Claude Code adds later comes after these, in its own order.
pub const FAMILIES: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];

/// The current model of each family when Claude Code cannot be asked, strongest first.
pub const FALLBACK_CURRENT: [&str; 4] = [
    "claude-fable-5-2",
    "claude-opus-5-6",
    "claude-sonnet-5-6",
    "claude-haiku-5-5",
];

/// One known Claude model: its id, name, family, price in US dollars per million tokens ([input, output]) and
/// whether it is still served ("served", "retiring" with the day it goes, or "retired").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelRow {
    pub id: String,
    pub label: String,
    pub family: String,
    pub price: [f64; 2],
    #[serde(default = "served")]
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub retires: String,
}

fn served() -> String {
    "served".into()
}

/// The built-in table (all served on 2026-12-23). A knowledge release corrects it without an app update.
const BUILT_IN: [(&str, &str, &str, [f64; 2]); 11] = [
    ("claude-fable-5-2", "Fable 5.2", "fable", [8.0, 40.0]),
    ("claude-fable-5-1", "Fable 5.1", "fable", [10.0, 50.0]),
    ("claude-fable-5", "Fable 5", "fable", [10.0, 50.0]),
    ("claude-opus-5-6", "Opus 5.6", "opus", [4.0, 20.0]),
    ("claude-opus-5-5", "Opus 5.5", "opus", [4.0, 20.0]),
    ("claude-opus-5", "Opus 5", "opus", [5.0, 25.0]),
    ("claude-sonnet-5-6", "Sonnet 5.6", "sonnet", [2.0, 10.0]),
    ("claude-sonnet-5-5", "Sonnet 5.5", "sonnet", [2.0, 10.0]),
    ("claude-sonnet-5", "Sonnet 5", "sonnet", [2.0, 10.0]),
    ("claude-haiku-5-5", "Haiku 5.5", "haiku", [0.1, 0.5]),
    ("claude-haiku-4-5", "Haiku 4.5", "haiku", [1.0, 5.0]),
];

pub fn built_in() -> Vec<ModelRow> {
    BUILT_IN
        .iter()
        .map(|(id, label, family, price)| ModelRow {
            id: (*id).into(),
            label: (*label).into(),
            family: (*family).into(),
            price: *price,
            status: served(),
            retires: String::new(),
        })
        .collect()
}

/// One model the installed Claude Code offers now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentModel {
    /// Claude Code's own name for it ("opus").
    pub value: String,
    /// The full model id it stands for ("claude-opus-5-6").
    pub id: String,
    /// "Opus 5.6".
    pub label: String,
    pub family: String,
    #[serde(default)]
    pub efforts: Vec<String>,
}

/// The kept answer: which Claude Code version gave it, and when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub version: String,
    pub models: Vec<CurrentModel>,
    pub asked_at: i64,
}

/// The family of a model id: "claude-opus-5-6" -> "opus" (empty for an id not shaped like that).
pub fn family_of(id: &str) -> String {
    let mut parts = id.split('-');
    match (parts.next(), parts.next()) {
        (Some("claude"), Some(f)) if f.chars().all(|c| c.is_ascii_lowercase()) => f.to_string(),
        _ => String::new(),
    }
}

/// The version parts of a model id: "claude-opus-5-6" -> [5, 6], "claude-haiku-4-5-20251001" -> [4, 5] (a date
/// at the end is not a version).
pub fn version_of(id: &str) -> Vec<u64> {
    id.split('-')
        .skip(2)
        .take_while(|p| p.len() < 8 && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// Whether model `a` is a newer version than `b` (missing parts count as 0).
pub fn newer(a: &str, b: &str) -> bool {
    let (x, y) = (version_of(a), version_of(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (
            x.get(i).copied().unwrap_or(0),
            y.get(i).copied().unwrap_or(0),
        );
        if p != q {
            return p > q;
        }
    }
    false
}

/// A model's name from its id: "claude-opus-5-6" -> "Opus 5.6", "claude-haiku-4-5-20251001" -> "Haiku 4.5" (the id
/// itself when it is not shaped like that).
pub fn name_from_id(id: &str) -> String {
    let family = family_of(id);
    let mut c = family.chars();
    let Some(first) = c.next() else {
        return id.to_string();
    };
    let version: Vec<String> = version_of(id).iter().map(|v| v.to_string()).collect();
    let name = format!("{}{}", first.to_ascii_uppercase(), c.as_str());
    if version.is_empty() {
        name
    } else {
        format!("{name} {}", version.join("."))
    }
}

/// Whether a text is a model's name rather than a description of it: it starts with the family ("Opus 5.6" for an
/// opus id). Claude Code 2.1.329 sends only "For complex work and everyday tasks" as the description, and that was
/// shown as the model's name (owner 2026-12-23, Windows).
pub fn names_model(text: &str, id: &str) -> bool {
    let (t, family) = (text.trim().to_ascii_lowercase(), family_of(id));
    !family.is_empty() && t.len() <= 40 && t.starts_with(&family)
}

/// The name shown for a model: the description's text before " · " ("Opus 5.6 · For complex work" -> "Opus 5.6"),
/// else Claude Code's display name, else one made from the id; a text that does not name the model is skipped.
pub fn label_of(description: &str, display: &str, id: &str) -> String {
    let head = description.split(" · ").next().unwrap_or("").trim();
    if names_model(head, id) {
        return head.to_string();
    }
    if names_model(display, id) {
        return display.trim().to_string();
    }
    name_from_id(id)
}

/// The models in Claude Code's `initialize` answer (`response.response.models`), "default" left out, each id once.
pub fn models_in(answer: &Value) -> Vec<CurrentModel> {
    let mut out: Vec<CurrentModel> = Vec::new();
    for m in answer["response"]["response"]["models"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let value = m["value"].as_str().unwrap_or("").trim();
        if value.is_empty() || value == "default" {
            continue;
        }
        let id = m["resolvedModel"]
            .as_str()
            .unwrap_or(if value.starts_with("claude-") {
                value
            } else {
                ""
            })
            .trim();
        let family = family_of(id);
        if family.is_empty() || out.iter().any(|o| o.id == id) {
            continue;
        }
        out.push(CurrentModel {
            value: value.into(),
            id: id.into(),
            label: label_of(
                m["description"].as_str().unwrap_or(""),
                m["displayName"].as_str().unwrap_or(""),
                id,
            ),
            family,
            efforts: m["supportedEffortLevels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e.as_str().map(str::to_string))
                .collect(),
        });
    }
    out
}

/// Reads one line of Claude Code's output: None when it is not the answer to our question, else the models in it
/// (an error answer or an answer without models is an error).
pub fn read_line(line: &str) -> Option<Result<Vec<CurrentModel>, String>> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["type"] != "control_response" || v["response"]["request_id"] != REQUEST_ID {
        return None;
    }
    if v["response"]["subtype"] != "success" {
        let why = v["response"]["error"].as_str().unwrap_or("no reason given");
        return Some(Err(format!(
            "Claude Code did not answer the models question: {why}"
        )));
    }
    let models = models_in(&v);
    Some(if models.is_empty() {
        Err("Claude Code's answer named no models (an older Claude Code).".into())
    } else {
        Ok(models)
    })
}

/// Asks the installed Claude Code for its models: one `initialize` question, no model called. Ends the process
/// as soon as the answer is in, or after `ASK_LIMIT`.
pub fn ask(program: &Path, dir: &Path) -> Result<Vec<CurrentModel>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    c.current_dir(dir)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::voice::no_window(&mut c);
    let mut child = c
        .spawn()
        .map_err(|e| format!("Claude Code did not start: {e}"))?;
    let question = json!({"type": "control_request", "request_id": REQUEST_ID,
        "request": {"subtype": "initialize"}});
    let mut stdin = child.stdin.take();
    if let Some(s) = stdin.as_mut() {
        let _ = writeln!(s, "{question}");
        let _ = s.flush();
    }
    let stdout = child.stdout.take();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Some(out) = stdout else { return };
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + ASK_LIMIT;
    let got = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(line) => {
                if let Some(r) = read_line(&line) {
                    break r;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                break Err("Claude Code did not answer the models question in time.".into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err("Claude Code ended before it named its models.".into());
            }
        }
    };
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    got
}

fn kept_path(data: &Path) -> PathBuf {
    data.join(KEPT_FILE)
}

/// The kept answer in a data folder, if any.
pub fn kept_in(data: &Path) -> Option<Kept> {
    let text = std::fs::read_to_string(kept_path(data)).ok()?;
    let mut k = serde_json::from_str::<Kept>(&text)
        .ok()
        .filter(|k| !k.models.is_empty())?;
    // An answer kept before the name check holds descriptions as names: they are named again from the id.
    for m in &mut k.models {
        if !names_model(&m.label, &m.id) {
            m.label = name_from_id(&m.id);
        }
    }
    Some(k)
}

pub fn kept() -> Option<Kept> {
    kept_in(&crate::paths::data_dir())
}

fn keep(data: &Path, k: &Kept) -> Result<(), String> {
    let text = serde_json::to_string_pretty(k).map_err(|e| e.to_string())?;
    let path = kept_path(data);
    let part = path.with_extension("json.part");
    std::fs::write(&part, text).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &path).map_err(|e| e.to_string())
}

/// How long a kept answer holds when Claude Code's version did not change: new models come to the same version
/// (Opus 5.6 reached Claude Code 2.1.358 after its answer was kept, so a Mac kept showing Opus 5.5 for days). Just
/// under the master's hourly look, so Claude Code is asked at every look, like the update and knowledge check (no
/// tokens are spent); a window opened in between reads the kept answer.
pub const KEPT_FOR_SECS: i64 = 55 * 60;

/// The kept answer still holds: the same Claude Code version, asked within `KEPT_FOR_SECS`.
pub fn still_good(k: &Kept, version: &str, now: i64) -> bool {
    !version.is_empty() && k.version == version && now - k.asked_at < KEPT_FOR_SECS
}

/// Only one question at a time (the start and the window may ask together).
static ASKING: Mutex<()> = Mutex::new(());

/// Asks Claude Code again when there is no kept answer or its version changed since; keeps a new answer. Answers
/// the kept answer afterwards (None when Claude Code is missing or never answered).
pub fn refresh() -> Option<Kept> {
    let _one = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    let data = crate::paths::data_dir();
    let had = kept_in(&data);
    let Some(program) = crate::agent::find_claude() else {
        return had;
    };
    let version = crate::claude_update::installed().unwrap_or_default();
    if had
        .as_ref()
        .is_some_and(|k| still_good(k, &version, crate::store::now()))
    {
        return had;
    }
    match ask(&program, &data.join("claude-models")) {
        Ok(models) => {
            let k = Kept {
                version,
                models,
                asked_at: crate::store::now(),
            };
            let _ = keep(&data, &k);
            Some(k)
        }
        Err(e) => {
            eprintln!("[jagnar] Claude Code's models: {e}");
            had
        }
    }
}

/// What the window reads (`claude_models`): the kept answer at once, or with `fresh` after asking again when the
/// version changed. `models` is empty when Claude Code never answered (the window then uses its built-in list).
pub fn answer(fresh: bool) -> Value {
    let k = if fresh { refresh() } else { kept() };
    match k {
        Some(k) => {
            json!({"source": "claude-code", "version": k.version, "models": k.models, "askedAt": k.asked_at})
        }
        None => json!({"source": "built-in", "version": "", "models": [], "askedAt": 0}),
    }
}

fn family_rank(f: &str) -> usize {
    FAMILIES
        .iter()
        .position(|x| *x == f)
        .unwrap_or(FAMILIES.len())
}

/// The current model of each family, strongest first, from a kept answer; the built-in ids without one.
pub fn family_ids_from(kept: Option<&Kept>) -> Vec<String> {
    let Some(k) = kept.filter(|k| !k.models.is_empty()) else {
        return FALLBACK_CURRENT.iter().map(|s| s.to_string()).collect();
    };
    let mut best: Vec<&CurrentModel> = Vec::new();
    for m in &k.models {
        match best.iter_mut().find(|b| b.family == m.family) {
            Some(b) if newer(&m.id, &b.id) => *b = m,
            Some(_) => {}
            None => best.push(m),
        }
    }
    // Stable: known families in their order, new ones after in Claude Code's order.
    best.sort_by_key(|m| family_rank(&m.family));
    best.into_iter().map(|m| m.id.clone()).collect()
}

/// Claude Code's current models, strongest first (fable, opus, sonnet, haiku): what plan steps choose from. Tests
/// read the built-in ids, never this machine's kept answer.
pub fn family_ids() -> Vec<String> {
    if cfg!(test) {
        family_ids_from(None)
    } else {
        family_ids_from(kept().as_ref())
    }
}

/// The table rows: the knowledge release's first, then the built-in ones it does not name.
pub fn rows_with(release: &[ModelRow]) -> Vec<ModelRow> {
    let mut out = release.to_vec();
    for r in built_in() {
        if !out.iter().any(|o| o.id == r.id) {
            out.push(r);
        }
    }
    out
}

/// The rows this machine knows: its knowledge release's, then the built-in ones.
pub fn rows(db: &crate::store::Db) -> Vec<ModelRow> {
    let release = crate::knowledge_pack::kept(db)
        .map(|p| p.claude_models())
        .unwrap_or_default();
    rows_with(&release)
}

/// Whether a row is no longer served on `today` (YYYY-MM-DD): marked retired, or retiring with its day passed.
pub fn is_retired(r: &ModelRow, today: &str) -> bool {
    r.status == "retired"
        || (r.status == "retiring" && !r.retires.is_empty() && r.retires.as_str() <= today)
}

/// A plan step's written model as it runs: kept while it is still served; when the table marks it retired, the
/// family's current model instead, with a plain line for the step log. Ids the table does not know are kept.
pub fn served_or_current(
    id: &str,
    rows: &[ModelRow],
    current: &[String],
    today: &str,
) -> (String, Option<String>) {
    let Some(row) = rows.iter().find(|r| r.id == id) else {
        return (id.to_string(), None);
    };
    if !is_retired(row, today) {
        return (id.to_string(), None);
    }
    let family = if row.family.is_empty() {
        family_of(id)
    } else {
        row.family.clone()
    };
    match current
        .iter()
        .find(|c| family_of(c) == family && c.as_str() != id)
    {
        Some(now) => (
            now.clone(),
            Some(format!(
                "{} ({id}) is no longer served, so this step uses {now}, the current {family} model",
                row.label
            )),
        ),
        None => (id.to_string(), None),
    }
}

/// Today as YYYY-MM-DD (UTC).
pub fn today() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_kept_answer_is_asked_again_after_some_hours_or_a_new_version() {
        let k = Kept {
            version: "2.1.358".into(),
            models: vec![],
            asked_at: 1_000,
        };
        assert!(still_good(&k, "2.1.358", 1_000 + KEPT_FOR_SECS - 1));
        assert!(!still_good(&k, "2.1.358", 1_000 + KEPT_FOR_SECS));
        assert!(!still_good(&k, "2.1.359", 1_001));
        assert!(!still_good(&k, "", 1_001));
    }
    use super::*;

    fn answer_line() -> String {
        let m = |value: &str, id: &str, display: &str, desc: &str| {
            json!({"value": value, "resolvedModel": id, "displayName": display, "description": desc,
                "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"]})
        };
        json!({"type": "control_response", "response": {"subtype": "success", "request_id": REQUEST_ID,
            "response": {"commands": [], "models": [
                m("default", "claude-opus-5-6", "Default (recommended)", "Opus 5.6 · For complex work and everyday tasks"),
                m("opus", "claude-opus-5-6", "Opus", "Opus 5.6 · For complex work and everyday tasks"),
                m("fable", "claude-fable-5-2", "Fable", "Fable 5.2 · For your toughest challenges"),
                m("sonnet", "claude-sonnet-5-6", "Sonnet", "Sonnet 5.6 · Most efficient for simpler tasks"),
                m("haiku", "claude-haiku-5-5", "Haiku", "Haiku 5.5 · Fastest for quick answers"),
            ]}}})
        .to_string()
    }

    #[test]
    fn reads_the_models_from_the_initialize_answer() {
        let got = read_line(&answer_line()).unwrap().unwrap();
        let ids: Vec<_> = got
            .iter()
            .map(|m| (m.value.as_str(), m.id.as_str(), m.label.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("opus", "claude-opus-5-6", "Opus 5.6"),
                ("fable", "claude-fable-5-2", "Fable 5.2"),
                ("sonnet", "claude-sonnet-5-6", "Sonnet 5.6"),
                ("haiku", "claude-haiku-5-5", "Haiku 5.5"),
            ]
        );
        assert_eq!(got[0].family, "opus");
        assert_eq!(got[0].efforts.len(), 5);
    }

    #[test]
    fn other_lines_and_failed_answers() {
        assert!(read_line("not json").is_none());
        assert!(read_line(r#"{"type":"system","subtype":"init"}"#).is_none());
        let other = json!({"type": "control_response", "response": {"subtype": "success", "request_id": "x"}});
        assert!(read_line(&other.to_string()).is_none());
        let failed = json!({"type": "control_response", "response": {"subtype": "error", "request_id": REQUEST_ID,
            "error": "unknown request"}});
        assert!(read_line(&failed.to_string()).unwrap().is_err());
        let empty = json!({"type": "control_response", "response": {"subtype": "success", "request_id": REQUEST_ID,
            "response": {"commands": []}}});
        assert!(
            read_line(&empty.to_string()).unwrap().is_err(),
            "an older Claude Code names no models"
        );
    }

    #[test]
    fn labels_families_and_versions() {
        let opus = "claude-opus-5-6";
        assert_eq!(
            label_of("Opus 5.6 · For complex work", "Opus", opus),
            "Opus 5.6"
        );
        assert_eq!(label_of("", "Opus", opus), "Opus");
        assert_eq!(label_of("", "", "claude-x-1"), "X 1");
        assert_eq!(label_of("", "", "odd"), "odd");
        // Claude Code 2.1.329: descriptions only, never shown as names (owner 2026-12-23, Windows).
        assert_eq!(
            label_of(
                "For complex work and everyday tasks",
                "Default",
                "claude-opus-5-5"
            ),
            "Opus 5.5"
        );
        assert_eq!(
            label_of("Fastest for quick answers", "", "claude-haiku-4-5-20251001"),
            "Haiku 4.5"
        );
        assert_eq!(name_from_id("claude-opus-5"), "Opus 5");
        assert_eq!(family_of("claude-sonnet-5-6"), "sonnet");
        assert_eq!(family_of("gpt-5"), "");
        assert_eq!(version_of("claude-haiku-4-5-20251001"), [4, 5]);
        assert_eq!(version_of("claude-opus-5"), [5]);
        assert!(newer("claude-opus-5-6", "claude-opus-5-5"));
        assert!(newer("claude-opus-5-5", "claude-opus-5"));
        assert!(!newer("claude-opus-5", "claude-opus-5-0"));
    }

    #[test]
    fn family_ids_strongest_first() {
        assert_eq!(family_ids_from(None), FALLBACK_CURRENT.map(String::from));
        let k = Kept {
            version: "2.1.0".into(),
            models: read_line(&answer_line()).unwrap().unwrap(),
            asked_at: 1,
        };
        assert_eq!(
            family_ids_from(Some(&k)),
            [
                "claude-fable-5-2",
                "claude-opus-5-6",
                "claude-sonnet-5-6",
                "claude-haiku-5-5"
            ]
        );
        // A newer model and a new family: the newest per family, new families after the known ones.
        let mut k2 = k.clone();
        k2.models.insert(
            0,
            CurrentModel {
                value: "lyric".into(),
                id: "claude-lyric-1".into(),
                label: "Lyric 1".into(),
                family: "lyric".into(),
                efforts: vec![],
            },
        );
        k2.models.push(CurrentModel {
            value: "claude-sonnet-5-7".into(),
            id: "claude-sonnet-5-7".into(),
            label: "Sonnet 5.7".into(),
            family: "sonnet".into(),
            efforts: vec![],
        });
        assert_eq!(
            family_ids_from(Some(&k2)),
            [
                "claude-fable-5-2",
                "claude-opus-5-6",
                "claude-sonnet-5-7",
                "claude-haiku-5-5",
                "claude-lyric-1"
            ]
        );
        assert_eq!(family_ids(), FALLBACK_CURRENT.map(String::from));
    }

    #[test]
    fn keeps_and_reads_the_answer() {
        let dir = std::env::temp_dir().join(format!("jagnar-claude-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(kept_in(&dir).is_none());
        let k = Kept {
            version: "2.1.0".into(),
            models: read_line(&answer_line()).unwrap().unwrap(),
            asked_at: 5,
        };
        keep(&dir, &k).unwrap();
        assert_eq!(kept_in(&dir), Some(k.clone()));
        // Kept before the name check: a description in place of the name is named again from the id.
        let mut bad = k.clone();
        bad.models[0].label = "For complex work and everyday tasks".into();
        keep(&dir, &bad).unwrap();
        assert_eq!(kept_in(&dir), Some(k));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_retired_step_model_moves_to_its_family_current() {
        let current = FALLBACK_CURRENT.map(String::from);
        let today = "2026-12-23";
        // Still served: kept as written.
        let rows = rows_with(&[]);
        assert_eq!(
            served_or_current("claude-opus-5-5", &rows, &current, today),
            ("claude-opus-5-5".into(), None)
        );
        // Unknown ids are kept.
        assert_eq!(
            served_or_current("ollama/qwen", &rows, &current, today).0,
            "ollama/qwen"
        );
        // Marked retired by a knowledge release: the family's current one, said plainly.
        let mut retired = built_in()
            .into_iter()
            .find(|r| r.id == "claude-opus-5")
            .unwrap();
        retired.status = "retired".into();
        let rows = rows_with(&[retired.clone()]);
        let (m, why) = served_or_current("claude-opus-5", &rows, &current, today);
        assert_eq!(m, "claude-opus-5-6");
        assert_eq!(
            why.unwrap(),
            "Opus 5 (claude-opus-5) is no longer served, so this step uses claude-opus-5-6, the current opus model"
        );
        // Retiring: kept until its day, moved from that day on.
        retired.status = "retiring".into();
        retired.retires = "2027-01-15".into();
        let rows = rows_with(&[retired]);
        assert_eq!(
            served_or_current("claude-opus-5", &rows, &current, today).0,
            "claude-opus-5"
        );
        assert_eq!(
            served_or_current("claude-opus-5", &rows, &current, "2027-01-15").0,
            "claude-opus-5-6"
        );
    }

    #[test]
    fn release_rows_come_first() {
        let mut cheaper = built_in()[0].clone();
        cheaper.price = [6.0, 30.0];
        let rows = rows_with(&[cheaper]);
        assert_eq!(rows.len(), BUILT_IN.len());
        assert_eq!(rows[0].price, [6.0, 30.0]);
    }
}
