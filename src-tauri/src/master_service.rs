// T4: a master that runs with nobody signed in to the computer (docs/PLAN-TASKS.md), so tasks and timers go on after a
// reboot, as a remote-desktop service does. One step, from the master itself (`jagnar-master service on`, or the Tasks
// page of that machine), on every system, always as the user (never as root or SYSTEM, so projects, git and agent logins
// are the user's own):
// - Linux: a systemd user unit plus "linger" (the user's units run without a sign-in); no systemd: crontab @reboot.
// - Windows: a Task Scheduler task at boot, "whether the user is signed in or not", with no password kept (S4U).
// - macOS: a LaunchDaemon with the user's name in /Library/LaunchDaemons.
// The system's secret store opens only at a sign-in, so with this on the Jagnar sign-in and project secrets live in a
// file only the user can read (secrets::boot; a Mac does so always); turned off, they go back.
//
// The start only starts the service the usual way (`jagnar-master start`), which runs on by itself: updates and
// restarts work as before, and turning this off never stops a running master (it only stops the start at boot).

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
                "note": note, "platform": "linux"});
        }
        let line = cron_line(&exe, dir);
        let on = crontab().is_some_and(|c| c.lines().any(|l| l.trim_end() == line));
        let note = if on {
            "Starts when this machine starts (crontab @reboot)."
        } else {
            "Off: after a restart of this machine, its tasks wait until Jagnar is started again."
        };
        json!({"way": "cron", "on": on, "set": on, "linger": Value::Null, "platform": "linux",
            "note": note})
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

/// Windows: a Task Scheduler task that starts this master at boot as the user, whether or not anyone is signed in
/// (S4U: no password is kept; the task can reach the internet but not the user's network shares). A boot trigger needs
/// an administrator, so turning it on or off asks Windows' admin question once.
#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::process::CommandExt;

    const NO_WINDOW: u32 = 0x0800_0000;

    pub fn task_name(name: &str) -> String {
        format!("\\Jagnar\\{}", name.trim_end_matches(".service"))
    }

    fn user() -> String {
        let v = |k| std::env::var(k).unwrap_or_default();
        match (v("USERDOMAIN"), v("USERNAME")) {
            (d, u) if d.is_empty() => u,
            (d, u) => format!("{d}\\{u}"),
        }
    }

    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }

    pub fn task_xml(exe: &Path, dir: &Path, user: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Jagnar master: tasks, timers and plan runs with nobody signed in</Description></RegistrationInfo>
  <Triggers><BootTrigger><Enabled>true</Enabled><Delay>PT30S</Delay></BootTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>S4U</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>start --data "{dir}"</Arguments></Exec></Actions>
</Task>
"#,
            user = esc(user),
            exe = esc(&exe.to_string_lossy()),
            dir = esc(&dir.to_string_lossy()),
        )
    }

    /// Stage V: the screen helper with administrator rights, started by Task Scheduler at the user's sign-in (approved
    /// once with Windows' admin question). Windows lets only such a program use windows run as administrator.
    pub fn admin_helper_xml(app: &Path, dir: &Path, user: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Jagnar screen helper: lets the voice use windows run as administrator</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{app}</Command><Arguments>--screen-helper --admin --data "{dir}"</Arguments></Exec></Actions>
</Task>
"#,
            user = esc(user),
            app = esc(&app.to_string_lossy()),
            dir = esc(&dir.to_string_lossy()),
        )
    }

    pub fn admin_helper_task(dir: &Path) -> String {
        format!(
            "Screen helper (administrator) {}",
            crate::screen_helper::run_name(dir)
                .rsplit(' ')
                .next()
                .unwrap_or("")
        )
    }

    pub fn admin_helper_on(dir: &Path) -> bool {
        task_set(&admin_helper_task(dir))
    }

    /// Turns the administrator helper on (Windows' admin question once; started at once) or off.
    pub fn admin_helper_set(dir: &Path, on: bool) -> Result<bool, String> {
        let name = admin_helper_task(dir);
        let tn = task_name(&name);
        if on {
            let app = crate::screen_helper::app_exe().ok_or(
                "The Jagnar app is not next to this master, so the screen helper cannot start.",
            )?;
            let xml = dir.join("screen-helper-task.xml");
            let mut bytes = vec![0xFF, 0xFE];
            for u in admin_helper_xml(&app, dir, &user()).encode_utf16() {
                bytes.extend(u.to_le_bytes());
            }
            std::fs::write(&xml, bytes).map_err(|e| format!("{}: {e}", xml.display()))?;
            let code = schtasks_as_admin(&format!(
                "/Create /TN \"{tn}\" /XML \"{}\" /F",
                xml.display()
            ));
            let _ = std::fs::remove_file(&xml);
            if code? != 0 {
                return Err("Task Scheduler did not take the screen helper.".into());
            }
            // Now, without another question: its user may run the task.
            let _ = std::process::Command::new("schtasks")
                .args(["/Run", "/TN", &tn])
                .creation_flags(NO_WINDOW)
                .stdin(std::process::Stdio::null())
                .output();
        } else if task_set(&name) && schtasks_as_admin(&format!("/Delete /TN \"{tn}\" /F"))? != 0 {
            return Err("Task Scheduler did not remove the screen helper.".into());
        }
        Ok(admin_helper_on(dir))
    }

    /// Whether the task is there (asked without an administrator: its user may read it).
    fn task_set(name: &str) -> bool {
        std::process::Command::new("schtasks")
            .args(["/Query", "/TN", &task_name(name)])
            .creation_flags(NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// Runs schtasks as an administrator (Windows' admin question) and waits for it; its exit code.
    fn schtasks_as_admin(params: &str) -> Result<u32, String> {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, INFINITE, WaitForSingleObject,
        };
        use windows_sys::Win32::UI::Shell::{
            SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        };
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (verb, file, params) = (wide("runas"), wide("schtasks.exe"), wide(params));
        // SAFETY: a zeroed SHELLEXECUTEINFOW is valid; every string lives until the call returns.
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = 0;
        // SAFETY: info is filled in as the call needs.
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            // SAFETY: plain call.
            let e = unsafe { GetLastError() };
            return Err(if e == 1223 {
                "Windows' admin question was declined, so nothing changed.".into()
            } else {
                format!("schtasks could not start as an administrator (error {e}).")
            });
        }
        let mut code = 1u32;
        // SAFETY: hProcess is ours (SEE_MASK_NOCLOSEPROCESS) and closed here.
        unsafe {
            WaitForSingleObject(info.hProcess, INFINITE);
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
        }
        Ok(code)
    }

    pub fn status(_dir: &Path, name: &str) -> Value {
        let set = task_set(name);
        let on = set && crate::secrets::kept_in_file();
        let note = match (set, on) {
            (true, true) => {
                "Starts when this computer starts, with nobody signed in (Task Scheduler)."
            }
            (true, false) => {
                "Set to start, but the Jagnar sign-in is still in Windows' Credential Manager, which \
                              opens only when you sign in. Turn this off and on again to move it."
            }
            _ => {
                "Off: after a restart of this computer, its tasks wait until you sign in. Turning it on asks Windows' admin \
                 question once."
            }
        };
        json!({"way": "task", "on": on, "set": set, "linger": Value::Null, "platform": "windows", "note": note})
    }

    pub fn set(dir: &Path, name: &str, on: bool) -> Result<Value, String> {
        let tn = task_name(name);
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            // schtasks reads a task's XML as UTF-16 with its mark.
            let xml = dir.join("boot-task.xml");
            let mut bytes = vec![0xFF, 0xFE];
            for u in task_xml(&exe, dir, &user()).encode_utf16() {
                bytes.extend(u.to_le_bytes());
            }
            std::fs::write(&xml, bytes).map_err(|e| format!("{}: {e}", xml.display()))?;
            let code = schtasks_as_admin(&format!(
                "/Create /TN \"{tn}\" /XML \"{}\" /F",
                xml.display()
            ));
            let _ = std::fs::remove_file(&xml);
            if code? != 0 {
                return Err("Task Scheduler did not take the start-at-boot task.".into());
            }
        } else if task_set(name) && schtasks_as_admin(&format!("/Delete /TN \"{tn}\" /F"))? != 0 {
            return Err("Task Scheduler did not remove the start-at-boot task.".into());
        }
        // Stage V: started at boot, the master has no screen; the screen helper starts with the user's sign-in.
        if let Err(e) = crate::screen_helper::at_sign_in(dir, on) {
            eprintln!("{e}");
        }
        Ok(status(dir, name))
    }
}

/// macOS: a LaunchDaemon that starts this master at boot as the user, before anyone signs in. Its secrets are in the
/// user's file already (mk1), so nothing has to wait for the Keychain. Putting it in /Library/LaunchDaemons needs an
/// administrator: the Mac asks for the admin password once (or run the command with sudo from a terminal).
#[cfg(target_os = "macos")]
mod mac {
    use super::*;

    pub fn label(name: &str) -> String {
        format!("dev.jagnar.{}", name.trim_end_matches(".service"))
    }

    fn plist_path(name: &str) -> std::path::PathBuf {
        Path::new("/Library/LaunchDaemons").join(format!("{}.plist", label(name)))
    }

    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    /// Who it runs as: the user (sudo's user when run with sudo), with that user's home.
    fn who() -> (String, String) {
        let user = std::env::var("SUDO_USER")
            .ok()
            .filter(|u| !u.is_empty() && u != "root")
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_default();
        let home = if std::env::var_os("SUDO_USER").is_some() {
            format!("/Users/{user}")
        } else {
            std::env::var("HOME").unwrap_or_else(|_| format!("/Users/{user}"))
        };
        (user, home)
    }

    pub fn plist(
        label: &str,
        exe: &Path,
        dir: &Path,
        user: &str,
        home: &str,
        path: &str,
    ) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>UserName</key><string>{user}</string>
  <key>ProgramArguments</key>
  <array><string>{exe}</string><string>start</string><string>--data</string><string>{dir}</string></array>
  <key>EnvironmentVariables</key>
  <dict><key>HOME</key><string>{home}</string><key>USER</key><string>{user}</string><key>PATH</key><string>{path}</string></dict>
  <key>RunAtLoad</key><true/>
  <!-- The service runs on by itself (and restarts itself on an update): launchd leaves it running. -->
  <key>AbandonProcessGroup</key><true/>
</dict>
</plist>
"#,
            label = esc(label),
            user = esc(user),
            exe = esc(&exe.to_string_lossy()),
            dir = esc(&dir.to_string_lossy()),
            home = esc(home),
            path = esc(path),
        )
    }

    fn sh_quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    /// A shell script as root: straight when run with sudo, else through the Mac's admin password box.
    fn as_admin(script: &str, cli_hint: &str) -> Result<(), String> {
        // SAFETY: plain call.
        let root = unsafe { libc::geteuid() } == 0;
        let out = if root {
            std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .output()
        } else {
            let apple = format!(
                "do shell script \"{}\" with administrator privileges",
                script.replace('\\', "\\\\").replace('"', "\\\"")
            );
            std::process::Command::new("osascript")
                .args(["-e", &apple])
                .output()
        }
        .map_err(|e| e.to_string())?;
        if out.status.success() {
            return Ok(());
        }
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        Err(if err.contains("-128") {
            "The admin password was not given, so nothing changed.".into()
        } else if !root && err.contains("-60007") || err.contains("No user interaction") {
            format!(
                "The Mac could not ask for the admin password here. From a terminal: sudo {cli_hint}"
            )
        } else {
            format!("It could not be set up as an administrator: {}", err.trim())
        })
    }

    pub fn status(_dir: &Path, name: &str) -> Value {
        let set = plist_path(name).is_file();
        let note = if set {
            "Starts when this Mac starts, with nobody signed in (a LaunchDaemon that runs as you)."
        } else {
            "Off: after a restart of this Mac, its tasks wait until you sign in. Turning it on asks for the Mac's \
             admin password once."
        };
        let note = if file_vault_on() {
            format!(
                "{note} FileVault is on: after a restart the Mac waits at its unlock screen until someone types a \
                 password there, and nothing starts before that. For a restart from afar, use: sudo fdesetup \
                 authrestart (it unlocks once, by itself)."
            )
        } else {
            note.to_string()
        };
        json!({"way": "launchd", "on": set, "set": set, "linger": Value::Null, "platform": "macos", "note": note})
    }

    /// FileVault on: the disk is locked at boot until a password is typed at the Mac (asked once per process).
    fn file_vault_on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| {
            std::process::Command::new("fdesetup")
                .arg("status")
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("FileVault is On"))
        })
    }

    /// What goes to `sudo -S` on its input: the password (sudo reads one line), then for FileVault the plist that
    /// `fdesetup authrestart -inputplist` reads. Nothing of it is ever on a command line.
    pub fn restart_input(user: &str, password: &str, file_vault: bool) -> String {
        let x = |s: &str| esc(s);
        let mut input = format!("{password}\n");
        if file_vault {
            input.push_str(&format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Username</key>\
                 <string>{}</string><key>Password</key><string>{}</string></dict></plist>\n",
                x(user),
                x(password)
            ));
        }
        input
    }

    /// The root script: with FileVault, the next restart is set to unlock once by itself (-delayminutes -1), then a
    /// restart is set for a minute later, so the answer gets back to the window first. `shutdown -r +1` waits in a
    /// process of its own; a `sleep` in the background was ended with sudo when it returned (live check 2026-12-03).
    pub fn restart_script(file_vault: bool) -> &'static str {
        if file_vault {
            "/usr/bin/fdesetup authrestart -delayminutes -1 -inputplist && /sbin/shutdown -r +1 >/dev/null"
        } else {
            "/sbin/shutdown -r +1 >/dev/null"
        }
    }

    /// Restarts this Mac from afar (the Tasks page, `jagnar-master service restart`): the user's password goes to
    /// sudo on its input, and with FileVault on to `fdesetup authrestart`, so the Mac unlocks once by itself and comes
    /// back to its login window with nobody signed in; start at boot then brings the master back. Never kept.
    pub fn restart(dir: &Path, password: &str) -> Result<Value, String> {
        use std::io::Write;
        if password.is_empty() {
            return Err("Type this Mac's password to restart it.".into());
        }
        let (user, _) = who();
        let fv = file_vault_on();
        let mut child = std::process::Command::new("/usr/bin/sudo")
            .args(["-S", "-k", "-p", "", "/bin/sh", "-c", restart_script(fv)])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("sudo: {e}"))?;
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(restart_input(&user, password, fv).as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).to_string();
            return Err(
                if err.contains("try again") || err.contains("incorrect password") {
                    format!(
                        "That is not the password of {user} on this Mac, so it did not restart."
                    )
                } else if err.contains("not in the sudoers") {
                    format!(
                        "{user} is not an administrator of this Mac, so it cannot restart it from here."
                    )
                } else {
                    format!("The Mac did not restart: {}", err.trim())
                },
            );
        }
        let back = if status(dir, &this_unit(dir))["set"] == true {
            "Jagnar starts again by itself."
        } else {
            "Start at boot is off, so its tasks wait until Jagnar is started again."
        };
        Ok(json!({"restarting": true, "note": format!(
            "Restarting in about a minute{}. {back}",
            if fv { "; FileVault unlocks once by itself" } else { "" }
        )}))
    }

    pub fn set(dir: &Path, name: &str, on: bool) -> Result<Value, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let (lb, plist_at) = (label(name), plist_path(name));
        let hint = format!(
            "{} service {} --data {}",
            sh_quote(&exe.to_string_lossy()),
            if on { "on" } else { "off" },
            sh_quote(&dir.to_string_lossy())
        );
        let target = sh_quote(&plist_at.to_string_lossy());
        if on {
            let (user, home) = who();
            let path =
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
            let tmp = dir.join("boot-daemon.plist");
            std::fs::write(&tmp, plist(&lb, &exe, dir, &user, &home, &path))
                .map_err(|e| format!("{}: {e}", tmp.display()))?;
            let script = format!(
                "install -m 644 -o root -g wheel {src} {target} && (launchctl bootout system/{lb} 2>/dev/null; \
                 launchctl bootstrap system {target})",
                src = sh_quote(&tmp.to_string_lossy()),
            );
            let done = as_admin(&script, &hint);
            let _ = std::fs::remove_file(&tmp);
            done?;
        } else if plist_at.is_file() {
            // bootout leaves the running master running (it is in its own process group).
            as_admin(
                &format!("launchctl bootout system/{lb} 2>/dev/null; rm -f {target}"),
                &hint,
            )?;
        }
        Ok(status(dir, name))
    }
}

/// Where the secrets are, said under the status: with start at boot on, the sign-in and project secrets are in a file
/// of the user's, there before anyone signs in.
fn with_secrets_note(mut v: Value) -> Value {
    if cfg!(feature = "desktop") && v["set"] == true && crate::secrets::kept_in_file() {
        let note = format!(
            "{} Your Jagnar sign-in and project secrets are kept in a file only your user can read, so they are there \
             before anyone signs in.",
            v["note"].as_str().unwrap_or("")
        );
        v["note"] = Value::String(note);
    }
    v
}

fn this_unit(dir: &Path) -> String {
    unit_name(dir, &super::default_data_dir())
}

/// Whether this master starts by itself when its machine starts (`tasks_service_get`).
pub fn status(dir: &Path) -> Value {
    let name = this_unit(dir);
    #[cfg(target_os = "linux")]
    let v = linux::status(dir, &name);
    #[cfg(windows)]
    let v = win::status(dir, &name);
    #[cfg(target_os = "macos")]
    let v = mac::status(dir, &name);
    with_secrets_note(v)
}

/// The secrets to the file (on) or back to the system's store (off): Windows and Linux desktop apps (a Mac keeps them
/// in the file always; a server build in its own file).
fn move_secrets(on: bool) -> Result<(), String> {
    #[cfg(all(feature = "desktop", not(target_os = "macos")))]
    {
        if on {
            crate::secrets::boot::to_file()
        } else {
            crate::secrets::boot::to_store()
        }
    }
    #[cfg(not(all(feature = "desktop", not(target_os = "macos"))))]
    {
        let _ = on;
        Ok(())
    }
}

fn set_here(dir: &Path, name: &str, on: bool) -> Result<Value, String> {
    #[cfg(target_os = "linux")]
    return linux::set(dir, name, on);
    #[cfg(windows)]
    return win::set(dir, name, on);
    #[cfg(target_os = "macos")]
    return mac::set(dir, name, on);
}

/// Turns the start at boot on or off (`tasks_service_set`, `jagnar-master service on|off`). On: the secrets move to the
/// file first (so the master started at boot can read them), then the start is set; if that fails they go back. Off:
/// the start goes, then the secrets go back to the system's store.
pub fn set(dir: &Path, on: bool) -> Result<Value, String> {
    let name = this_unit(dir);
    if on {
        move_secrets(true).map_err(|e| {
            format!("The secrets could not move to the file, so nothing changed: {e}")
        })?;
        return match set_here(dir, &name, true) {
            Ok(v) => Ok(with_secrets_note(v)),
            Err(e) => {
                let _ = move_secrets(false);
                Err(e)
            }
        };
    }
    let mut v = set_here(dir, &name, false)?;
    if let Err(e) = move_secrets(false) {
        v["note"] = Value::String(format!(
            "{} The secrets stay in the file for now ({e}); turn this off again once you are signed in to the computer.",
            v["note"].as_str().unwrap_or("")
        ));
    }
    Ok(v)
}

/// Restarts this machine from afar with the user's password (`tasks_restart`): a Mac only for now, where FileVault
/// would otherwise hold the restart at its unlock screen.
pub fn restart(dir: &Path, password: &str) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        mac::restart(dir, password)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (dir, password);
        Err("Restarting from Jagnar is for a Mac for now.".into())
    }
}

/// Whether the administrator screen helper's sign-in task for `dir` is there (read without an administrator). A
/// running administrator helper whose task was removed (turned off) ends itself on this.
#[cfg(windows)]
pub fn admin_helper_task_set(dir: &Path) -> bool {
    win::admin_helper_on(dir)
}

/// `jagnar-master service [on|off|status|restart]`.
/// Stage V: whether the voice may use windows run as administrator (Windows only: a screen helper with administrator
/// rights, approved once).
pub fn screen_admin(dir: &Path, on: Option<bool>) -> Result<Value, String> {
    #[cfg(windows)]
    {
        let now = match on {
            Some(on) => win::admin_helper_set(dir, on)?,
            None => win::admin_helper_on(dir),
        };
        Ok(json!({"on": now, "note": if now {
            "Jagnar can use windows run as administrator too (its screen helper starts with administrator rights at your sign-in)."
        } else {
            "Windows run as administrator are out of Jagnar's reach. Turning this on asks Windows' admin question once."
        }}))
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, on);
        Ok(json!({"on": false, "note": "Only Windows keeps administrator windows apart."}))
    }
}

/// `jagnar-master screen-admin on|off|status`.
pub fn screen_admin_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let on = match args.first().map(String::as_str) {
        Some("on") => Some(true),
        Some("off") => Some(false),
        Some("status") | None => None,
        Some(_) => return Err("Usage: jagnar-master screen-admin on | off | status".into()),
    };
    let v = screen_admin(dir, on)?;
    println!("{}", v["note"].as_str().unwrap_or(""));
    Ok(())
}

pub fn service_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let shown = match args.first().map(String::as_str) {
        None | Some("status") => status(dir),
        Some("on") => set(dir, true)?,
        Some("off") => set(dir, false)?,
        // The password from stdin (one line), never from the command line.
        Some("restart") => {
            let mut line = String::new();
            std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            restart(dir, line.trim_end_matches(['\r', '\n']))?
        }
        Some(_) => {
            return Err(
                "Usage: jagnar-master service [status | on | off | restart]\nOn: this master starts when its machine \
                 starts, with nobody signed in. restart (a Mac): reads the password from stdin, restarts, and with \
                 FileVault on unlocks once by itself."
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

    #[cfg(windows)]
    #[test]
    fn the_admin_screen_helper_starts_at_sign_in_with_administrator_rights() {
        let x = win::admin_helper_xml(
            Path::new(r"D:\j\jagnar.exe"),
            Path::new(r"C:\d & e"),
            r"PC\me",
        );
        assert!(x.contains(
            r"<LogonTrigger><Enabled>true</Enabled><UserId>PC\me</UserId></LogonTrigger>"
        ));
        assert!(x.contains(
            "<LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel>"
        ));
        assert!(x.contains(r"<Command>D:\j\jagnar.exe</Command>"));
        assert!(
            x.contains(r#"<Arguments>--screen-helper --admin --data "C:\d &amp; e"</Arguments>"#)
        );
        assert!(
            win::admin_helper_task(Path::new("C:/x")).starts_with("Screen helper (administrator) ")
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_task_starts_this_master_at_boot_as_the_user() {
        let x = win::task_xml(
            Path::new(r"C:\Program Files\Jagnar\jagnar-master.exe"),
            Path::new(r"C:\d&x"),
            r"PC\owner",
        );
        assert!(x.contains("<BootTrigger>") && x.contains("<LogonType>S4U</LogonType>"));
        assert!(x.contains(r"<UserId>PC\owner</UserId>"));
        assert!(x.contains(r"<Command>C:\Program Files\Jagnar\jagnar-master.exe</Command>"));
        assert!(
            x.contains(r#"<Arguments>start --data "C:\d&amp;x"</Arguments>"#),
            "{x}"
        );
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert_eq!(
            win::task_name("jagnar-master.service"),
            r"\Jagnar\jagnar-master"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_daemon_starts_this_master_at_boot_as_the_user() {
        let p = mac::plist(
            "dev.jagnar.jagnar-master",
            Path::new("/A/m"),
            Path::new("/d<1"),
            "neel",
            "/Users/neel",
            "/usr/bin",
        );
        assert!(p.contains("<key>UserName</key><string>neel</string>"));
        assert!(p.contains("<string>/A/m</string><string>start</string><string>--data</string><string>/d&lt;1</string>"));
        assert!(
            p.contains("<key>RunAtLoad</key><true/>")
                && p.contains("<key>AbandonProcessGroup</key><true/>")
        );
        assert_eq!(
            mac::label("jagnar-master.service"),
            "dev.jagnar.jagnar-master"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_restart_sends_the_password_only_on_input() {
        let i = mac::restart_input("owner", "p<&>w", true);
        assert!(i.starts_with("p<&>w\n"), "sudo reads the first line");
        assert!(i.contains("<key>Username</key><string>owner</string>"));
        assert!(i.contains("<key>Password</key><string>p&lt;&amp;&gt;w</string>"));
        assert_eq!(mac::restart_input("owner", "pw", false), "pw\n");
        let s = mac::restart_script(true);
        assert!(
            s.contains("fdesetup authrestart -delayminutes -1 -inputplist") && !s.contains("pw")
        );
        assert!(!mac::restart_script(false).contains("fdesetup"));
    }
}
