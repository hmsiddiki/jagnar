//! PLAN-RUNNER-V2 step 51: the judge learns how the owner decides in a project. Every answer the owner settles (the
//! judge's consultations, step 50) is read by the plan's judge as a way the owner decides (a topic and a decision, in
//! general words) and compared by meaning with the ways already learned in the project. Each way counts the plans it
//! was decided in (repeats inside one plan count once). When the owner decides the same thing in the n-th different
//! plan (the `judge_learn_after` setting, 3 unless set), the judge asks once, in the Inbox, whether to keep it in This
//! project's memory (or, when the owner says so, About me); kept, the judge reads it with the memory in later plans
//! and passes it through without asking. A different decision starts the count again; one that goes against a kept
//! way (an overturn of a pass-through) brings the question back at once.

use super::db::{self, Res};
use super::runjudge::{self, Judge};
use crate::inbox::{InboxItem, NewItem};
use crate::store::{Db, now};
use rusqlite::params;
use serde_json::{Map, Value, json};

/// The machine setting: in how many different plans of a project the owner decides the same thing before the judge
/// asks to keep it.
pub const SETTING: &str = "judge_learn_after";
pub const DEFAULT_AFTER: usize = 3;
/// The Inbox source kind of the keep question.
pub const SOURCE: &str = "judge-way";

/// The setting's number (2 to 20; 3 unless set).
pub fn after(settings: &Map<String, Value>) -> usize {
    settings
        .get(SETTING)
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(2, 20))
        .unwrap_or(DEFAULT_AFTER)
}

/// One way the owner decides in a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub id: i64,
    pub project_id: String,
    /// What the question is about, in general words.
    pub topic: String,
    /// What the owner decided.
    pub decision: String,
    /// The plans it was decided in this way (each once).
    pub plans: Vec<i64>,
    /// `counting`, `asked` (the keep question is in the Inbox), `kept`, `declined`.
    pub status: String,
    /// The memory entry it was offered or kept as.
    pub memory_id: String,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Way> {
    Ok(Way {
        id: r.get(0)?,
        project_id: r.get(1)?,
        topic: r.get(2)?,
        decision: r.get(3)?,
        plans: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        status: r.get(5)?,
        memory_id: r.get(6)?,
    })
}

const COLS: &str = "id, project_id, topic, decision, plans, status, memory_id";

/// The project's ways, oldest first.
pub fn list(db: &Db, project: &str) -> Res<Vec<Way>> {
    let c = db.conn();
    let mut q = c.prepare(&format!(
        "SELECT {COLS} FROM v2_owner_ways WHERE project_id = ?1 ORDER BY id"
    ))?;
    let rows = q.query_map([project], row)?;
    rows.collect()
}

pub fn get(db: &Db, id: i64) -> Res<Way> {
    db.conn().query_row(
        &format!("SELECT {COLS} FROM v2_owner_ways WHERE id = ?1"),
        [id],
        row,
    )
}

fn save(db: &Db, w: &Way) -> Res<i64> {
    let c = db.conn();
    let plans = serde_json::to_string(&w.plans).unwrap_or_else(|_| "[]".into());
    if w.id == 0 {
        c.execute(
            "INSERT INTO v2_owner_ways (project_id, topic, decision, plans, status, memory_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![w.project_id, w.topic, w.decision, plans, w.status, w.memory_id, now()],
        )?;
        return Ok(c.last_insert_rowid());
    }
    c.execute(
        "UPDATE v2_owner_ways SET topic = ?2, decision = ?3, plans = ?4, status = ?5, memory_id = ?6, updated_at = ?7
         WHERE id = ?1",
        params![w.id, w.topic, w.decision, plans, w.status, w.memory_id, now()],
    )?;
    Ok(w.id)
}

/// The project's ways as the judge reads them in "how the owner decides".
pub fn lines(db: &Db, project: &str) -> Res<String> {
    Ok(list(db, project)?
        .iter()
        .map(|w| {
            let n = w.plans.len();
            let state = match w.status.as_str() {
                "kept" => "kept in memory by the owner".to_string(),
                "declined" => format!("in {n} plan(s); the owner chose not to keep it"),
                _ => format!("in {n} plan(s)"),
            };
            format!("- W{}: {}: {} ({state})\n", w.id, w.topic, w.decision)
        })
        .collect())
}

/// The judge's question for each answer the owner settled.
pub const LEARN_QUESTION: &str = "The owner settled a question in this plan (below). Read it as a way the owner \
decides in this project, in general words that would fit the same question in another plan: `topic` (what the \
question is about, one line) and `decision` (what the owner wants, one line). Then compare it by meaning with the ways \
already learned in this project (below): `match` is the number of the one about the same thing (0 when none), and \
`same` whether the owner decided it the same way this time. An answer that only fits this plan (a file name, one \
step's detail, a secret) is not a way: leave `topic` empty. Answer {\"verdict\": \"decided\", \"answer\": \"learned\", \
\"why\": \"...\", \"rests_on\": \"owner\", \"way\": {\"topic\": \"...\", \"decision\": \"...\", \"match\": 0, \"same\": \
false}}.";

/// How one settled answer reads as a way.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub topic: String,
    pub decision: String,
    /// The way it is about (0: a new one).
    pub matches: i64,
    pub same: bool,
}

fn flat(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The judge's reading of its answer's `way`; None when it is not a way.
pub fn reading_in(raw: &Value, known: &[Way]) -> Option<Reading> {
    let w = &raw["way"];
    let t = |k: &str| w[k].as_str().unwrap_or("").trim().to_string();
    let (topic, decision) = (t("topic"), t("decision"));
    if topic.is_empty() || decision.is_empty() {
        return None;
    }
    let n = w["match"]
        .as_i64()
        .or_else(|| {
            w["match"]
                .as_str()
                .and_then(|s| s.trim().trim_start_matches(['W', 'w']).parse().ok())
        })
        .unwrap_or(0);
    let matches = if known.iter().any(|k| k.id == n) {
        n
    } else {
        0
    };
    Some(Reading {
        topic,
        decision,
        matches,
        same: matches != 0 && w["same"].as_bool().unwrap_or(false),
    })
}

/// With no judge: the question's own words are the topic and the answer the decision, matched word for word.
pub fn plain_reading(need: &str, word: &str, known: &[Way]) -> Option<Reading> {
    if need.trim().is_empty() || word.trim().is_empty() {
        return None;
    }
    let k = known.iter().find(|k| flat(&k.topic) == flat(need));
    Some(Reading {
        topic: need.trim().to_string(),
        decision: word.trim().to_string(),
        matches: k.map_or(0, |k| k.id),
        same: k.is_some_and(|k| flat(&k.decision) == flat(word)),
    })
}

/// What learning one answer did.
#[derive(Clone, Debug, PartialEq)]
pub enum Learned {
    /// Not a way (only this plan's).
    Nothing,
    /// Counted (the way's id and its plans now).
    Counted(i64, usize),
    /// A different decision: the count starts again.
    Reset(i64),
    /// The keep question went to the Inbox.
    Asked(i64),
}

/// Counts one reading for a plan; answers what it did and whether to ask the keep question (and whether it goes
/// against a kept way).
pub fn count(
    db: &Db,
    project: &str,
    plan_id: i64,
    r: &Reading,
    after: usize,
) -> Res<(Learned, Option<(Way, bool)>)> {
    if r.matches == 0 {
        let mut w = Way {
            id: 0,
            project_id: project.to_string(),
            topic: r.topic.clone(),
            decision: r.decision.clone(),
            plans: vec![plan_id],
            status: "counting".into(),
            memory_id: String::new(),
        };
        w.id = save(db, &w)?;
        return Ok(if after <= 1 {
            (Learned::Counted(w.id, 1), Some((w, false)))
        } else {
            (Learned::Counted(w.id, 1), None)
        });
    }
    let mut w = get(db, r.matches)?;
    if !r.same {
        let against = w.status == "kept";
        w.decision = r.decision.clone();
        w.topic = r.topic.clone();
        w.plans = vec![plan_id];
        if !against {
            w.status = "counting".into();
            w.memory_id.clear();
        }
        save(db, &w)?;
        // An overturn of a kept way: the question comes back at once.
        return Ok((Learned::Reset(w.id), against.then(|| (w.clone(), true))));
    }
    if !w.plans.contains(&plan_id) {
        w.plans.push(plan_id);
    }
    save(db, &w)?;
    let n = w.plans.len();
    let ask = w.status == "counting" && n >= after;
    Ok((Learned::Counted(w.id, n), ask.then(|| (w.clone(), false))))
}

/// Asks the owner once whether to keep a way: a suggested memory entry and an Inbox card (keep for this project, keep
/// for all projects, not now). `against`: it goes against what memory keeps (an overturn).
pub fn ask_keep(
    db: &Db,
    env: &dyn crate::plan::env::RunEnv,
    w: &mut Way,
    against: bool,
) -> Result<(), String> {
    let replaces = if against {
        w.memory_id.clone()
    } else {
        String::new()
    };
    let m = crate::memory::suggest(
        db,
        "decision",
        "project",
        &w.project_id,
        &w.topic,
        &w.decision,
    )?;
    w.memory_id = m.id.clone();
    w.status = "asked".into();
    save(db, w).map_err(|e| e.to_string())?;
    let text = if against {
        format!(
            "This time you decided \"{}\" differently from what this project's memory keeps: {}. Keep the new way \
             instead? The plan's judge then passes it through in later plans without asking you.",
            w.topic, w.decision
        )
    } else {
        format!(
            "You decided \"{}\" the same way in {} plans of this project: {}. Keep it in this project's memory? The \
             plan's judge then passes it through in later plans without asking you.",
            w.topic,
            w.plans.len(),
            w.decision
        )
    };
    env.inbox_add(&NewItem {
        kind_of: "answer".into(),
        kind: "knowledge".into(),
        title: format!("Keep how you decide: {}", w.topic),
        text,
        key: Some(format!("{SOURCE}:{}", w.id)),
        open: Some(json!({"label": "Look first", "view": "memory", "projectId": w.project_id})),
        form: Some(json!({"choices": [
            {"id": "keep", "label": "Keep for this project"},
            {"id": "me", "label": "Keep for all my projects"},
            {"id": "later", "label": "Not now"}
        ]})),
        source: Some(
            json!({"kind": SOURCE, "projectId": w.project_id, "wayId": w.id, "memoryId": m.id,
            "replaces": replaces}),
        ),
    })
    .map(|_| ())
}

/// Learns from the owner's settled answers in the plan's judge log not learned from yet: the judge reads each (no
/// answer: the question's own words, matched word for word), counts it, and asks the keep question when it is due.
/// Answers what it did, oldest first.
pub fn learn(j: &Judge, run_id: Option<&str>, after: usize) -> Res<Vec<Learned>> {
    let upto = runjudge::learned_upto(j.db, j.plan_id)?;
    let entries: Vec<runjudge::Entry> = runjudge::log(j.db, j.plan_id)?
        .into_iter()
        .filter(|e| e.id > upto && e.kind == "owner")
        .collect();
    let project = db::plan_project(j.db, j.plan_id)?;
    let mut out = vec![];
    for e in entries {
        let need = e.data["need"].as_str().unwrap_or(&e.text).to_string();
        let word = e.data["word"].as_str().unwrap_or(&e.text).to_string();
        let known = list(j.db, &project)?;
        let mut evidence = format!(
            "The question: {need}\nThe owner's answer: {word}\n\nThe ways learned so far:\n"
        );
        if known.is_empty() {
            evidence.push_str("(none yet)\n");
        }
        for k in &known {
            evidence.push_str(&format!(
                "W{}: {}: {} (in {} plan(s))\n",
                k.id,
                k.topic,
                k.decision,
                k.plans.len()
            ));
        }
        let reading = match j.ask(run_id, None, "learn", LEARN_QUESTION, &evidence) {
            Ok(a) if !a.raw["way"].is_null() => reading_in(&a.raw, &known),
            Ok(_) | Err(_) => plain_reading(&need, &word, &known),
        };
        let did = match reading {
            None => Learned::Nothing,
            Some(r) => {
                let (did, ask) = count(j.db, &project, j.plan_id, &r, after)?;
                match ask {
                    Some((mut w, against)) => {
                        if ask_keep(j.db, j.env, &mut w, against).is_ok() {
                            Learned::Asked(w.id)
                        } else {
                            did
                        }
                    }
                    None => did,
                }
            }
        };
        runjudge::note(
            j.db,
            j.plan_id,
            run_id,
            None,
            "event",
            &format!("learned from the owner's answer #{}: {}", e.id, words(&did)),
        )?;
        runjudge::set_learned_upto(j.db, j.plan_id, e.id)?;
        out.push(did);
    }
    Ok(out)
}

fn words(l: &Learned) -> String {
    match l {
        Learned::Nothing => "it fits this plan only".into(),
        Learned::Counted(id, n) => format!("W{id}, now in {n} plan(s)"),
        Learned::Reset(id) => format!("W{id} decided differently, counted again from this plan"),
        Learned::Asked(id) => format!("W{id}: the owner is asked once whether to keep it"),
    }
}

/// The owner answered the keep question (the Inbox): kept for this project, for all projects (About me), or not now.
/// Answers whether the item was the keep question.
pub fn answered(db: &Db, item: &InboxItem) -> bool {
    let Some(src) = item.source.as_ref().filter(|s| s["kind"] == SOURCE) else {
        return false;
    };
    let Some(id) = src["wayId"].as_i64() else {
        return true;
    };
    let Ok(mut w) = get(db, id) else { return true };
    let memory_id = src["memoryId"].as_str().unwrap_or_default();
    let replaces = src["replaces"].as_str().unwrap_or_default();
    let choice = item
        .answer
        .as_ref()
        .and_then(|a| a["choice"].as_str())
        .unwrap_or_default();
    match choice {
        "keep" | "me" => {
            if choice == "me"
                && let Ok(mut e) = crate::memory::get(db, memory_id)
            {
                e.part = "me".into();
                e.scope = String::new();
                let _ = crate::memory::save(db, &e);
            }
            crate::memory::approve(db, &[memory_id.to_string()]);
            if !replaces.is_empty() && replaces != memory_id {
                let _ = crate::memory::delete(db, replaces);
            }
            w.status = "kept".into();
            w.memory_id = memory_id.to_string();
        }
        _ => {
            let _ = crate::memory::delete(db, memory_id);
            // Asked once: not again until the owner decides it differently.
            w.status = "declined".into();
            w.memory_id = if replaces.is_empty() {
                String::new()
            } else {
                replaces.to_string()
            };
        }
    }
    let _ = save(db, &w);
    true
}

#[cfg(test)]
#[path = "ways_tests.rs"]
mod tests;
