// A master from its own terminal, part two (migration M7a): `jagnar-master status` says what the running master is
// and does (version, account, projects, servers, work, Inbox), and `jagnar-master projects list | add | remove`
// keeps its project list. Both are thin clients of the running service over the same commands a window sends, so a
// project added here shows in any window showing this master.

use super::cli::call;
use super::{Value, json};
use std::path::Path;

const USAGE: &str = "Usage: jagnar-master projects list
       jagnar-master projects add <folder>
       jagnar-master projects remove <name, folder or id>";

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What `status` prints for a running master, from the service's own answers.
#[allow(clippy::too_many_arguments)]
/// `account`: account_me's answer, or its error ("Not signed in." when none is kept).
pub fn status_lines(
    dir: &Path,
    hello: &Value,
    account: &Result<Value, String>,
    projects: usize,
    servers: &[Value],
    states: &Value,
    busy: &Value,
    inbox: &[Value],
) -> Vec<String> {
    let mut out = vec![
        format!(
            "Running: Jagnar master {} on {} ({}/{}).",
            hello["version"].as_str().unwrap_or("?"),
            hello["host"].as_str().unwrap_or("this computer"),
            hello["os"].as_str().unwrap_or("?"),
            hello["arch"].as_str().unwrap_or("?"),
        ),
        format!("Data: {}", dir.display()),
    ];
    out.push(match account {
        Ok(a) => {
            let name = a["name"].as_str().unwrap_or("");
            let email = a["email"].as_str().unwrap_or("");
            let who = match (name.is_empty(), email.is_empty()) {
                (false, false) => format!("{name} <{email}>"),
                (false, true) => name.to_string(),
                _ => email.to_string(),
            };
            format!(
                "Account: {who} at {}.",
                a["site"].as_str().unwrap_or("the account site")
            )
        }
        Err(e) if e == "Not signed in." => {
            "Account: not signed in. Sign in: jagnar-master login".to_string()
        }
        Err(e) => format!("Account: could not be checked ({e})."),
    });
    out.push(format!(
        "Projects: {}.",
        if projects == 0 {
            "none yet (jagnar-master projects add <folder>)".to_string()
        } else {
            projects.to_string()
        }
    ));
    let connected = servers
        .iter()
        .filter(|s| states[s["id"].as_str().unwrap_or("")]["state"] == "on")
        .count();
    out.push(if servers.is_empty() {
        "Servers: none.".to_string()
    } else {
        format!(
            "Servers: {}, {connected} connected (jagnar-master servers list).",
            servers.len()
        )
    });
    let agents = busy["agents"].as_u64().unwrap_or(0) as usize;
    let runs = busy["runs"].as_u64().unwrap_or(0) as usize;
    out.push(if agents + runs == 0 {
        "Working: nothing right now.".to_string()
    } else {
        format!(
            "Working: {}, {}.",
            plural(agents, "agent", "agents"),
            plural(runs, "plan run", "plan runs")
        )
    });
    let open: Vec<&Value> = inbox.iter().filter(|i| i["status"] == "open").collect();
    let asks = open.iter().filter(|i| i["type"] == "answer").count();
    out.push(if open.is_empty() {
        "Inbox: nothing open.".to_string()
    } else if asks == 0 {
        format!("Inbox: {} open.", plural(open.len(), "item", "items"))
    } else {
        format!(
            "Inbox: {} open, {} waiting for your answer.",
            plural(open.len(), "item", "items"),
            asks
        )
    });
    out
}

fn list_of(v: Value, key: Option<&str>) -> Vec<Value> {
    let v = match key {
        Some(k) => v[k].clone(),
        None => v,
    };
    v.as_array().cloned().unwrap_or_default()
}

/// `jagnar-master status`. A master that is not running is not started to answer; it ends with exit code 1 then
/// (Y8: a test build checks that its started master runs with it).
pub fn status_cli(dir: &Path) -> Result<(), String> {
    if !super::is_running(dir) {
        return Err("Not running. Start it: jagnar-master serve".into());
    }
    let hello = call(dir, "hello", json!({}))?;
    let account = call(dir, "account_me", json!({}));
    let projects = list_of(call(dir, "projects_list", json!({}))?, None).len();
    let servers = list_of(call(dir, "servers_list", json!({}))?, Some("servers"));
    let states = if servers.is_empty() {
        json!({})
    } else {
        call(dir, "remote_states", json!({}))?
    };
    let busy = call(dir, "master_busy", json!({}))?;
    let inbox = list_of(call(dir, "inbox_list", json!({}))?, None);
    let mut lines = status_lines(
        dir, &hello, &account, projects, &servers, &states, &busy, &inbox,
    );
    // M8a: what its own look on the update channel found (an older master has no such answer, and no line).
    if let Ok(update) = call(dir, "update_status", json!({})) {
        lines.insert(1, crate::master_update::status_line(&update));
    }
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

/// M8a: the line every terminal command starts with when a newer version is out for this machine. Only a running
/// master is asked (none is started for it), and a master that cannot answer says nothing.
pub fn update_notice(dir: &Path) {
    if !super::is_running(dir) {
        return;
    }
    if let Some(line) = call(dir, "update_status", json!({}))
        .ok()
        .and_then(|s| crate::master_update::notice(&s))
    {
        eprintln!("{line}");
    }
}

/// M8b: `jagnar-master update`. A running master puts the update in itself (this follows it; Ctrl+C leaves, and the
/// master goes on); with none running, it is put in here. M8d: This PC's master puts the whole app in, through its
/// running service only (the installer replaces the app and the master, and starts Jagnar again).
pub fn update_cli(dir: &Path) -> Result<(), String> {
    use crate::master_update as mu;
    let whole = super::on_app_data(dir);
    if !super::is_running(dir) {
        if whole {
            return Err(
                "This PC's Jagnar is not running. Start Jagnar, then run this again (its update goes in through it)."
                    .into(),
            );
        }
        return update_here();
    }
    let state = call(dir, "update_check", json!({}))?;
    let under_way = state["install"]["stage"].as_str().is_some_and(|s| {
        matches!(
            s,
            "downloading" | "checking" | "ready" | "waiting" | "restarting"
        )
    });
    if !under_way && mu::notice(&state).is_none() {
        println!("{}", mu::status_line(&state));
        return if state["error"].as_str().unwrap_or("").is_empty() {
            Ok(())
        } else {
            Err("Nothing was changed.".into())
        };
    }
    let started = call(dir, "update_install", json!({}))?;
    follow_update(dir, &started["install"], whole)
}

/// Prints the update's stages until the service runs the new version (or says why it failed). `whole`: This PC's
/// whole install (M8d), which keeps no `.prev`.
fn follow_update(dir: &Path, started: &Value, whole: bool) -> Result<(), String> {
    use crate::master_update as mu;
    use std::io::{IsTerminal, Write};
    use std::time::{Duration, Instant};
    let version = started["version"].as_str().unwrap_or("");
    // The service's own program (on Linux this terminal's path names the kept one once the swap is done).
    let prev = Path::new(started["program"].as_str().unwrap_or("jagnar-master"));
    let prev = mu::prev_path(prev).display().to_string();
    let live = std::io::stdout().is_terminal();
    let (mut said, mut quarter, mut on_line) = (String::new(), 0u64, false);
    if let Some(line) = mu::install_line(started) {
        println!("{line}");
        said = line;
    }
    let mut gone_at: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(400));
        // M8d drive: This PC's install ends its service for the installer, which starts Jagnar again. Following it
        // further would start the old service again (a call starts one when none runs) and keep the master's program
        // in use while the installer replaces it; this terminal is a program the installer waits for too.
        if whole && !super::is_running(dir) {
            if on_line {
                println!();
            }
            println!(
                "Jagnar closes to put {version} in; the installer starts it again by itself. `jagnar-master version` says {version} once it is done."
            );
            return Ok(());
        }
        let Ok(state) = call(dir, "update_status", json!({})) else {
            // The old service has ended: wait for the new one.
            let since = *gone_at.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(90) {
                return Err(format!(
                    "The service has not come back after the update to {version} yet; `jagnar-master status` shows when it does."
                ));
            }
            continue;
        };
        let install = &state["install"];
        if state["current"] == version {
            if on_line {
                println!();
            }
            if whole {
                println!("Updated to {version}: Jagnar and its background part run it.");
            } else {
                println!(
                    "Updated to {version}: the service runs it. The program before is kept as {prev}."
                );
            }
            return Ok(());
        }
        if install["stage"] == "failed" {
            if on_line {
                println!();
            }
            return Err(format!(
                "The update failed: {} Nothing was changed.",
                install["error"].as_str().unwrap_or("no reason given.")
            ));
        }
        if let Some(line) = mu::install_line(install)
            && line != said
        {
            if on_line {
                println!();
                on_line = false;
            }
            println!("{line}");
            said = line;
        }
        if install["stage"] == "downloading" {
            let (done, total) = (
                install["done"].as_u64().unwrap_or(0),
                install["total"].as_u64().unwrap_or(0),
            );
            if live {
                print!("\r  {}   ", mu::progress_text(done, total));
                let _ = std::io::stdout().flush();
                on_line = true;
            } else if total > 0 && done * 4 / total > quarter {
                quarter = done * 4 / total;
                println!("  {}", mu::progress_text(done, total));
            }
        }
    }
}

/// No service runs: the update is put in by this terminal (nothing works, so nothing waits).
fn update_here() -> Result<(), String> {
    use crate::master_update as mu;
    use std::io::{IsTerminal, Write};
    let state = mu::Updates::default().check(false);
    let found = match &state.available {
        Some(f) if !f.url.is_empty() => f.clone(),
        _ => {
            println!(
                "{}",
                mu::status_line(&serde_json::to_value(&state).unwrap_or(Value::Null))
            );
            return if state.error.is_empty() {
                Ok(())
            } else {
                Err("Nothing was changed.".into())
            };
        }
    };
    let exe = crate::data_location::current_exe().map_err(|e| e.to_string())?;
    println!("Downloading {}.", found.version);
    let live = std::io::stdout().is_terminal();
    let new = mu::prepare(
        &found,
        &exe,
        &mu::trusted_key(),
        |done, total| {
            if live {
                print!("\r  {}   ", mu::progress_text(done, total));
                let _ = std::io::stdout().flush();
            }
        },
        || {
            if live {
                println!();
            }
            println!("Checking its signature, and that it starts on this machine.");
        },
    )
    .map_err(|e| format!("The update failed: {e} Nothing was changed."))?;
    mu::swap_in(&exe, &new).map_err(|e| format!("The update failed: {e} Nothing was changed."))?;
    println!(
        "Updated to {}. The program before is kept as {}. The service does not run; `jagnar-master serve` starts it.",
        found.version,
        mu::prev_path(&exe).display()
    );
    Ok(())
}

/// The project a typed word means: its id, its folder, or its name (letter case aside; a name two projects share
/// asks for the folder or id instead).
pub fn find_project<'a>(list: &'a [Value], which: &str) -> Result<&'a Value, String> {
    let which = which.trim();
    let same_path = |p: &Value| {
        let path = p["path"].as_str().unwrap_or("");
        path.eq_ignore_ascii_case(which)
            || path.trim_end_matches(['/', '\\']) == which.trim_end_matches(['/', '\\'])
    };
    if let Some(p) = list
        .iter()
        .find(|p| p["id"] == which)
        .or_else(|| list.iter().find(|p| same_path(p)))
    {
        return Ok(p);
    }
    let named: Vec<&Value> = list
        .iter()
        .filter(|p| {
            p["name"]
                .as_str()
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(which))
        })
        .collect();
    // The name as this terminal shows it when two projects share one ("bi1 (bench4)", pn1): typed back, it is that one.
    let shown = || {
        list.iter().find(|p| {
            super::cli_plan::shown_name(list, p["id"].as_str().unwrap_or(""))
                .eq_ignore_ascii_case(which)
        })
    };
    match named.as_slice() {
        [p] => Ok(p),
        _ if let Some(p) = shown() => Ok(p),
        [] => Err(format!(
            "No project named \"{which}\". See: jagnar-master projects list"
        )),
        _ => Err(format!(
            "{} projects are named \"{which}\"; give the folder or the id instead.",
            named.len()
        )),
    }
}

/// A typed folder made whole from where the terminal is (the service runs elsewhere, so a relative one would not
/// mean the same folder there).
fn whole(folder: &str) -> Result<String, String> {
    let p = Path::new(folder.trim());
    std::path::absolute(p)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| format!("{folder} cannot be found: {e}"))
}

/// `jagnar-master projects …`; `args` are the words after `projects`.
pub fn projects_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let w = super::cli::words(args);
    match w.first().copied() {
        Some("list") | None => {
            let list = list_of(call(dir, "projects_list", json!({}))?, None);
            if list.is_empty() {
                println!("No projects yet. Add one: jagnar-master projects add <folder>");
            }
            for p in &list {
                println!(
                    "{}  {}  ({})  [{}]",
                    p["name"].as_str().unwrap_or(""),
                    p["path"].as_str().unwrap_or(""),
                    p["kind"].as_str().unwrap_or("folder"),
                    p["id"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        Some("add") => {
            let folder = whole(w.get(1).ok_or(USAGE)?)?;
            let before: Vec<String> = list_of(call(dir, "projects_list", json!({}))?, None)
                .iter()
                .filter_map(|p| p["id"].as_str().map(String::from))
                .collect();
            let p = call(dir, "projects_add", json!({"path": folder}))?;
            let name = p["name"].as_str().unwrap_or("");
            let path = p["path"].as_str().unwrap_or("");
            if p["id"]
                .as_str()
                .is_some_and(|id| before.iter().any(|b| b == id))
            {
                println!("{name} ({path}) is already one of this master's projects.");
            } else {
                println!("Added {name} ({path}).");
            }
            Ok(())
        }
        Some("remove") => {
            let which = w[1..].join(" ");
            if which.trim().is_empty() {
                return Err(USAGE.into());
            }
            let list = list_of(call(dir, "projects_list", json!({}))?, None);
            let p = find_project(&list, &which)?;
            call(dir, "projects_remove", json!({"id": p["id"]}))?;
            println!(
                "Removed {} from this master's projects. Its files stay where they are.",
                p["name"].as_str().unwrap_or("")
            );
            Ok(())
        }
        Some(_) => Err(USAGE.into()),
    }
}

/// V1 See from the terminal: `jagnar-master see [--out <folder>]` takes one look at this computer's screen through the
/// running master (the same `voice_see` the voice uses), saves each screen's picture and lists the windows and parts.
pub fn see_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    use base64::Engine;
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let seen = call(dir, "voice_see", json!({}))?;
    for s in seen["screens"].as_array().into_iter().flatten() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(s["png"].as_str().unwrap_or(""))
            .map_err(|e| e.to_string())?;
        let path = out.join(format!("screen-{}.png", s["index"]));
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        println!(
            "Screen {}{}: {}x{} at {},{} -> {}",
            s["index"],
            if s["primary"] == true { " (main)" } else { "" },
            s["width"],
            s["height"],
            s["x"],
            s["y"],
            path.display()
        );
    }
    let windows = seen["windows"].as_array().cloned().unwrap_or_default();
    println!("{}:", plural(windows.len(), "window", "windows"));
    for w in &windows {
        println!(
            "  {}{} [{}]",
            if w["focused"] == true { "* " } else { "  " },
            w["title"].as_str().unwrap_or(""),
            w["app"].as_str().unwrap_or("")
        );
    }
    let parts = seen["elements"].as_array().cloned().unwrap_or_default();
    println!(
        "{} in the front windows:",
        plural(parts.len(), "part", "parts")
    );
    for e in &parts {
        let value = e["value"].as_str().unwrap_or("");
        println!(
            "  {} \"{}\"{}{} at {},{}",
            e["role"].as_str().unwrap_or(""),
            e["name"].as_str().unwrap_or(""),
            if value.is_empty() {
                String::new()
            } else {
                format!(" = \"{value}\"")
            },
            e["state"]
                .as_str()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default(),
            e["x"],
            e["y"]
        );
    }
    for n in seen["notes"].as_array().into_iter().flatten() {
        println!("Note: {}", n.as_str().unwrap_or(""));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(
        account: Result<Value, String>,
        servers: Vec<Value>,
        busy: Value,
        inbox: Vec<Value>,
    ) -> Vec<String> {
        status_lines(
            Path::new("/d"),
            &json!({"version": "0.1.25", "host": "box", "os": "linux", "arch": "x86_64"}),
            &account,
            2,
            &servers,
            &json!({"a": {"state": "on"}, "b": {"state": "error"}}),
            &busy,
            &inbox,
        )
    }

    #[test]
    fn status_says_what_runs_and_waits() {
        let l = lines(
            Ok(json!({"name": "Test Owner", "email": "", "site": "https://example.test"})),
            vec![json!({"id": "a"}), json!({"id": "b"})],
            json!({"agents": 1, "runs": 0}),
            vec![
                json!({"status": "open", "type": "answer"}),
                json!({"status": "open", "type": "info"}),
                json!({"status": "answered", "type": "answer"}),
            ],
        );
        assert_eq!(l[0], "Running: Jagnar master 0.1.25 on box (linux/x86_64).");
        assert_eq!(l[2], "Account: Test Owner at https://example.test.");
        assert_eq!(l[3], "Projects: 2.");
        assert_eq!(
            l[4],
            "Servers: 2, 1 connected (jagnar-master servers list)."
        );
        assert_eq!(l[5], "Working: 1 agent, 0 plan runs.");
        assert_eq!(l[6], "Inbox: 2 items open, 1 waiting for your answer.");
    }

    #[test]
    fn status_when_signed_out_and_idle() {
        let l = lines(
            Err("Not signed in.".into()),
            vec![],
            json!({"agents": 0, "runs": 0}),
            vec![],
        );
        assert_eq!(l[2], "Account: not signed in. Sign in: jagnar-master login");
        assert_eq!(l[4], "Servers: none.");
        assert_eq!(l[5], "Working: nothing right now.");
        assert_eq!(l[6], "Inbox: nothing open.");
        let off = lines(Err("offline".into()), vec![], json!({}), vec![]);
        assert_eq!(off[2], "Account: could not be checked (offline).");
    }

    #[test]
    fn projects_are_found_by_id_folder_or_one_name() {
        let list = vec![
            json!({"id": "1", "name": "shop", "path": "E:\\work\\shop"}),
            json!({"id": "2", "name": "site", "path": "/srv/site"}),
            json!({"id": "3", "name": "Site", "path": "/srv/site2"}),
        ];
        assert_eq!(find_project(&list, "1").unwrap()["id"], "1");
        assert_eq!(find_project(&list, "SHOP").unwrap()["id"], "1");
        assert_eq!(find_project(&list, "e:\\work\\shop").unwrap()["id"], "1");
        assert_eq!(find_project(&list, "/srv/site/").unwrap()["id"], "2");
        assert!(
            find_project(&list, "site")
                .unwrap_err()
                .contains("2 projects")
        );
        assert!(
            find_project(&list, "nope")
                .unwrap_err()
                .contains("No project")
        );
        // The name as the terminal shows two same-named projects, typed back, finds that one.
        let twins = vec![
            json!({"id": "a", "name": "bi1", "path": "E:\\o3\\bench3\\bi1"}),
            json!({"id": "b", "name": "bi1", "path": "E:\\o3\\bench4\\bi1"}),
        ];
        let shown = super::super::cli_plan::shown_name(&twins, "b");
        assert_eq!(shown, "bi1 (bench4)");
        assert_eq!(find_project(&twins, &shown).unwrap()["id"], "b");
        assert!(
            find_project(&twins, "bi1")
                .unwrap_err()
                .contains("2 projects")
        );
    }
}
