//! The voice's log (owner 2026-12-04): every talk with the voice, kept on this machine as part of the user's own
//! memory, never the app's. It lets the voice answer "what did I ask yesterday" and "why did you do that", shows what
//! the listener misheard, and is what Jagnar learns about the user from: what it learns arrives in About me as a
//! suggestion (which follows the user's account to their other devices once they keep it). The log itself never
//! leaves the machine.
//!
//! One file of JSON lines per day in the data folder's `voice-log`; days older than the user's choice (Settings,
//! Voice; 30 by default) are removed. No pictures are kept, and text that looks like a password or key is hidden.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

const FOLDER: &str = "voice-log";
/// One turn written at a time.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// When the learning last read the log (seconds), so each turn is read once.
const LEARNED_AT: &str = "learned-at";
/// How many new turns make learning worth a model call.
pub const LEARN_AFTER: usize = 8;
const MAX_TEXT: usize = 2000;
const HIDDEN: &str = "[hidden: looked like a password or key]";

/// One turn of a talk, or the end of a job on the screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Turn {
    /// When (seconds since 1970).
    #[serde(default)]
    pub t: i64,
    /// What the listener heard, word for word ("" for a job's end).
    #[serde(default)]
    pub heard: String,
    /// Which listener heard it ("simple", "extended", "groq", "deepgram", "typed").
    #[serde(default)]
    pub listener: String,
    /// Where it went: answer, screen, pc, app, chat, search, end, ignore, fail, job…
    #[serde(default)]
    pub route: String,
    /// What Jagnar said or did (the answer, the screen job's goal, the opened target, how a job ended).
    #[serde(default)]
    pub said: String,
    /// PLAN-VOICE-HANDS 9: which model answered ("Nemotron free", "Claude Code"…), empty when none did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// Why the chosen model did not answer when another one did ("Nemotron free: HTTP 403 …", or that it was skipped
    /// after failing a moment before); empty when the chosen one answered.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fell: String,
    /// PLAN-VOICE-HANDS 15: why the judge took the turn ("decided" when the talker passed it on, "stepped in: <why>"),
    /// empty when the talker answered it; the judge calls of a talk are the turns with one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub judge: String,
    /// PLAN-VOICE-HANDS 21: how strong a talker picked by hand is and where that came from ("light (check 5)",
    /// "strong (table 85)"); empty with Automatic.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub grade: String,
}

fn folder(dir: &Path) -> PathBuf {
    dir.join(FOLDER)
}

/// The date (year, month, day) of a day number counted from 1970-01-01.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The day file's name for a time (UTC days).
pub fn day_file(t: i64) -> String {
    let (y, m, d) = civil(t.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}.jsonl")
}

fn clean(text: &str) -> String {
    let t = text.trim();
    if crate::plan::guidance::looks_secret(t) {
        return HIDDEN.into();
    }
    t.chars().take(MAX_TEXT).collect()
}

/// Whether the log is on (Settings, Voice; on by default).
pub fn is_on(settings: &serde_json::Value) -> bool {
    settings["log"].as_bool().unwrap_or(true)
}

/// How many days are kept (at least 1).
pub fn days_kept(settings: &serde_json::Value) -> i64 {
    settings["log_days"].as_i64().unwrap_or(30).max(1)
}

/// Adds a turn (its time set now when missing); days older than `keep_days` are removed.
pub fn add(dir: &Path, turn: &Turn, keep_days: i64) -> Result<(), String> {
    let mut turn = turn.clone();
    if turn.t == 0 {
        turn.t = crate::store::now();
    }
    turn.heard = clean(&turn.heard);
    turn.said = clean(&turn.said);
    turn.route = turn.route.chars().take(40).collect();
    turn.listener = turn.listener.chars().take(40).collect();
    let f = folder(dir);
    std::fs::create_dir_all(&f).map_err(|e| e.to_string())?;
    // The whole line with its end in one write: two turns kept at once were written onto one line ("job failed" and
    // "work", 2026-12-22) when the text and its line end went out as two writes.
    let line = serde_json::to_string(&turn).map_err(|e| e.to_string())? + "\n";
    let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(f.join(day_file(turn.t)))
        .map_err(|e| e.to_string())?;
    file.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    prune(dir, turn.t, keep_days);
    Ok(())
}

/// Removes day files older than `keep_days` before `now`.
pub fn prune(dir: &Path, now: i64, keep_days: i64) {
    let oldest = day_file(now - (keep_days.max(1) - 1) * 86_400);
    let Ok(list) = std::fs::read_dir(folder(dir)) else {
        return;
    };
    for e in list.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".jsonl") && name < oldest {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Every turn kept, oldest first.
pub fn all(dir: &Path) -> Vec<Turn> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(folder(dir))
        .map(|l| {
            l.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|l| serde_json::from_str::<Turn>(l).ok())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The turns matching `query` (any of its words, in what was heard or said; empty: all), within `since` seconds of
/// now when given, newest last, at most `limit`.
pub fn find(dir: &Path, query: &str, since: Option<i64>, limit: usize) -> Vec<Turn> {
    let words = crate::memory::words(query);
    let from = since.map(|s| crate::store::now() - s).unwrap_or(0);
    let hits: Vec<Turn> = all(dir)
        .into_iter()
        .filter(|t| t.t >= from)
        .filter(|t| {
            if words.is_empty() {
                return true;
            }
            let text = format!("{} {}", t.heard, t.said).to_lowercase();
            words.iter().any(|w| text.contains(w.as_str()))
        })
        .collect();
    let skip = hits.len().saturating_sub(limit);
    hits.into_iter().skip(skip).collect()
}

/// Removes the whole log (Settings, Voice: Clear the log).
pub fn clear(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(folder(dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn learned_at(dir: &Path) -> i64 {
    std::fs::read_to_string(folder(dir).join(LEARNED_AT))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// The talk turns not read by the learning yet (jobs' ends left out), when there are enough of them.
pub fn to_learn(dir: &Path) -> Vec<Turn> {
    let after = learned_at(dir);
    let new: Vec<Turn> = all(dir)
        .into_iter()
        .filter(|t| t.t > after && !t.heard.is_empty() && t.heard != HIDDEN)
        .collect();
    if new.len() < LEARN_AFTER {
        return Vec::new();
    }
    let skip = new.len().saturating_sub(60);
    new.into_iter().skip(skip).collect()
}

/// Marks the log read by the learning up to `t`.
pub fn mark_learned(dir: &Path, t: i64) -> Result<(), String> {
    std::fs::create_dir_all(folder(dir)).map_err(|e| e.to_string())?;
    std::fs::write(folder(dir).join(LEARNED_AT), t.to_string()).map_err(|e| e.to_string())
}

/// What the learning reads: the talk turns as plain lines.
pub fn lines(turns: &[Turn]) -> String {
    turns
        .iter()
        .map(|t| {
            if t.heard.is_empty() {
                format!("[{}] {}: {}", t.t, t.route, t.said)
            } else {
                format!(
                    "[{}] heard: {} | went to: {} | Jagnar: {}",
                    t.t, t.heard, t.route, t.said
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the model found about the user: `{"learned":[{"title":"…","body":"…"}]}`, read leniently.
pub fn parse_learned(raw: &str) -> Vec<(String, String)> {
    let (Some(from), Some(to)) = (raw.find('{'), raw.rfind('}')) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw[from..=to]) else {
        return Vec::new();
    };
    v["learned"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let title = e["title"].as_str()?.trim().to_string();
                    let body = e["body"].as_str().unwrap_or("").trim().to_string();
                    (!title.is_empty()).then_some((title, body))
                })
                .take(5)
                .collect()
        })
        .unwrap_or_default()
}

/// How many misheard words are kept (the newest win).
pub const MISHEARD_KEPT: usize = 40;

/// Whether learning the words the user is misheard on is on (Settings, Voice; an option, never a rule, owner
/// 2026-12-04; on by default since PLAN-VOICE-HANDS 17; a better microphone or headset is still the first fix).
pub fn learns_misheard(settings: &serde_json::Value) -> bool {
    settings["learn_misheard"].as_bool().unwrap_or(true)
}

/// What the listener wrote and what the user meant, from the learning's reply:
/// `{"misheard":[{"heard":"pay speed","meant":"PageSpeed"}]}`, read leniently. Pairs that are the same word, too long,
/// or look like a secret are left out.
pub fn parse_misheard(raw: &str) -> Vec<(String, String)> {
    let (Some(from), Some(to)) = (raw.find('{'), raw.rfind('}')) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw[from..=to]) else {
        return Vec::new();
    };
    let fit = |s: &str| {
        let s = s.trim();
        (!s.is_empty() && s.chars().count() <= 60 && !crate::plan::guidance::looks_secret(s))
            .then(|| s.to_string())
    };
    v["misheard"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let heard = fit(e["heard"].as_str()?)?;
                    let meant = fit(e["meant"].as_str()?)?;
                    (!heard.eq_ignore_ascii_case(&meant)).then_some((heard, meant))
                })
                .take(10)
                .collect()
        })
        .unwrap_or_default()
}

/// The kept misheard words with new pairs added: a pair for words already kept replaces the old one (the newest
/// meaning wins); at most [`MISHEARD_KEPT`]. Gives the list and how many pairs were new.
pub fn merge_misheard(
    kept: &serde_json::Value,
    new: &[(String, String)],
) -> (serde_json::Value, usize) {
    let mut list: Vec<(String, String)> = kept
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some((
                        e["heard"].as_str()?.to_string(),
                        e["meant"].as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut added = 0;
    for (heard, meant) in new {
        let had = list.len();
        list.retain(|(h, _)| !h.eq_ignore_ascii_case(heard));
        if list.len() == had {
            added += 1;
        }
        list.push((heard.clone(), meant.clone()));
    }
    let skip = list.len().saturating_sub(MISHEARD_KEPT);
    let out = list
        .into_iter()
        .skip(skip)
        .map(|(heard, meant)| serde_json::json!({"heard": heard, "meant": meant}))
        .collect();
    (serde_json::Value::Array(out), added)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn misheard_words_are_read_kept_and_replaced() {
        let raw = r#"note {"learned":[],"misheard":[{"heard":"pay speed","meant":"PageSpeed"},
            {"heard":"Jagger","meant":"Jagnar"},{"heard":"same","meant":"Same"},{"heard":"","meant":"x"},
            {"heard":"my key","meant":"sk-abcdefghijklmnopqrstuvwxyz0123456789"}]}"#;
        let pairs = parse_misheard(raw);
        assert_eq!(
            pairs,
            vec![
                ("pay speed".to_string(), "PageSpeed".to_string()),
                ("Jagger".to_string(), "Jagnar".to_string())
            ]
        );
        assert!(parse_misheard("no json").is_empty());
        let kept = serde_json::json!([{"heard": "jagger", "meant": "Jaguar"}, {"heard": "vivaldy", "meant": "Vivaldi"}]);
        let (list, added) = merge_misheard(&kept, &pairs);
        assert_eq!(added, 1, "Jagger replaced the old pair, pay speed is new");
        assert_eq!(
            list,
            serde_json::json!([
                {"heard": "vivaldy", "meant": "Vivaldi"},
                {"heard": "pay speed", "meant": "PageSpeed"},
                {"heard": "Jagger", "meant": "Jagnar"}
            ])
        );
        let many: Vec<(String, String)> = (0..50)
            .map(|i| (format!("w{i}"), format!("m{i}")))
            .collect();
        let (list, _) = merge_misheard(&list, &many);
        assert_eq!(list.as_array().unwrap().len(), MISHEARD_KEPT);
        assert_eq!(list[MISHEARD_KEPT - 1]["heard"], "w49");
        assert!(learns_misheard(&serde_json::json!({})));
        assert!(!learns_misheard(
            &serde_json::json!({"learn_misheard": false})
        ));
        assert!(learns_misheard(
            &serde_json::json!({"learn_misheard": true})
        ));
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("jagnar-voice-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn day_files_are_named_by_date() {
        assert_eq!(day_file(0), "1970-01-01.jsonl");
        assert_eq!(day_file(1_764_806_400), "2025-12-04.jsonl");
        assert_eq!(day_file(951_782_400), "2000-02-29.jsonl");
    }

    #[test]
    fn turns_are_kept_found_hidden_and_old_days_removed() {
        let d = tmp("keep");
        let day = 86_400;
        let now = crate::store::now();
        let t = |t: i64, heard: &str, said: &str| Turn {
            t,
            heard: heard.into(),
            listener: "simple".into(),
            route: "answer".into(),
            said: said.into(),
            by: String::new(),
            fell: String::new(),
            judge: String::new(),
            grade: String::new(),
        };
        add(&d, &t(now - 40 * day, "old talk", "old"), 365).unwrap();
        add(
            &d,
            &t(now - day, "open page speed in vivaldi", "screen job"),
            365,
        )
        .unwrap();
        add(
            &d,
            &t(now, "my key is sk-abcdefghijklmnopqrstuvwx", "ok"),
            30,
        )
        .unwrap();
        // The 30-day keep removed the 40-day-old file.
        let kept = all(&d);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1].heard, HIDDEN);
        let found = find(&d, "Vivaldi speed", None, 10);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].said, "screen job");
        assert_eq!(find(&d, "", Some(3600), 10).len(), 1);
        clear(&d).unwrap();
        assert!(all(&d).is_empty());
    }

    #[test]
    fn learning_waits_for_enough_new_turns_and_reads_each_once() {
        let d = tmp("learn");
        let now = crate::store::now();
        for i in 0..LEARN_AFTER as i64 {
            assert!(to_learn(&d).is_empty());
            let turn = Turn {
                t: now - 100 + i,
                heard: format!("question {i}"),
                route: "answer".into(),
                ..Turn::default()
            };
            add(&d, &turn, 30).unwrap();
        }
        let new = to_learn(&d);
        assert_eq!(new.len(), LEARN_AFTER);
        mark_learned(&d, new.last().unwrap().t).unwrap();
        assert!(to_learn(&d).is_empty());
        let _ = clear(&d);
    }

    #[test]
    fn learned_items_are_read_leniently() {
        let raw = "Here: {\"learned\":[{\"title\":\"Uses Vivaldi\",\"body\":\"Opens sites in Vivaldi.\"},{\"title\":\"\"}]}";
        assert_eq!(
            parse_learned(raw),
            vec![(
                "Uses Vivaldi".to_string(),
                "Opens sites in Vivaldi.".to_string()
            )]
        );
        assert!(parse_learned("nothing").is_empty());
        assert!(parse_learned("{\"learned\":[]}").is_empty());
    }

    #[test]
    fn the_judges_part_is_kept_and_left_out_when_empty() {
        let turn: Turn = serde_json::from_value(
            serde_json::json!({"heard": "open it", "route": "pc", "judge": "decided"}),
        )
        .unwrap();
        assert_eq!(turn.judge, "decided");
        assert!(
            serde_json::to_string(&turn)
                .unwrap()
                .contains("\"judge\":\"decided\"")
        );
        assert!(
            !serde_json::to_string(&Turn::default())
                .unwrap()
                .contains("judge")
        );
        let graded: Turn =
            serde_json::from_value(serde_json::json!({"heard": "hi", "grade": "light (check 5)"}))
                .unwrap();
        assert_eq!(graded.grade, "light (check 5)");
        assert!(
            !serde_json::to_string(&Turn::default())
                .unwrap()
                .contains("grade")
        );
    }
}
