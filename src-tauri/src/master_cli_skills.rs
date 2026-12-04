// Stage K: skills from a terminal (`jagnar-master skill ...`): list, read, approve, practise, and lessons
// ("watch me" from a terminal while the owner works at that machine's screen).

use super::cli::call;
use super::{Value, json};
use std::path::Path;

const USAGE: &str = "Usage: jagnar-master skill [list] [--all]
       jagnar-master skill show | approve | proven | rm <number or name>
       jagnar-master skill allow <number or name> send,delete   (only after a proven run; \"none\" clears it)
       jagnar-master skill practice <number or name> [\"<what to do this time>\"]
       jagnar-master skill watch            starts a lesson: do the job on this machine's screen
       jagnar-master skill done [\"<name>\"]  ends it; Jagnar writes the steps as a suggested skill
       jagnar-master skill cancel           ends a lesson without writing anything";

fn find(list: &[Value], key: &str) -> Result<Value, String> {
    if let Ok(n) = key.parse::<usize>()
        && n >= 1
        && n <= list.len()
    {
        return Ok(list[n - 1].clone());
    }
    let k = key.trim().to_lowercase();
    list.iter()
        .find(|s| s["name"].as_str().unwrap_or("").to_lowercase() == k)
        .cloned()
        .ok_or_else(|| format!("No skill \"{key}\" (see `jagnar-master skill list --all`)."))
}

fn line(i: usize, s: &Value) -> String {
    let allow: Vec<&str> = s["allow"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    format!(
        "{}. {}{} (runs {}, proven {}){}",
        i + 1,
        s["name"].as_str().unwrap_or(""),
        if s["status"] == "suggested" {
            " [suggested: read and approve it]"
        } else {
            ""
        },
        s["runs"],
        s["proven"],
        if allow.is_empty() {
            String::new()
        } else {
            format!("; allowed without asking: {}", allow.join(", "))
        }
    )
}

pub fn skills_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let all = || -> Result<Vec<Value>, String> {
        Ok(call(dir, "skills_list", json!({"suggested": true}))?
            .as_array()
            .cloned()
            .unwrap_or_default())
    };
    let word = |i: usize| args.get(i).cloned().unwrap_or_default();
    match args.first().map(String::as_str) {
        None | Some("list") | Some("--all") => {
            let list = all()?;
            if list.is_empty() {
                println!(
                    "No skills yet. Teach one: jagnar-master skill watch, do the job, then jagnar-master skill done."
                );
            }
            for (i, s) in list.iter().enumerate() {
                println!("{}", line(i, s));
            }
        }
        Some("show") => {
            let s = find(&all()?, &word(1))?;
            println!(
                "{}\n\n{}",
                line(0, &s).trim_start_matches("1. "),
                s["steps"].as_str().unwrap_or("")
            );
        }
        Some(c @ ("approve" | "proven" | "rm")) => {
            let s = find(&all()?, &word(1))?;
            let cmd = match c {
                "approve" => "skills_approve",
                "proven" => "skills_proven",
                _ => "skills_remove",
            };
            call(dir, cmd, json!({"id": s["id"]}))?;
            println!(
                "{} \"{}\".",
                match c {
                    "approve" => "Approved",
                    "proven" => "Marked a proven run of",
                    _ => "Removed",
                },
                s["name"].as_str().unwrap_or("")
            );
        }
        Some("allow") => {
            let s = find(&all()?, &word(1))?;
            let what = word(2);
            let allow: Vec<String> = if what.trim() == "none" {
                vec![]
            } else {
                what.split(',')
                    .map(|w| w.trim().to_string())
                    .filter(|w| !w.is_empty())
                    .collect()
            };
            let got = call(dir, "skills_allow", json!({"id": s["id"], "allow": allow}))?;
            println!("{}", line(0, &got).trim_start_matches("1. "));
        }
        Some("practice") => {
            let s = find(&all()?, &word(1))?;
            let r = call(
                dir,
                "skills_practice",
                json!({"id": s["id"], "goal": word(2)}),
            )?;
            println!(
                "Practising \"{}\" on the screen now (job {}). Hands off the mouse; moving it stops the job.",
                s["name"].as_str().unwrap_or(""),
                r["id"].as_str().unwrap_or("")
            );
        }
        Some("watch") => {
            call(dir, "skills_watch_start", json!({}))?;
            println!(
                "Watching. Do the job on this machine's screen; say what you do if you like. Then: jagnar-master skill done \"<name>\"."
            );
        }
        Some("done") => {
            let r = call(dir, "skills_watch_stop", json!({"name": word(1)}))?;
            println!(
                "Lesson ended ({} notes). Jagnar is writing the steps; the skill arrives as a suggestion in the Inbox and in `jagnar-master skill list`.",
                r["lines"]
            );
        }
        Some("cancel") => {
            call(dir, "skills_watch_cancel", json!({}))?;
            println!("Lesson ended; nothing was written.");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
