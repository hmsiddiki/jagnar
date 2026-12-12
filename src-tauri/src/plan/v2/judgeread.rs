//! The plan's judge reads the plan first (owner 2026-12-11). The judge sits over the plan from the Start or Resume
//! press to the plan's end, so it is the judge, not code rules, that reads what the plan means: which steps are parts
//! of others, what each needs first, how each is checked, and where a step is too big and is split. Code keeps only
//! the file's layout (`import::import_layout`: each step's block, number, title, mark and lines, every check line kept
//! as the plan's words) and the hard limits (never-list, grants).
//!
//! The flow: Start or Resume → the judge reads the plan (`prompt`, asked by the window as it asks the start form, then
//! `take`) and writes the steps in the database → the plan agent makes the start form's questions from those rows →
//! the owner answers once and confirms → the answers go to the judge (`startform::sign_scoped` notes them in its log)
//! → the run starts, unchanged from there.
//!
//! A plan the judge has not read yet (no `plan_read` entry in its log) is read before its start form, also one that
//! was imported by the old code rules: its open steps' parents, needs and checks are set again by the judge; done
//! steps stay as they are.

use super::db::{self, Status, Step};
use super::runjudge;
use crate::store::Db;
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The judge's log kind of its reading of the plan.
pub const READ_KIND: &str = "plan_read";
/// The timeline line when the judge has read the plan.
pub const READ_EVENT: &str = "judge_read_plan";
/// The timeline line when a set-aside step is opened again after the judge's reading.
pub const REOPENED_EVENT: &str = "step_reopened_after_read";

/// Whether the plan's judge still has to read the plan.
pub fn needs_read(db: &Db, plan_id: i64) -> db::Res<bool> {
    Ok(!runjudge::log(db, plan_id)?
        .iter()
        .any(|e| e.kind == READ_KIND))
}

fn open(s: &Step) -> bool {
    !s.archived && !matches!(s.status, Status::Done | Status::Dropped | Status::Skipped)
}

fn check_lines(db: &Db, s: &Step) -> db::Res<Vec<String>> {
    Ok(db::checks(db, s.plan_id, Some(s.id))?
        .into_iter()
        .map(|c| {
            c.spec["text"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| c.spec.to_string())
        })
        .collect())
}

/// Set-aside steps whose open questions were all asked before the judge's last reading of the plan go back to open,
/// and those questions are closed: they were asked on the old setup (Windows b8 on 0.1.94: steps 3a and 7 stayed set
/// aside on questions their old checks raised, so every step after them waited). A question that still stands is
/// asked again by the step's next run. Called after a reading and at each run's start. Answers the steps opened.
pub fn reopen_set_aside(db: &Db, plan_id: i64) -> db::Res<Vec<String>> {
    let Some(read_at) = runjudge::log(db, plan_id)?
        .iter()
        .filter(|e| e.kind == READ_KIND)
        .map(|e| e.at)
        .max()
    else {
        return Ok(Vec::new());
    };
    let mut opened = Vec::new();
    for s in db::steps(db, plan_id)? {
        if s.status != Status::SetAside {
            continue;
        }
        // The connection is held only for these reads: the writes below take it again.
        let (newer, old) = {
            let c = db.conn();
            let newer: i64 = c.query_row(
                "SELECT COUNT(*) FROM v2_blockers WHERE step_id = ?1 AND status = 'open' AND created_at >= ?2",
                params![s.id, read_at],
                |r| r.get(0),
            )?;
            let mut q =
                c.prepare("SELECT id FROM v2_blockers WHERE step_id = ?1 AND status = 'open'")?;
            let old: Vec<i64> = q.query_map([s.id], |r| r.get(0))?.collect::<db::Res<_>>()?;
            (newer, old)
        };
        if newer > 0 {
            continue;
        }
        // Set aside with no question (its checks kept failing): the reading does not make it worth another try.
        if old.is_empty() {
            continue;
        }
        for id in old {
            db::blocker_close(
                db,
                id,
                "dropped",
                "superseded: the plan's judge set the step up again",
            )?;
        }
        db::step_set_status(db, s.id, Status::Open)?;
        db::timeline_add(
            db,
            plan_id,
            None,
            Some(s.id),
            "judge",
            REOPENED_EVENT,
            &format!(
                "step {} is open again: the plan's judge set it up again, so the questions asked on its old setup are closed",
                s.number
            ),
            &json!({}),
        )?;
        opened.push(s.number);
    }
    Ok(opened)
}

/// The judge's question: the whole plan file and its open steps as the file lays them out.
pub fn prompt(db: &Db, plan_id: i64, plan_text: &str) -> db::Res<String> {
    let steps = db::steps(db, plan_id)?;
    let mut list = String::new();
    for s in &steps {
        if !open(s) {
            list.push_str(&format!("- {} (done) {}\n", s.number, s.title));
            continue;
        }
        list.push_str(&format!("- {} {}\n", s.number, s.title));
        if !s.needs.is_empty() {
            list.push_str(&format!("  needs line: {}\n", s.needs.join(", ")));
        }
        for c in check_lines(db, s)? {
            list.push_str(&format!("  check line: {c}\n"));
        }
    }
    Ok(format!(
        "You are the judge of this plan. You stay over it from now to its end: every question in its runs comes to \
you, with your record. Your first job, before the start form: read the plan as a person would and set up its steps \
in the plan's database. No code guessed anything: the list below is only the file's layout (each step's number, title, \
its Needs line and its check lines). What the steps mean is yours to decide.\n\n\
For every open step, decide:\n\
- parent: the number of the step it is a part of (the parent is done when its parts are), or null for a step of \
its own. A letter in a number (3a) is only a number; make it a part of 3 only if the plan means that.\n\
- needs: the step numbers that must be done before it.\n\
- checks: how the runner checks the step is done, one for each check line (Done when, Validate, Check), each one of:\n\
  {{\"kind\":\"tests\",\"command\":\"<command that runs tests>\",\"min\":<least tests, 1 when not said>}}\n\
  {{\"kind\":\"command\",\"command\":\"<command that must succeed>\"}}\n\
  {{\"kind\":\"url\",\"url\":\"...\",\"method\":\"GET\",\"status\":200,\"contains\":\"<text, or leave out>\"}}\n\
  {{\"kind\":\"file\",\"path\":\"...\",\"exists\":true,\"contains\":\"<text, or leave out>\"}}\n\
  {{\"kind\":\"db\",\"db\":\"<the database file, or its name>\",\"engine\":\"sqlite | mysql | postgres\",\"query\":\"<one read-only SELECT>\",\"contains\":\"<text a row has, or leave out>\",\"min_rows\":<least rows, or leave out>}}\n\
  {{\"kind\":\"words\"}} (a reviewer checks it by reading the work and its tests)\n\
  {{\"kind\":\"eyes\"}} (only a person can see it)\n\
  Add \"text\": the plan's own line, to every check; the plan file keeps showing that line. A command or tests \
check may add \"contains\": text its output must have.\n\
  Make every line one the runner can run whenever a command, a URL, a file or a read-only query can prove what it \
says, also a line written in plain words: \"the notes page lists the new note\" is a url check on that page with \
the note's text, \"the webhook answered 200 to one real post\" is a command that posts once and fails unless the \
answer is 200 (curl -s -o /dev/null -w '%{{http_code}}' ... with \"contains\":\"200\"), \"the table has a row \
for north\" is a db check. Add \"sends\": true to a check that sends or posts something real outside the project \
(a message, an email, an order, a webhook) on every run, so the runner runs it once in a run. A command or tests \
check must run exactly as written from the project folder, on the work the step leaves (start nothing the check \
does not stop itself). Use words only when nothing the runner can run proves the line (how well something reads, \
whether code is clear), and eyes only when a person must see it. You may read the project to be sure.\n\
- new_steps (only when needed): a step too big for one agent session may be split into parts with new unique \
numbers (\"7-1\", \"7-2\"), parent the step's number, a title, details lines, needs and checks.\n\n\
Answer with JSON only:\n\
{{\"steps\":[{{\"number\":\"3\",\"parent\":null,\"needs\":[\"2\"],\"checks\":[...]}}],\
\"new_steps\":[{{\"number\":\"3-1\",\"parent\":\"3\",\"title\":\"...\",\"details\":[\"...\"],\"needs\":[],\"checks\":[...]}}],\
\"notes\":\"<one line: the plan as you understand it>\"}}\n\
Every open step below must be in \"steps\".\n\n\
STEPS AS THE FILE LAYS THEM OUT\n{list}\nTHE PLAN FILE\n{plan_text}\n"
    ))
}

/// What the judge set up.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Read {
    pub steps: usize,
    pub new_steps: usize,
    pub checks: usize,
    /// Set-aside steps opened again (their old questions closed).
    pub reopened: usize,
    pub notes: String,
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.trim().to_string()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn num(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// One check as the judge gave it, made safe to keep: a command or tests check without a command, an unknown kind or
/// a url or file check without its target is kept as the plan's words for the reviewer.
pub fn check_of(c: &Value) -> (String, Value) {
    let text = c["text"].as_str().unwrap_or_default().trim().to_string();
    let has = |k: &str| c[k].as_str().is_some_and(|s| !s.trim().is_empty());
    let kind = c["kind"].as_str().unwrap_or_default();
    let mut spec = c.clone();
    if let Some(o) = spec.as_object_mut() {
        o.remove("kind");
        // A check that sends something real on every run is run once in a run (`checks::run_check`).
        if o.remove("sends").and_then(|v| v.as_bool()) == Some(true) {
            o.insert("once".into(), json!(true));
        }
        o.insert("text".into(), json!(text));
    }
    match kind {
        "tests" if has("command") => {
            if spec["min"].as_u64().is_none() {
                spec["min"] = json!(1);
            }
            ("tests".into(), spec)
        }
        "command" if has("command") => ("command".into(), spec),
        "url" if has("url") => {
            if spec["status"].as_u64().is_none() {
                spec["status"] = json!(200);
            }
            ("url".into(), spec)
        }
        "file" if has("path") => {
            if spec["exists"].as_bool().is_none() {
                spec["exists"] = json!(true);
            }
            ("file".into(), spec)
        }
        "db" if has("query") && has("db") => ("db".into(), spec),
        "eyes" => ("eyes".into(), json!({"text": text})),
        _ => ("words".into(), json!({"text": text})),
    }
}

/// Takes the judge's answer: the open steps' parents, needs and checks are set as it says, its new parts are added,
/// and its reading goes into its log and the timeline. An answer that cannot be read changes nothing (Err).
pub fn take(db: &Db, plan_id: i64, plan_text: &str, answer: &str) -> Result<Read, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let v = crate::plan::js::json_in(answer)
        .filter(|v| v["steps"].is_array())
        .ok_or_else(|| {
            format!(
                "The judge's reading of the plan could not be read: {}",
                answer.trim()
            )
        })?;
    let steps = db::steps(db, plan_id).map_err(e)?;
    let by_number: HashMap<String, &Step> = steps.iter().map(|s| (s.number.clone(), s)).collect();
    let new_numbers: HashSet<String> = v["new_steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| num(&n["number"]))
        .filter(|n| !by_number.contains_key(n))
        .collect();
    let known = |n: &str| by_number.contains_key(n) || new_numbers.contains(n);

    // Parents first, kept only when they make no loop.
    let mut parent_of: HashMap<String, Option<String>> = steps
        .iter()
        .map(|s| {
            let p = s
                .parent_id
                .and_then(|id| steps.iter().find(|x| x.id == id))
                .map(|x| x.number.clone());
            (s.number.clone(), p)
        })
        .collect();
    let given: Vec<&Value> = v["steps"].as_array().into_iter().flatten().collect();
    for g in &given {
        let Some(n) = num(&g["number"]) else { continue };
        if !by_number.get(&n).is_some_and(|s| open(s)) {
            continue;
        }
        let p = num(&g["parent"]).filter(|p| *p != n && by_number.contains_key(p));
        parent_of.insert(n, p);
    }
    let loops = |start: &str, parent_of: &HashMap<String, Option<String>>| {
        let mut seen = HashSet::new();
        let mut at = start.to_string();
        while let Some(Some(p)) = parent_of.get(&at) {
            if !seen.insert(at.clone()) || p == start {
                return true;
            }
            at = p.clone();
        }
        false
    };
    let numbers: Vec<String> = parent_of.keys().cloned().collect();
    for n in numbers {
        if loops(&n, &parent_of) {
            parent_of.insert(n, None);
        }
    }

    let mut read = Read {
        notes: v["notes"].as_str().unwrap_or_default().trim().to_string(),
        ..Default::default()
    };
    for g in &given {
        let Some(n) = num(&g["number"]) else { continue };
        let Some(s) = by_number.get(&n).filter(|s| open(s)) else {
            continue;
        };
        let parent_id = parent_of
            .get(&n)
            .cloned()
            .flatten()
            .and_then(|p| by_number.get(&p).map(|x| x.id));
        let needs: Vec<String> = strs(&g["needs"])
            .into_iter()
            .filter(|x| *x != n && known(x))
            .collect();
        db.conn()
            .execute(
                "UPDATE v2_steps SET parent_id = ?2, needs = ?3 WHERE id = ?1",
                params![
                    s.id,
                    parent_id,
                    serde_json::to_string(&needs).unwrap_or_default()
                ],
            )
            .map_err(e)?;
        if let Some(cs) = g["checks"].as_array() {
            for old in db::checks(db, plan_id, Some(s.id)).map_err(e)? {
                db::check_remove(db, old.id).map_err(e)?;
            }
            for c in cs {
                let (kind, spec) = check_of(c);
                db::check_add(db, plan_id, Some(s.id), &kind, &spec).map_err(e)?;
                read.checks += 1;
            }
        }
        read.steps += 1;
    }
    // Parts go after their parent in the order given.
    let mut after: HashMap<i64, i64> = HashMap::new();
    for g in v["new_steps"].as_array().into_iter().flatten() {
        let Some(n) = num(&g["number"]).filter(|n| new_numbers.contains(n)) else {
            continue;
        };
        let Some(parent) = num(&g["parent"]).and_then(|p| by_number.get(&p).copied()) else {
            continue;
        };
        let step = db::step_add_after(
            db,
            plan_id,
            *after.get(&parent.id).unwrap_or(&parent.id),
            &db::NewStep {
                number: n.clone(),
                title: g["title"].as_str().unwrap_or(&n).trim().to_string(),
                section: parent.section.clone(),
                status: Some(Status::Open),
                details: strs(&g["details"]),
                model: parent.model.clone(),
                needs: strs(&g["needs"])
                    .into_iter()
                    .filter(|x| *x != n && known(x))
                    .collect(),
                parent_id: Some(parent.id),
                ..Default::default()
            },
        )
        .map_err(e)?;
        after.insert(parent.id, step.id);
        for c in g["checks"].as_array().into_iter().flatten() {
            let (kind, spec) = check_of(c);
            db::check_add(db, plan_id, Some(step.id), &kind, &spec).map_err(e)?;
            read.checks += 1;
        }
        read.new_steps += 1;
    }
    let line = format!(
        "the judge read the plan: {} steps set up, {} new parts, {} checks{}",
        read.steps,
        read.new_steps,
        read.checks,
        if read.notes.is_empty() {
            String::new()
        } else {
            format!("; {}", read.notes)
        }
    );
    runjudge::note(db, plan_id, None, None, READ_KIND, &line).map_err(e)?;
    read.reopened = reopen_set_aside(db, plan_id).map_err(e)?.len();
    db::plan_set_md_hash(db, plan_id, &super::import::text_hash(plan_text)).map_err(e)?;
    db::timeline_add(
        db,
        plan_id,
        None,
        None,
        "judge",
        READ_EVENT,
        &line,
        &json!({"steps": read.steps, "new_steps": read.new_steps, "checks": read.checks}),
    )
    .map_err(e)?;
    Ok(read)
}

#[cfg(test)]
#[path = "judgeread_tests.rs"]
mod tests;
