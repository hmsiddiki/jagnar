//! PLAN-SLIM step 4: the plan's notes folder. The run's memory lives in files, not in sessions: every session starts
//! small, reads a short index and opens only the part it needs. The runner writes all of it from what it knows for
//! certain (the steps, their tries, checks, decisions, handovers and the timeline); agents add their part through the
//! handover they already write.
//!
//! The folder is the plan's log folder (`guidance::log_dir`, `.jagnar/plan-logs/<plan stem>/`), which already counts as
//! the plan's own files: it is left out of step diffs (snapshots keep nothing under `.jagnar/`), and so out of lane
//! clashes, the secret scan and the reviews.
//!
//! - `INDEX.md`: one line per plan section, pointing at the index part(s) that hold its steps;
//! - `index-part<k>.md`: one line per step (number, status, one-line summary, links), at most `PART_LINES` lines each;
//!   steps go into parts in plan order, so the lines of earlier parts do not move when steps are added at the end;
//! - `steps/<n>.index.md`: one line per item, each linking to its section in `steps/<n>.details.md`;
//! - `CHANGELOG.md`: the list of changelog parts; `changelog-part<k>.md`: one line per timeline change, what, when, why.

use super::db::{self, Event, Res, Status, Step};
use super::tools::HANDOVER_PARTS;
use crate::store::Db;
use serde_json::Value;
use std::path::Path;

/// Step lines per index part: a part over this starts a new one.
pub const PART_LINES: usize = 40;
/// Changelog lines per part.
pub const CHANGELOG_LINES: usize = 300;

/// The notes folder of a plan, relative to the project.
pub fn dir(plan_file: &str) -> String {
    crate::plan::guidance::log_dir(plan_file)
}

/// A step number made safe for a file name ("12a" stays "12a").
pub(super) fn file_no(number: &str) -> String {
    number
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn when(secs: i64) -> String {
    let s = crate::backups::stamp(secs.max(0) as u64);
    // 2026-11-12-083005 -> 2026-11-12 08:30 UTC
    if s.len() >= 15 {
        format!("{} {}:{} UTC", &s[..10], &s[11..13], &s[13..15])
    } else {
        s
    }
}

/// One line of text: newlines folded, cut at `max` characters on a char boundary.
fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{cut}...")
}

fn mark(status: Status) -> &'static str {
    match status {
        Status::Done => "[x]",
        Status::Working => "[-]",
        Status::SetAside | Status::Waiting => "[!]",
        Status::Dropped | Status::Skipped => "[~]",
        Status::Open => "[ ]",
    }
}

fn summary(step: &Step) -> String {
    if !step.done_note.is_empty() {
        one_line(&step.done_note, 120)
    } else if !step.goal.is_empty() {
        one_line(&step.goal, 120)
    } else {
        one_line(&step.note, 120)
    }
}

/// The text of a handover part (a string or a list of strings).
fn part_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => format!("- {}", s.trim()),
                o => format!("- {o}"),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        o => o.to_string(),
    }
}

/// All files of the folder, as (path relative to the notes folder, text).
pub fn render(db: &Db, plan_id: i64) -> Res<Vec<(String, String)>> {
    let steps: Vec<Step> = db::steps(db, plan_id)?
        .into_iter()
        .filter(|s| !s.archived)
        .collect();
    let events = db::timeline(db, plan_id, 0)?;
    let index = super::index::load(db, plan_id)?;
    let mut out = Vec::new();

    // Index parts, in plan order.
    let mut parts: Vec<Vec<String>> = Vec::new();
    let mut section_parts: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let k = i / PART_LINES;
        if parts.len() <= k {
            parts.push(Vec::new());
        }
        let no = file_no(&s.number);
        parts[k].push(format!(
            "- {} **{}. {}** ({}) {} [index](steps/{no}.index.md) [details](steps/{no}.details.md)",
            mark(s.status),
            s.number,
            one_line(&s.title, 80),
            s.status.as_str(),
            summary(s),
        ));
        let section = if s.section.is_empty() {
            "(no section)".to_string()
        } else {
            s.section.clone()
        };
        match section_parts.iter_mut().find(|(n, _)| *n == section) {
            Some((_, ks)) if !ks.contains(&(k + 1)) => ks.push(k + 1),
            Some(_) => {}
            None => section_parts.push((section, vec![k + 1])),
        }
    }
    let mut idx = String::from(
        "# Plan notes\n\nWritten by the runner. One line per plan section; each part lists its steps with links to \
         their notes. CHANGELOG.md lists what changed, when and why.\n\n",
    );
    for (name, ks) in &section_parts {
        let links: Vec<String> = ks
            .iter()
            .map(|k| format!("[part {k}](index-part{k}.md)"))
            .collect();
        idx.push_str(&format!("- {name}: {}\n", links.join(", ")));
    }
    idx.push_str("- Changelog: [CHANGELOG.md](CHANGELOG.md)\n");
    out.push(("INDEX.md".to_string(), idx));
    for (k, lines) in parts.iter().enumerate() {
        out.push((
            format!("index-part{}.md", k + 1),
            format!("# Steps, part {}\n\n{}\n", k + 1, lines.join("\n")),
        ));
    }

    // Each step's index and details.
    for s in &steps {
        let (i, d) = step_files(db, plan_id, s, &events, index.as_ref())?;
        let no = file_no(&s.number);
        out.push((format!("steps/{no}.index.md"), i));
        out.push((format!("steps/{no}.details.md"), d));
    }

    // The changelog, in parts that never change once full.
    let number_of = |id: Option<i64>| {
        id.and_then(|id| steps.iter().find(|s| s.id == id))
            .map(|s| format!("step {}", s.number))
            .unwrap_or_else(|| "plan".to_string())
    };
    let lines: Vec<String> = events
        .iter()
        .map(|e| {
            format!(
                "- {} {} {}: {} ({})",
                when(e.at),
                number_of(e.step_id),
                e.event,
                one_line(&e.reason, 200),
                e.actor
            )
        })
        .collect();
    let chunks: Vec<&[String]> = lines.chunks(CHANGELOG_LINES).collect();
    let mut log =
        String::from("# Changelog\n\nOne line per change: when, which step, what, why (who).\n\n");
    for (k, c) in chunks.iter().enumerate() {
        let first = c
            .first()
            .map(|l| l[2..].chars().take(20).collect::<String>());
        log.push_str(&format!(
            "- [part {}](changelog-part{}.md): {} lines from {}\n",
            k + 1,
            k + 1,
            c.len(),
            first.unwrap_or_default().trim()
        ));
        out.push((
            format!("changelog-part{}.md", k + 1),
            format!("# Changelog, part {}\n\n{}\n", k + 1, c.join("\n")),
        ));
    }
    out.push(("CHANGELOG.md".to_string(), log));
    Ok(out)
}

/// A step's index (one line per item, linking to its section) and details.
fn step_files(
    db: &Db,
    plan_id: i64,
    s: &Step,
    events: &[Event],
    index: Option<&super::index::Index>,
) -> Res<(String, String)> {
    let no = file_no(&s.number);
    let mut items: Vec<(&str, &str, String, String)> = Vec::new(); // (anchor, title, one-line, body)

    let outcome = if s.done_note.is_empty() {
        format!("Status: {}.", s.status.as_str())
    } else {
        format!("Status: {}. {}", s.status.as_str(), s.done_note)
    };
    items.push(("outcome", "Outcome", one_line(&outcome, 140), outcome));

    let files: Vec<String> = index
        .and_then(|ix| ix.learned.get(&s.id))
        .cloned()
        .unwrap_or_default();
    if !files.is_empty() {
        items.push((
            "files",
            "Files changed",
            one_line(&files.join(", "), 140),
            files
                .iter()
                .map(|f| format!("- {f}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }

    let tries = db::attempts(db, s.id)?;
    if !tries.is_empty() {
        let body = tries
            .iter()
            .map(|a| {
                let checks = match a.checks_after {
                    Some(after) => format!("checks {} -> {after}", a.checks_before),
                    None => format!("checks {} before", a.checks_before),
                };
                format!(
                    "- try {}{} on {}: {} ({checks}); {} tokens in, {} out, {} cache read; ${:.2}; {}",
                    a.try_no,
                    if a.piece > 0 { format!(" piece {}", a.piece) } else { String::new() },
                    if a.model.is_empty() { "-" } else { &a.model },
                    if a.outcome.is_empty() { "running" } else { &a.outcome },
                    a.usage.input_tokens,
                    a.usage.output_tokens,
                    a.usage.cache_read_tokens,
                    a.cost,
                    when(a.started_at)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let last = tries.last().unwrap();
        let cost: f64 = tries.iter().map(|a| a.cost).sum();
        items.push((
            "tries",
            "Tries, checks and the meter",
            format!(
                "{} tries, last: {}; ${cost:.2} in all",
                tries.len(),
                if last.outcome.is_empty() {
                    "running"
                } else {
                    &last.outcome
                }
            ),
            body,
        ));
    }

    let decisions: Vec<db::Grant> = db::decisions_for(db, plan_id, Some(s.id))?
        .into_iter()
        .filter(|g| g.step_id == Some(s.id))
        .collect();
    if !decisions.is_empty() {
        let body = decisions
            .iter()
            .map(|g| {
                format!(
                    "- {}{} {} {} ({}, by {}{}): {}",
                    if g.said_no { "NO: " } else { "" },
                    g.action,
                    g.target_kind,
                    g.target,
                    g.scope,
                    g.granted_by,
                    if g.words.is_empty() {
                        String::new()
                    } else {
                        format!(", \"{}\"", one_line(&g.words, 200))
                    },
                    g.why
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        items.push((
            "decisions",
            "Decisions and grants",
            format!("{} decisions", decisions.len()),
            body,
        ));
    }

    let own: Vec<&Event> = events.iter().filter(|e| e.step_id == Some(s.id)).collect();
    let owner: Vec<&&Event> = own.iter().filter(|e| e.actor == "owner").collect();
    if !owner.is_empty() {
        items.push((
            "owner",
            "Owner answers",
            one_line(&owner.last().unwrap().reason, 140),
            owner
                .iter()
                .map(|e| format!("- {} {}: {}", when(e.at), e.event, e.reason.trim()))
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }

    if let Some((_, body)) = db::handover_latest(db, s.id)? {
        let parts: Vec<String> = HANDOVER_PARTS
            .iter()
            .filter_map(|(key, title)| {
                let t = part_text(&body[*key]);
                (!t.is_empty()).then(|| format!("**{title}**\n\n{t}"))
            })
            .collect();
        let next = part_text(&body["next_action"]);
        items.push((
            "handover",
            "The agent's last handover",
            if next.is_empty() {
                "written".to_string()
            } else {
                format!("next: {}", one_line(&next, 120))
            },
            parts.join("\n\n"),
        ));
    }

    if !own.is_empty() {
        items.push((
            "timeline",
            "Timeline",
            format!(
                "{} lines, last: {}",
                own.len(),
                one_line(&own.last().unwrap().reason, 100)
            ),
            own.iter()
                .map(|e| {
                    format!(
                        "- {} {} ({}): {}",
                        when(e.at),
                        e.event,
                        e.actor,
                        one_line(&e.reason, 300)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }

    let mut index_md = format!("# Step {}: {}\n\n", s.number, one_line(&s.title, 100));
    let mut details = format!(
        "# Step {}: {}, details\n\nWritten by the runner from its record. [Index]({no}.index.md)\n",
        s.number,
        one_line(&s.title, 100)
    );
    for (anchor, title, line, body) in &items {
        index_md.push_str(&format!(
            "- {title}: {line} [more]({no}.details.md#{anchor})\n"
        ));
        details.push_str(&format!(
            "\n<a id=\"{anchor}\"></a>\n## {title}\n\n{body}\n"
        ));
    }
    Ok((index_md, details))
}

/// Writes the folder under the project root. Only files whose text changed are written (each through a temporary
/// file and a rename, so a reader never sees half a file).
pub fn write(db: &Db, plan_id: i64, root: &Path, plan_file: &str) -> Result<usize, String> {
    if plan_file.is_empty() {
        return Ok(0);
    }
    let base = root.join(dir(plan_file));
    let files = render(db, plan_id).map_err(|e| e.to_string())?;
    let mut written = 0;
    for (rel, text) in files {
        let path = base.join(&rel);
        if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let tmp = path.with_extension("md.tmp");
        std::fs::write(&tmp, &text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
        written += 1;
    }
    Ok(written)
}

/// The most characters one notes answer gives (about 3k tokens, as index-first reading): a bigger step's "all" is
/// answered with its index and the size of each section, a bigger section with its newest lines. "step <n> whole" and
/// "step <n> <section> whole" give it all anyway.
pub const ANSWER_LIMIT: usize = super::index_first::WHOLE_READ_LIMIT;

/// What the notes tool answers: `INDEX.md` when `what` is empty, an index part ("part 2"), a step's index ("step
/// 12"), one section of a step's details ("step 12 handover"), the changelog list or a changelog part.
pub fn read(root: &Path, plan_file: &str, what: &str) -> Result<String, String> {
    let base = root.join(dir(plan_file));
    let words: Vec<&str> = what.split_whitespace().collect();
    let file = |rel: String| {
        std::fs::read_to_string(base.join(&rel))
            .map_err(|_| format!("No notes file {rel} yet (the runner writes them as steps move)."))
    };
    let details = |n: &str| file(format!("steps/{}.details.md", file_no(n)));
    match words.as_slice() {
        [] => file("INDEX.md".into()),
        ["part", k] => file(format!("index-part{k}.md")),
        ["changelog"] => file("CHANGELOG.md".into()),
        ["changelog", k] => file(format!("changelog-part{k}.md")),
        ["step", n] => file(format!("steps/{}.index.md", file_no(n))),
        ["step", n, "whole"] => details(n),
        ["step", n, "all"] => {
            let text = details(n)?;
            if text.chars().count() <= ANSWER_LIMIT {
                return Ok(text);
            }
            let index = file(format!("steps/{}.index.md", file_no(n))).unwrap_or_default();
            let sizes: Vec<String> = sections(&text)
                .iter()
                .map(|(id, body)| format!("- \"step {n} {id}\": about {} characters", body.chars().count()))
                .collect();
            Ok(format!(
                "Step {n}'s details are {} characters, so here is its index and the size of each section; ask for the \
                 section you need (\"step {n} whole\" gives all of it in one answer).\n\n{}\n\nSections:\n{}",
                text.chars().count(),
                index.trim(),
                sizes.join("\n")
            ))
        }
        ["step", n, section] | ["step", n, section, "whole"] => {
            let text = details(n)?;
            let Some((_, body)) = sections(&text).into_iter().find(|(id, _)| id == section) else {
                return Err(format!(
                    "Step {n} has no section \"{section}\"; its index lists the sections it has."
                ));
            };
            if words.len() == 4 || body.chars().count() <= ANSWER_LIMIT {
                return Ok(body);
            }
            // The newest lines (a timeline grows at its end), as many as fit.
            let lines: Vec<&str> = body.lines().collect();
            let (mut kept, mut size) = (0, 0);
            for l in lines.iter().rev() {
                if size + l.chars().count() + 1 > ANSWER_LIMIT {
                    break;
                }
                size += l.chars().count() + 1;
                kept += 1;
            }
            Ok(format!(
                "(The newest {kept} of its {} lines; \"step {n} {section} whole\" gives all of them.)\n{}",
                lines.len(),
                lines[lines.len() - kept..].join("\n")
            ))
        }
        _ => Err(
            "Ask for nothing (INDEX.md), \"part <k>\", \"step <n>\", \"step <n> <section>\", \"step <n> all\", \
             \"changelog\" or \"changelog <k>\"."
                .into(),
        ),
    }
}

/// The sections of a step's details file: each `<a id="...">` anchor's id and its text up to the next one.
fn sections(text: &str) -> Vec<(String, String)> {
    let mark = "<a id=\"";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(mark) {
        let after = &rest[at + mark.len()..];
        let Some(q) = after.find("\"></a>") else {
            break;
        };
        let id = after[..q].to_string();
        let body = &after[q + "\"></a>".len()..];
        let end = body.find(&format!("\n{mark}")).unwrap_or(body.len());
        out.push((id, body[..end].trim().to_string()));
        rest = &body[end..];
    }
    out
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
