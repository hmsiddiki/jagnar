// A master's tasks and reminders from its own terminal (T1, T2): `jagnar-master task list | add | run | pause |
// resume | rm | history`. A thin client of the running service with the tasks_* commands a window sends, so a task
// added here shows in every window that shows this machine, and its timer is the master's.
//
// Tasks are numbered in the list's own order and each also shows the start of its id; either one picks it.

use super::cli::call;
use super::{Value, json};
use crate::tasks;
use jiff::tz::TimeZone;
use std::path::Path;

const USAGE: &str = "Usage: jagnar-master task list
       jagnar-master task add --remind <text> (--at <time> | --every <n>m|h|d | --daily HH:MM [--days 1,2,5])
       jagnar-master task add --command <command> [--command <next> …] [--title <t>] [--project <name or id>]
                              [--at <time> | --every <n>m|h|d | --daily HH:MM [--days mon,fri]] [--missed once|skip]
                              [--minutes <time limit per command>]
       jagnar-master task add --plan <file> [--steps 2-4] [--budget <$>] [--no-check] [--plan <next> …]
                              --project <name or id> [time options as above]
       jagnar-master task add --agent \"<what to do>\" [--budget <$>] [--project <name or id>] [time options]
       jagnar-master task add --screen \"<what to do on the screen>\" [--skill <skill name>] [time options]
       jagnar-master task add --offscreen \"<what to do on web pages>\" [--skill <skill name>] [time options]
       jagnar-master task run | stop | pause | resume | rm | history <number or id>
       jagnar-master task snooze <number or id> <time>
A time is 18:30, 45m, 2h, 1d or 2026-12-04 09:00. A task with no time runs only when asked (task run).
Jobs run in the order typed (--command, --plan and --agent may mix); --steps, --budget and --no-check belong to
the --plan or --agent just before them. A plan job starts as `plan run` does (the project's last start). Agent
work with no --project works in the task's own folder.";

/// Each `--flag` with its value, in order (a flag may repeat).
type Flags = Vec<(String, String)>;

/// The value after each `--flag` (a flag may repeat), the words that are not flags, and refused unknown flags.
fn flags(args: &[String]) -> Result<(Flags, Vec<String>), String> {
    const VALUED: [&str; 19] = [
        "--data",
        "--screen",
        "--offscreen",
        "--skill",
        "--remind",
        "--command",
        "--plan",
        "--agent",
        "--steps",
        "--budget",
        "--title",
        "--project",
        "--at",
        "--every",
        "--daily",
        "--days",
        "--missed",
        "--minutes",
        "--in",
    ];
    let (mut set, mut words) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if VALUED.contains(&a.as_str()) {
            let v = args
                .get(i + 1)
                .ok_or_else(|| format!("{a} needs a value.\n{USAGE}"))?;
            set.push((a.clone(), v.clone()));
            i += 2;
        } else if a == "--no-check" {
            set.push((a.clone(), String::new()));
            i += 1;
        } else if a.starts_with("--") {
            return Err(format!("Unknown option {a}.\n{USAGE}"));
        } else {
            words.push(a.clone());
            i += 1;
        }
    }
    Ok((set, words))
}

fn one<'a>(set: &'a [(String, String)], name: &str) -> Option<&'a str> {
    set.iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// "12h" → 720 minutes.
fn every_minutes(v: &str) -> Result<u32, String> {
    let v = v.trim().to_ascii_lowercase();
    let at = v.find(|c: char| !c.is_ascii_digit()).unwrap_or(v.len());
    let n: u32 = v[..at]
        .parse()
        .map_err(|_| format!("--every {v}: a number and m, h or d, like 12h."))?;
    let per = match v[at..].trim() {
        "m" | "min" => 1,
        "h" => 60,
        "d" => 24 * 60,
        _ => return Err(format!("--every {v}: a number and m, h or d, like 12h.")),
    };
    (n > 0)
        .then_some(n * per)
        .ok_or_else(|| "--every needs more than 0.".into())
}

/// "1,2,5", "1-5" or "mon,fri" → 1 (Monday) … 7 (Sunday).
fn days(v: &str) -> Result<Vec<u8>, String> {
    const NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let mut out = Vec::new();
    for part in v
        .split(',')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
    {
        let day = |s: &str| -> Option<u8> {
            s.parse::<u8>()
                .ok()
                .filter(|d| (1..=7).contains(d))
                .or_else(|| {
                    NAMES
                        .iter()
                        .position(|n| s.starts_with(n))
                        .map(|i| i as u8 + 1)
                })
        };
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b) = (day(a), day(b));
                let (Some(a), Some(b)) = (a, b) else {
                    return Err(format!("--days {v}: like 1-5 or mon,fri."));
                };
                out.extend(a.min(b)..=a.max(b));
            }
            None => {
                out.push(day(&part).ok_or_else(|| format!("--days {v}: like 1-5 or mon,fri."))?)
            }
        }
    }
    Ok(out)
}

/// The jobs of a typed `add`, in the order typed: `--command`, `--plan <file>`, `--agent <words>`. `--steps`,
/// `--budget` and `--no-check` belong to the plan or agent job typed just before them. Plan and agent jobs get their
/// project (`--project`) from the caller: here it is left empty.
fn typed_jobs(set: &[(String, String)]) -> Result<Vec<Value>, String> {
    let minutes = one(set, "--minutes")
        .map(|m| {
            m.parse::<u32>()
                .map_err(|_| "--minutes is a number of minutes.".to_string())
        })
        .transpose()?;
    let mut jobs: Vec<Value> = Vec::new();
    for (k, v) in set {
        let last = jobs
            .last_mut()
            .filter(|j| j["kind"] == "plan" || j["kind"] == "agent");
        match k.as_str() {
            "--command" => {
                let mut j = json!({"kind": "command", "command": v});
                if let Some(m) = minutes {
                    j["minutes"] = json!(m);
                }
                jobs.push(j);
            }
            "--plan" => {
                jobs.push(json!({"kind": "plan", "projectId": "", "file": v, "check": true}))
            }
            "--agent" => jobs.push(json!({"kind": "agent", "projectId": "", "prompt": v})),
            "--screen" => jobs.push(json!({"kind": "screen", "goal": v})),
            // In Jagnar's own headless browser: web pages only, never asks first, never waits.
            "--offscreen" => jobs.push(json!({"kind": "screen", "goal": v, "offscreen": true})),
            "--skill" => {
                let j = jobs
                    .last_mut()
                    .filter(|j| j["kind"] == "screen")
                    .ok_or("--skill goes after the --screen or --offscreen it belongs to.")?;
                j["skill"] = json!(v);
            }
            "--steps" => {
                let j = last
                    .filter(|j| j["kind"] == "plan")
                    .ok_or("--steps goes after the --plan it belongs to.")?;
                j["steps"] = json!(v);
            }
            "--budget" => {
                let j = last.ok_or("--budget goes after the --plan or --agent it belongs to.")?;
                let b: f64 = v
                    .trim()
                    .trim_start_matches('$')
                    .parse()
                    .ok()
                    .filter(|b: &f64| b.is_finite() && *b >= 0.0)
                    .ok_or_else(|| format!("--budget {v}: a number of dollars, like 2.50."))?;
                j["budget"] = json!(b);
            }
            "--no-check" => {
                let j = last
                    .filter(|j| j["kind"] == "plan")
                    .ok_or("--no-check goes after the --plan it belongs to.")?;
                j["check"] = json!(false);
            }
            _ => {}
        }
    }
    Ok(jobs)
}

/// Whether a task's jobs need a project (a plan is a project's file; agent work may run without one).
fn needs_project(task: &Value) -> bool {
    task["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|j| j["kind"] == "plan")
}

/// Puts the task's project on it and on its plan and agent jobs.
fn set_project(task: &mut Value, id: &Value) {
    task["projectId"] = id.clone();
    for j in task["jobs"].as_array_mut().into_iter().flatten() {
        if j["kind"] == "plan" || j["kind"] == "agent" {
            j["projectId"] = id.clone();
        }
    }
}

/// The task a typed `add` describes.
pub fn new_task(set: &[(String, String)], now: i64, zone: &TimeZone) -> Result<Value, String> {
    let remind = one(set, "--remind");
    let jobs = typed_jobs(set)?;
    let (kind, jobs) = match (remind, jobs.is_empty()) {
        (Some(_), false) => {
            return Err("A reminder is a message; a task runs jobs. Give one or the other.".into());
        }
        (Some(text), true) => ("reminder", json!([{"kind": "remind", "text": text}])),
        (None, false) => ("task", Value::Array(jobs)),
        (None, true) => {
            return Err(format!(
                "What should it do? --remind <text>, or --command, --plan, --agent, --screen or --offscreen.\n{USAGE}"
            ));
        }
    };
    let at = one(set, "--at").or(one(set, "--in"));
    let schedule = match (at, one(set, "--every"), one(set, "--daily")) {
        (Some(t), None, None) => json!({"kind": "once", "at": tasks::parse_time(t, now, zone)
            .ok_or_else(|| format!("--at {t}: not a time I can read. Try 18:30, 45m, 2h, 1d or 2026-12-04 09:00."))?}),
        (start, Some(e), None) => {
            let from = match start {
                Some(t) => tasks::parse_time(t, now, zone)
                    .ok_or_else(|| format!("--at {t}: not a time I can read."))?,
                None => now,
            };
            json!({"kind": "every", "minutes": every_minutes(e)?, "from": from})
        }
        (None, None, Some(time)) => {
            json!({"kind": "daily", "time": time, "days": days(one(set, "--days").unwrap_or(""))?})
        }
        (None, None, None) if kind == "task" => json!({"kind": "manual"}),
        (None, None, None) => {
            return Err("When? --at <time>, --every <n>m|h|d or --daily HH:MM.".into());
        }
        _ => {
            return Err(
                "Give one time: --at, --every (with --at as its first time) or --daily.".into(),
            );
        }
    };
    let mut task = json!({"kind": kind, "jobs": jobs, "schedule": schedule});
    if let Some(t) = one(set, "--title") {
        task["title"] = json!(t);
    }
    if let Some(m) = one(set, "--missed") {
        task["missed"] = json!(m);
    }
    Ok(task)
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// "every 12 h", "daily 09:00 Mon-Fri", "once", "when asked".
pub fn when_text(s: &Value) -> String {
    match s["kind"].as_str() {
        Some("every") => {
            let m = s["minutes"].as_u64().unwrap_or(0);
            if m.is_multiple_of(24 * 60) {
                format!("every {} d", m / (24 * 60))
            } else if m.is_multiple_of(60) {
                format!("every {} h", m / 60)
            } else {
                format!("every {m} min")
            }
        }
        Some("daily") => {
            const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
            let days: Vec<&str> = s["days"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|d| d.as_u64())
                        .filter_map(|d| NAMES.get(d as usize - 1).copied())
                        .collect()
                })
                .unwrap_or_default();
            let time = s["time"].as_str().unwrap_or("");
            if days.is_empty() {
                format!("daily {time}")
            } else {
                format!("{time} {}", days.join(","))
            }
        }
        Some("once") => "once".into(),
        _ => "when asked".into(),
    }
}

pub fn list_lines(all: &[Value], zone: &TimeZone) -> Vec<String> {
    if all.is_empty() {
        return vec!["No tasks or reminders yet. Add one: jagnar-master task add --remind \"call the bank\" --at 17:00".into()];
    }
    all.iter()
        .enumerate()
        .map(|(i, t)| {
            let state = if t["running"] == true {
                "running"
            } else {
                t["state"].as_str().unwrap_or("")
            };
            let next = t["nextAt"]
                .as_i64()
                .filter(|_| state != "paused")
                .map(|at| tasks::clock(at, zone));
            let last = match t["lastOk"].as_bool() {
                Some(true) => "  last: done",
                Some(false) => "  last: FAILED",
                None if t["lastText"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("Stopped by you")) =>
                {
                    "  last: stopped"
                }
                None => "",
            };
            format!(
                "{:>3}. [{}] {}  ({}{})  [{state}]{last}  [{}]",
                i + 1,
                t["kind"].as_str().unwrap_or(""),
                t["title"].as_str().unwrap_or(""),
                when_text(&t["schedule"]),
                next.map(|n| format!(", next {n}")).unwrap_or_default(),
                short(t["id"].as_str().unwrap_or(""))
            )
        })
        .collect()
}

fn pick<'a>(all: &'a [Value], which: &str) -> Result<&'a Value, String> {
    let which = which.trim().trim_end_matches('.');
    if let Ok(n) = which.parse::<usize>() {
        return all
            .get(n.wrapping_sub(1))
            .ok_or_else(|| format!("There is no task {n}. See: jagnar-master task list"));
    }
    let found: Vec<&Value> = all
        .iter()
        .filter(|t| {
            which.len() >= 4
                && t["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&which.to_lowercase()))
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "No task has the id {which}. See: jagnar-master task list"
        )),
        _ => Err(format!(
            "{} tasks start with {which}; type more of the id.",
            found.len()
        )),
    }
}

/// `jagnar-master task …`.
pub fn tasks_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let (set, words) = flags(args)?;
    let zone = TimeZone::system();
    let list = || -> Result<Vec<Value>, String> {
        Ok(call(dir, "tasks_list", json!({}))?
            .as_array()
            .cloned()
            .unwrap_or_default())
    };
    let print = |lines: Vec<String>| lines.iter().for_each(|l| println!("{l}"));
    match words.first().map(String::as_str) {
        None | Some("list") => {
            print(list_lines(&list()?, &zone));
            Ok(())
        }
        Some("add") => {
            let mut task = new_task(&set, tasks::now_ms(), &zone)?;
            if let Some(p) = one(&set, "--project") {
                let projects = call(dir, "projects_list", json!({}))?;
                let found = projects
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| {
                        x["id"] == p
                            || x["name"]
                                .as_str()
                                .is_some_and(|n| n.eq_ignore_ascii_case(p))
                    })
                    .ok_or_else(|| {
                        format!("No project here is called {p}. See: jagnar-master projects")
                    })?;
                set_project(&mut task, &found["id"]);
            } else if needs_project(&task) {
                return Err("A plan job runs in a project: add --project <name or id>.".into());
            }
            let added = call(dir, "tasks_add", json!({"task": task}))?;
            let next = added["nextAt"].as_i64().map(|at| tasks::clock(at, &zone));
            println!(
                "Added: [{}] {} ({}{}).",
                added["kind"].as_str().unwrap_or(""),
                added["title"].as_str().unwrap_or(""),
                when_text(&added["schedule"]),
                next.map(|n| format!(", first at {n}")).unwrap_or_default()
            );
            Ok(())
        }
        Some(c @ ("run" | "stop" | "pause" | "resume" | "rm" | "history" | "snooze")) => {
            let which = words.get(1).ok_or_else(|| USAGE.to_string())?;
            let all = list()?;
            let t = pick(&all, which)?;
            let id = t["id"].clone();
            let title = t["title"].as_str().unwrap_or("");
            match c {
                "run" => {
                    let started = call(dir, "tasks_run_now", json!({"id": id}))?;
                    if started == false {
                        println!("{title}: still running from before.");
                    } else {
                        println!(
                            "{title}: started. See how it went: jagnar-master task history {which}"
                        );
                    }
                }
                "stop" => {
                    if call(dir, "tasks_stop", json!({"id": id}))? == true {
                        println!("{title}: stopping (its current job ends, the rest do not run).");
                    } else {
                        println!("{title} is not running.");
                    }
                }
                "pause" | "resume" => {
                    call(
                        dir,
                        if c == "pause" {
                            "tasks_pause"
                        } else {
                            "tasks_resume"
                        },
                        json!({"id": id}),
                    )?;
                    println!(
                        "{title}: {}.",
                        if c == "pause" { "paused" } else { "on again" }
                    );
                }
                "rm" => {
                    call(dir, "tasks_remove", json!({"id": id}))?;
                    println!("Removed: {title}.");
                }
                "snooze" => {
                    let when = words[2..].join(" ");
                    let t = call(dir, "tasks_snooze", json!({"id": id, "when": when}))?;
                    let at = t["nextAt"]
                        .as_i64()
                        .map(|a| tasks::clock(a, &zone))
                        .unwrap_or_default();
                    println!("{title}: back at {at}.");
                }
                _ => {
                    let runs = call(dir, "tasks_runs", json!({"id": id, "limit": 10}))?;
                    let runs = runs.as_array().cloned().unwrap_or_default();
                    if runs.is_empty() {
                        println!("{title} has not run yet.");
                    }
                    for r in runs {
                        let how = match (r["by"].as_str(), r["ok"].as_bool()) {
                            (Some("skipped"), _) => "skipped",
                            (_, None) if r["endedAt"].is_null() => "running",
                            (_, None) => "stopped",
                            (_, Some(true)) => "done",
                            (_, Some(false)) => "FAILED",
                        };
                        println!(
                            "{}  {how}{}",
                            tasks::clock(r["startedAt"].as_i64().unwrap_or(0), &zone),
                            if r["late"] == true { " (late)" } else { "" }
                        );
                        for j in r["report"].as_array().into_iter().flatten() {
                            let text = j["text"].as_str().unwrap_or("").trim();
                            if !text.is_empty() {
                                for line in text.lines().take(12) {
                                    println!("    {line}");
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        }
        Some(_) => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    const NOW: i64 = 1_796_292_000_000;

    #[test]
    fn a_typed_reminder_or_task_becomes_a_task() {
        let z = TimeZone::UTC;
        let r = new_task(
            &set(&[("--remind", "call the bank"), ("--at", "17:00")]),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(r["kind"], "reminder");
        assert_eq!(
            r["schedule"],
            json!({"kind": "once", "at": NOW + 7 * 3_600_000})
        );
        let t = new_task(
            &set(&[
                ("--command", "systemctl is-active postfix"),
                ("--command", "df -h"),
                ("--every", "12h"),
            ]),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(t["jobs"].as_array().unwrap().len(), 2);
        assert_eq!(
            t["schedule"],
            json!({"kind": "every", "minutes": 720, "from": NOW})
        );
        let d = new_task(
            &set(&[
                ("--command", "x"),
                ("--daily", "09:00"),
                ("--days", "mon-fri"),
            ]),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(d["schedule"]["days"], json!([1, 2, 3, 4, 5]));
        assert_eq!(
            new_task(&set(&[("--command", "x")]), NOW, &z).unwrap()["schedule"]["kind"],
            "manual"
        );
        assert!(new_task(&set(&[("--remind", "x")]), NOW, &z).is_err());
        assert!(
            new_task(
                &set(&[("--remind", "x"), ("--command", "y"), ("--at", "1h")]),
                NOW,
                &z
            )
            .is_err()
        );
        assert!(new_task(&set(&[("--remind", "x"), ("--at", "soon")]), NOW, &z).is_err());
        assert!(flags(&["add".into(), "--bogus".into()]).is_err());
    }

    #[test]
    fn typed_plan_and_agent_jobs_keep_their_order_and_options() {
        let z = TimeZone::UTC;
        let args: Vec<String> = [
            "add",
            "--plan",
            "A.md",
            "--steps",
            "2-4",
            "--no-check",
            "--command",
            "uptime",
            "--plan",
            "B.md",
            "--budget",
            "$2.5",
            "--agent",
            "tidy the readme",
            "--budget",
            "1",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (s, words) = flags(&args).unwrap();
        assert_eq!(words, ["add"]);
        let mut t = new_task(&s, NOW, &z).unwrap();
        assert_eq!(t["kind"], "task");
        assert!(needs_project(&t));
        set_project(&mut t, &json!("p1"));
        assert_eq!(
            t["jobs"],
            json!([
                {"kind": "plan", "projectId": "p1", "file": "A.md", "check": false, "steps": "2-4"},
                {"kind": "command", "command": "uptime"},
                {"kind": "plan", "projectId": "p1", "file": "B.md", "check": true, "budget": 2.5},
                {"kind": "agent", "projectId": "p1", "prompt": "tidy the readme", "budget": 1.0},
            ])
        );
        assert_eq!(t["projectId"], "p1");
        // Options with no plan or agent job before them are refused.
        assert!(new_task(&set(&[("--steps", "2"), ("--plan", "A.md")]), NOW, &z).is_err());
        assert!(new_task(&set(&[("--command", "x"), ("--budget", "1")]), NOW, &z).is_err());
        assert!(new_task(&set(&[("--agent", "x"), ("--steps", "1")]), NOW, &z).is_err());
        assert!(new_task(&set(&[("--plan", "A.md"), ("--budget", "lots")]), NOW, &z).is_err());
        assert!(new_task(&set(&[("--remind", "x"), ("--plan", "A.md")]), NOW, &z).is_err());
        assert!(!needs_project(
            &new_task(&set(&[("--command", "x")]), NOW, &z).unwrap()
        ));
    }

    #[test]
    fn a_screen_job_takes_its_skill() {
        let z = TimeZone::UTC;
        let t = new_task(
            &set(&[
                ("--screen", "order the weekly list"),
                ("--skill", "Weekly order"),
                ("--daily", "09:00"),
            ]),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(
            t["jobs"],
            json!([{"kind": "screen", "goal": "order the weekly list", "skill": "Weekly order"}])
        );
        assert!(!needs_project(&t));
        // The job it is checked against: a screen job reads back, with no project.
        let task: crate::tasks::NewTask = serde_json::from_value(t).unwrap();
        assert!(
            matches!(&task.jobs[0], crate::tasks::Job::Screen { skill, .. } if skill == "Weekly order")
        );
        assert!(new_task(&set(&[("--skill", "x"), ("--screen", "g")]), NOW, &z).is_err());
        assert!(new_task(&set(&[("--command", "x"), ("--skill", "y")]), NOW, &z).is_err());
        let t = new_task(
            &set(&[
                ("--offscreen", "check the shop's orders"),
                ("--skill", "Orders"),
            ]),
            NOW,
            &z,
        )
        .unwrap();
        assert_eq!(
            t["jobs"],
            json!([{"kind": "screen", "goal": "check the shop's orders", "offscreen": true, "skill": "Orders"}])
        );
        let task: crate::tasks::NewTask = serde_json::from_value(t).unwrap();
        assert!(matches!(
            &task.jobs[0],
            crate::tasks::Job::Screen {
                offscreen: true,
                ..
            }
        ));
    }

    #[test]
    fn the_list_says_what_when_and_how_it_went() {
        let all = [
            json!({"id": "abcd1234-x", "kind": "task", "title": "mail check", "state": "on",
            "schedule": {"kind": "every", "minutes": 720}, "nextAt": null, "lastOk": false}),
        ];
        assert_eq!(
            list_lines(&all, &TimeZone::UTC)[0],
            "  1. [task] mail check  (every 12 h)  [on]  last: FAILED  [abcd1234]"
        );
        assert_eq!(
            when_text(&json!({"kind": "daily", "time": "09:00", "days": [1, 5]})),
            "09:00 Mon,Fri"
        );
        assert_eq!(pick(&all, "1").unwrap()["title"], "mail check");
        assert!(pick(&all, "2").is_err());
    }
}
