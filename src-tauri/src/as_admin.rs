//! One command run with administrator rights, through the system's own prompt (owner 2026-12-03: a step had to reload
//! nginx, which runs as administrator, and asked the owner to do it by hand although he had allowed it). Jagnar never
//! takes the rights itself: Windows asks the owner Yes or No in its own prompt, and only his Yes runs the command.
//! What it printed and its exit code come back, so the step can go on with them.

use serde::Serialize;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Ran {
    pub code: i32,
    /// What the command printed (its last 4,000 characters).
    pub output: String,
}

/// The longest the command may take once the owner said Yes.
const LIMIT: Duration = Duration::from_secs(120);

/// The batch file that runs `command` in `dir`, writing what it prints to `out` and its exit code to `code`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn script(command: &str, dir: &Path, out: &Path, code: &Path) -> String {
    format!(
        "@echo off\r\ncd /d \"{}\"\r\n{} > \"{}\" 2>&1\r\necho %ERRORLEVEL% > \"{}\"\r\n",
        dir.display(),
        command.trim(),
        out.display(),
        code.display()
    )
}

/// The last `n` characters of `text`.
fn tail(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

#[cfg(windows)]
pub fn run(command: &str, dir: &Path) -> Result<Ran, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };

    let command = command.trim();
    if command.is_empty() || command.contains(['\n', '\r']) {
        return Err("Give one command on one line.".into());
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let base = std::env::temp_dir().join(format!("jagnar-admin-{id}"));
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let (bat, out, code) = (
        base.join("run.cmd"),
        base.join("out.txt"),
        base.join("code.txt"),
    );
    std::fs::write(&bat, script(command, dir, &out, &code)).map_err(|e| e.to_string())?;
    let wide = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain([0]).collect() };
    let verb = wide("runas");
    let file = wide("cmd.exe");
    let params = wide(&format!("/c \"{}\"", bat.display()));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = 0; // SW_HIDE
    let done = unsafe { ShellExecuteExW(&mut info) };
    if done == 0 {
        let _ = std::fs::remove_dir_all(&base);
        // ERROR_CANCELLED: the owner said No in the Windows prompt.
        return Err(
            if std::io::Error::last_os_error().raw_os_error() == Some(1223) {
                "You said No in the Windows prompt, so it did not run.".into()
            } else {
                format!(
                    "Windows could not start it: {}",
                    std::io::Error::last_os_error()
                )
            },
        );
    }
    let waited = unsafe { WaitForSingleObject(info.hProcess, LIMIT.as_millis() as u32) };
    let mut exit = 0u32;
    unsafe {
        GetExitCodeProcess(info.hProcess, &mut exit);
        CloseHandle(info.hProcess);
    }
    let output = tail(&std::fs::read_to_string(&out).unwrap_or_default(), 4000);
    let code_said = std::fs::read_to_string(&code)
        .ok()
        .and_then(|t| t.trim().parse::<i32>().ok());
    let _ = std::fs::remove_dir_all(&base);
    if waited != WAIT_OBJECT_0 {
        return Err(format!(
            "It did not finish within {} seconds.",
            LIMIT.as_secs()
        ));
    }
    Ok(Ran {
        code: code_said.unwrap_or(exit as i32),
        output,
    })
}

/// The Mac and Linux (owner 2026-12-03: "for other OS ask sudo permission"): the system's own administrator prompt,
/// the Mac's password dialog (`osascript ... with administrator privileges`) or Linux's polkit dialog (`pkexec`). The
/// password goes into the system's dialog, never into Jagnar.
#[cfg(not(windows))]
pub fn run(command: &str, dir: &Path) -> Result<Ran, String> {
    use std::process::{Command, Stdio};
    let command = command.trim();
    if command.is_empty() || command.contains(['\n', '\r']) {
        return Err("Give one command on one line.".into());
    }
    let script = format!(
        "cd {} && {command} 2>&1",
        shell_quote(&dir.to_string_lossy())
    );
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("osascript");
        c.arg("-e").arg(format!(
            "do shell script \"{}\" with administrator privileges",
            applescript_text(&script)
        ));
        c
    } else {
        let mut c = Command::new("pkexec");
        c.args(["sh", "-c", &script]);
        c
    };
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if cfg!(target_os = "macos") {
                format!("The Mac's administrator prompt could not be opened: {e}")
            } else {
                format!("pkexec (the system's administrator prompt) is not available: {e}. Run it with sudo in a terminal.")
            }
        })?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = rx
        .recv_timeout(LIMIT)
        .map_err(|_| format!("It did not finish within {} seconds.", LIMIT.as_secs()))?
        .map_err(|e| e.to_string())?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let code = out.status.code().unwrap_or(-1);
    // The owner said No: the Mac's dialog answers "User canceled" (-128); pkexec exits 126 when dismissed.
    if stderr.contains("-128") || (!cfg!(target_os = "macos") && code == 126) {
        return Err("You said No in the system prompt, so it did not run.".into());
    }
    let output = tail(
        &format!("{}{stderr}", String::from_utf8_lossy(&out.stdout)),
        4000,
    );
    Ok(Ran { code, output })
}

/// A shell word in single quotes.
#[cfg(not(windows))]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Text inside an AppleScript string: backslashes and double quotes escaped.
#[cfg(not(windows))]
fn applescript_text(s: &str) -> String {
    s.replace('\\', r"\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_runs_the_command_in_its_folder_and_keeps_its_output_and_code() {
        let s = script(
            "nginx -s reload",
            Path::new(r"E:\Wnmp\nginx-bins\default"),
            Path::new(r"C:\t\out.txt"),
            Path::new(r"C:\t\code.txt"),
        );
        assert_eq!(
            s,
            "@echo off\r\ncd /d \"E:\\Wnmp\\nginx-bins\\default\"\r\nnginx -s reload > \"C:\\t\\out.txt\" 2>&1\r\necho %ERRORLEVEL% > \"C:\\t\\code.txt\"\r\n"
        );
        assert_eq!(tail("abcdef", 3), "def");
    }

    #[cfg(not(windows))]
    #[test]
    fn the_command_is_quoted_for_the_shell_and_for_the_macs_prompt() {
        assert_eq!(shell_quote("/srv/my site"), "'/srv/my site'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(applescript_text(r#"echo "a\b""#), r#"echo \"a\\b\""#);
        assert!(run("echo a\necho b", Path::new(".")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn more_than_one_line_is_never_run() {
        assert!(run("echo a\necho b", Path::new(".")).is_err());
        assert!(run("  ", Path::new(".")).is_err());
    }
}
