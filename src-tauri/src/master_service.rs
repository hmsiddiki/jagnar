// T4: a master that runs with nobody signed in (docs/PLAN-TASKS.md), so a VPS's tasks and timers go on after a
// reboot with the owner's PC off. One step, from the master itself (`jagnar-master service on`, or the Tasks page of
// that machine): on Linux a systemd user unit that starts the service at boot, plus "linger" so the user's units run
// without a sign-in; where there is no systemd for the user, a crontab @reboot line does the same.
//
// The unit only starts the service the usual way (`jagnar-master start`), which runs on by itself: updates and
// restarts work as before, and turning this off never stops a running master (it only stops the start at boot).
// Windows and macOS masters start when the owner signs in (Settings, Start-up); running there with nobody signed in
// would lose the user's own secret store, so it is not offered.

use serde_json::{Value, json};
use std::path::Path;

/// The unit's name: one per data folder (a test master beside the real one has its own).
pub fn unit_name(dir: &Path, default_dir: &Path) -> String {
    if dir == default_dir {
        return "jagnar-master.service".into();
    }
    let mut h: u32 = 2_166_136_261;
    for b in dir.to_string_lossy().bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(16_777_619);
    }
    format!("jagnar-master-{h:08x}.service")
}

/// A path for a unit or crontab line: quoted, with what systemd and sh would read in it escaped.
fn quoted(p: &Path) -> String {
    let s = p.to_string_lossy();
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
    )
}

pub fn unit_text(exe: &Path, dir: &Path) -> String {
    format!(
        "[Unit]\n\
         Description=Jagnar master: tasks, timers and plan runs with nobody signed in\n\
         Wants=network-online.target\n\
         After=network-online.target\n\
         \n\
         [Service]\n\
         Type=oneshot\n\
         RemainAfterExit=yes\n\
         ExecStart={} start --data {}\n\
         # The service runs on by itself (and restarts itself on an update): stopping this unit never ends it.\n\
         KillMode=process\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        quoted(exe),
        quoted(dir)
    )
}

/// The crontab line (no systemd for the user): marked so it is found again.
pub fn cron_line(exe: &Path, dir: &Path) -> String {
    format!(
        "@reboot {} start --data {} >/dev/null 2>&1 # jagnar-master {}",
        quoted(exe).replace('%', "\\%"),
        quoted(dir).replace('%', "\\%"),
        unit_name(dir, Path::new(""))
    )
}

/// The crontab with this master's line put in (on) or taken out (off); other lines stay as they were.
pub fn cron_with(current: &str, line: &str, on: bool) -> String {
    let mark = line.rsplit_once(" # ").map(|(_, m)| m).unwrap_or(line);
    let mut out: Vec<&str> = current
        .lines()
        .filter(|l| !l.trim_end().ends_with(&format!("# {mark}")))
        .collect();
    if on {
        out.push(line);
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::{Command, Stdio};

    fn run(program: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() {
            Ok(text)
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() { text } else { err })
        }
    }

    fn user() -> String {
        run("id", &["-un"]).unwrap_or_default()
    }

    pub fn has_systemd_user() -> bool {
        run("systemctl", &["--user", "show-environment"]).is_ok()
    }

    pub fn linger() -> bool {
        run(
            "loginctl",
            &["show-user", &user(), "-p", "Linger", "--value"],
        )
        .is_ok_and(|v| v == "yes")
    }

    fn unit_dir() -> Result<std::path::PathBuf, String> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| crate::agent_config::home_dir().map(|h| h.join(".config")))
            .ok_or("No home folder.")?;
        Ok(base.join("systemd/user"))
    }

    pub fn crontab() -> Option<String> {
        // "no crontab for user" is an empty one.
        match Command::new("crontab")
            .arg("-l")
            .stdin(Stdio::null())
            .output()
        {
            Ok(o) if o.status.success() => Some(String::from_utf8_lossy(&o.stdout).to_string()),
            Ok(_) => Some(String::new()),
            Err(_) => None,
        }
    }

    fn set_crontab(text: &str) -> Result<(), String> {
        use std::io::Write;
        let mut child = Command::new("crontab")
            .arg("-")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| format!("crontab: {e}"))?;
        child
            .stdin
            .take()
            .ok_or("crontab: no input")?
            .write_all(text.as_bytes())
            .map_err(|e| e.to_string())?;
        let st = child.wait().map_err(|e| e.to_string())?;
        st.success()
            .then_some(())
            .ok_or_else(|| "crontab did not take the new line.".into())
    }

    pub fn status(dir: &Path, name: &str) -> Value {
        let exe = std::env::current_exe().unwrap_or_default();
        if has_systemd_user() {
            let enabled =
                run("systemctl", &["--user", "is-enabled", name]).is_ok_and(|v| v == "enabled");
            let linger = linger();
            let note = match (enabled, linger) {
                (true, true) => "Starts when this machine starts, with nobody signed in.".to_string(),
                (true, false) => format!(
                    "Set to start, but only once {} signs in: linger is off. Turn it on once with: sudo loginctl \
                     enable-linger {}",
                    user(),
                    user()
                ),
                _ => "Off: after a restart of this machine, its tasks wait until Jagnar is started again.".into(),
            };
            return json!({"way": "systemd", "on": enabled && linger, "set": enabled, "linger": linger,
                "note": format!("{note}{}", keyring_note()), "platform": "linux"});
        }
        let line = cron_line(&exe, dir);
        let on = crontab().is_some_and(|c| c.lines().any(|l| l.trim_end() == line));
        let note = if on {
            "Starts when this machine starts (crontab @reboot)."
        } else {
            "Off: after a restart of this machine, its tasks wait until Jagnar is started again."
        };
        json!({"way": "cron", "on": on, "set": on, "linger": Value::Null, "platform": "linux",
            "note": format!("{note}{}", keyring_note())})
    }

    /// Tasks need this machine signed in to a Jagnar account (gate.rs). A server build keeps the sign-in in a file of
    /// its own, there at boot; the desktop app keeps it in the desktop keyring, which opens only when someone signs in.
    fn keyring_note() -> &'static str {
        if cfg!(feature = "desktop") {
            " Tasks need the Jagnar sign-in, which the desktop app keeps in this computer's keyring: after a restart \
             they wait until you sign in to the computer. A server install keeps it in its own file and runs them at once."
        } else {
            ""
        }
    }

    pub fn set(dir: &Path, name: &str, on: bool) -> Result<Value, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        if has_systemd_user() {
            let unit_dir = unit_dir()?;
            let file = unit_dir.join(name);
            if on {
                std::fs::create_dir_all(&unit_dir)
                    .map_err(|e| format!("{}: {e}", unit_dir.display()))?;
                std::fs::write(&file, unit_text(&exe, dir))
                    .map_err(|e| format!("{}: {e}", file.display()))?;
                run("systemctl", &["--user", "daemon-reload"])?;
                run("systemctl", &["--user", "enable", "--now", name])?;
                if !linger() {
                    // Allowed for one's own user on most systems; where it is not, the status says the one command.
                    let _ = run("loginctl", &["enable-linger"]);
                }
            } else {
                let _ = run("systemctl", &["--user", "disable", "--now", name]);
                let _ = std::fs::remove_file(&file);
                let _ = run("systemctl", &["--user", "daemon-reload"]);
            }
            return Ok(status(dir, name));
        }
        let current = crontab().ok_or(
            "This machine has neither a systemd user session nor crontab, so Jagnar cannot set itself to start \
             here. Start it after a restart with: jagnar-master start",
        )?;
        set_crontab(&cron_with(&current, &cron_line(&exe, dir), on))?;
        Ok(status(dir, name))
    }
}

#[cfg(not(target_os = "linux"))]
fn not_here() -> Value {
    json!({"way": "signin", "on": false, "set": false, "linger": Value::Null,
        "platform": if cfg!(windows) { "windows" } else { "macos" },
        "note": "On Windows and macOS this master starts when you sign in (Settings, Start-up). Running with nobody \
                 signed in is for Linux servers."})
}

/// Whether this master starts by itself when its machine starts (`tasks_service_get`).
pub fn status(dir: &Path) -> Value {
    #[cfg(target_os = "linux")]
    {
        linux::status(dir, &unit_name(dir, &super::default_data_dir()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dir;
        not_here()
    }
}

/// Turns the start at boot on or off (`tasks_service_set`, `jagnar-master service on|off`).
pub fn set(dir: &Path, on: bool) -> Result<Value, String> {
    #[cfg(target_os = "linux")]
    {
        linux::set(dir, &unit_name(dir, &super::default_data_dir()), on)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (dir, on);
        Ok(not_here())
    }
}

/// `jagnar-master service [on|off|status]`.
pub fn service_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let shown = match args.first().map(String::as_str) {
        None | Some("status") => status(dir),
        Some("on") => set(dir, true)?,
        Some("off") => set(dir, false)?,
        Some(_) => {
            return Err(
                "Usage: jagnar-master service [status | on | off]\nOn: this master starts when its machine starts, \
                 with nobody signed in (Linux: a systemd user unit and linger, or crontab @reboot)."
                    .into(),
            );
        }
    };
    println!(
        "{}{}",
        if shown["on"] == true { "On. " } else { "" },
        shown["note"].as_str().unwrap_or("")
    );
    Ok(())
}

/// `jagnar-master start`: starts the service unless it runs (what the unit and the crontab line call).
pub fn start_cli(dir: &Path) -> Result<(), String> {
    if super::is_running(dir) {
        println!("Already running.");
        return Ok(());
    }
    super::start_service(dir, None)?;
    for _ in 0..50 {
        if super::is_running(dir) {
            println!("Started.");
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    println!("Starting (it may take a moment).");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_and_crontab_line_start_this_master() {
        let exe = Path::new("/home/u/.local/bin/jagnar-master");
        let dir = Path::new("/home/u/.local/share/jagnar");
        let unit = unit_text(exe, dir);
        assert!(unit.contains(
            "ExecStart=\"/home/u/.local/bin/jagnar-master\" start --data \"/home/u/.local/share/jagnar\""
        ));
        assert!(unit.contains("KillMode=process") && unit.contains("WantedBy=default.target"));
        assert_eq!(unit_name(dir, dir), "jagnar-master.service");
        let other = unit_name(Path::new("/tmp/test-master"), dir);
        assert!(other.starts_with("jagnar-master-") && other.ends_with(".service"));
        assert_ne!(other, unit_name(Path::new("/tmp/test-master2"), dir));
        // Odd characters are quoted for systemd and sh.
        assert!(
            unit_text(Path::new("/a b/x"), Path::new("/d%1"))
                .contains("\"/a b/x\" start --data \"/d%%1\"")
        );

        let line = cron_line(exe, dir);
        assert!(line.starts_with("@reboot \"/home/u/.local/bin/jagnar-master\" start --data"));
        let mine = "MAILTO=me\n0 * * * * backup.sh\n";
        let on = cron_with(mine, &line, true);
        assert_eq!(on, format!("{mine}{line}\n"));
        assert_eq!(cron_with(&on, &line, true), on, "put in once");
        assert_eq!(
            cron_with(&on, &line, false),
            mine,
            "taken out, the rest kept"
        );
        assert_eq!(cron_with("", &line, false), "");
    }
}
