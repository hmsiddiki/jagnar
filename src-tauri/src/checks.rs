//! Runs a project's check command (its test command) for a plan step, with a time limit, and keeps its output.

use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Output kept from a check (the tail matters most; failures are picked out by the interface).
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckResult {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    /// Standard output and error together, cut to the last part when very long.
    pub output: String,
}

/// The shell a command runs in. `like_agent`: a plan run's checks run where the agent's own commands run (Git Bash on
/// Windows, when there is one); everything else (test-build recipes with Windows paths) keeps cmd on Windows.
fn shell(command: &str, like_agent: bool) -> Command {
    let mut c = shell_only(command, like_agent);
    // Local test certificates (mkcert) are trusted by checks and test builds, as by the agent.
    c.envs(crate::local_trust::env());
    if let Some(lang) = utf8_locale(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty())) {
        c.env("LANG", lang);
    }
    c
}

/// The UTF-8 locale a command gets when the master has none (F46, Mac b6 r71: a window opened from the Finder has no
/// LANG, so a check `grep -E '... °?C'` failed on the right output while the agent's own shell passed it; macOS grep
/// with no locale at all mis-reads such patterns). None when a locale is set already, and on Windows.
fn utf8_locale(is_set: impl Fn(&str) -> bool) -> Option<&'static str> {
    if cfg!(windows) || ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|k| is_set(k)) {
        return None;
    }
    Some(if cfg!(target_os = "macos") {
        "en_US.UTF-8"
    } else {
        "C.UTF-8"
    })
}

fn shell_only(command: &str, like_agent: bool) -> Command {
    // b11 (Windows split run, 2026-11-29): a step's check ran in cmd, where a check written as a shell command
    // (`cd x && ...`, `$VAR`, `/tmp`) could never pass.
    if let Some(bash) = crate::agent_tools::git_bash().filter(|_| like_agent) {
        let mut c = Command::new(bash);
        c.args(["-c", command]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        return c;
    }
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/D", "/S", "/C"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // As typed: cmd /S takes off only the outer quotes. Passed as a normal argument, the quotes inside the
            // command were escaped as \" and cmd could not read them (`cmd /C "a && b"` failed).
            c.raw_arg(format!("\"{command}\""));
            c.creation_flags(0x0800_0000);
        }
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        // Its own process group, so a timeout can stop everything it started.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            c.process_group(0);
        }
        c
    }
}

/// Stops a command and everything it started (a test runner may start other programs that keep running).
pub fn kill_tree(child: &mut std::process::Child) {
    let pid = child.id().to_string();
    if cfg!(windows) {
        let mut k = Command::new("taskkill");
        k.args(["/T", "/F", "/PID", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            k.creation_flags(0x0800_0000);
        }
        let _ = k.status();
    } else {
        #[cfg(unix)]
        kill_group(child.id());
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Sends SIGKILL to the process group led by `pid` (a child started with `process_group(0)`), straight through the
/// system call. Not the `kill` program: some versions read `kill -9 -<pid>` wrongly and signalled every process of
/// the user, which ended the test run and the CI runner with it. Does nothing unless `pid` really leads its group.
#[cfg(unix)]
pub fn kill_group(pid: u32) {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pid <= 1 {
        return;
    }
    // SAFETY: plain system calls on a positive pid; a group that is gone gives an error that is ignored.
    unsafe {
        if libc::getpgid(pid) == pid && pid != libc::getpgrp() {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
}

/// Collects a stream on its own thread; the result is waited for only a short time after the command ends, since a
/// program the command left running could keep the stream open.
fn collect(mut stream: impl Read + Send + 'static) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = stream.read_to_end(&mut b);
        let _ = tx.send(b);
    });
    rx
}

fn keep_tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(MAX_OUTPUT_BYTES);
    let text = String::from_utf8_lossy(&bytes[start..]).to_string();
    if start > 0 {
        format!("[… earlier output cut …]\n{text}")
    } else {
        text
    }
}

/// Starts a command in the background (a test build's app, 24y Y8), its output going to `log`. The caller stops it
/// with [`kill_tree`].
pub fn start(dir: &Path, command: &str, log: &Path) -> Result<std::process::Child, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("nothing to start".into());
    }
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out = std::fs::File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    shell(command, false)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .env("NO_COLOR", "1")
        .spawn()
        .map_err(|e| e.to_string())
}

pub fn run(dir: &Path, command: &str, timeout: Duration) -> Result<CheckResult, String> {
    run_in(dir, command, timeout, &[], false)
}

/// A plan run's check (a step's Check: line, the project's test command during a run): in the agent's own shell.
pub fn run_like_agent(dir: &Path, command: &str, timeout: Duration) -> Result<CheckResult, String> {
    run_in(dir, command, timeout, &[], true)
}

/// A v2 plan run's check, proof or test command, with extra environment variables (the project's secrets): in the
/// agent's own shell, as [`run_like_agent`] (b11). In cmd on Windows, a check written as a shell command (`grep -q x
/// f || exit 1`) could never pass, so every step failed its checks there.
pub fn run_with_env(
    dir: &Path,
    command: &str,
    timeout: Duration,
    env: &[(String, String)],
) -> Result<CheckResult, String> {
    run_in(dir, command, timeout, env, true)
}

fn run_in(
    dir: &Path,
    command: &str,
    timeout: Duration,
    env: &[(String, String)],
    like_agent: bool,
) -> Result<CheckResult, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("This project has no test command. Set one in the project's settings.".into());
    }
    let started = Instant::now();
    let mut child = shell(command, like_agent)
        .current_dir(dir)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CI", "1")
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .spawn()
        .map_err(|e| format!("The test command could not start: {e}"))?;
    let out_rx = collect(child.stdout.take().ok_or("no output")?);
    let err_rx = collect(child.stderr.take().ok_or("no error output")?);
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            kill_tree(&mut child);
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let grace = Duration::from_secs(2);
    let mut bytes = out_rx.recv_timeout(grace).unwrap_or_default();
    let errors = err_rx.recv_timeout(grace).unwrap_or_default();
    if !errors.is_empty() {
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(&errors);
    }
    let exit_code = status.and_then(|s| s.code());
    Ok(CheckResult {
        ok: !timed_out && exit_code == Some(0),
        exit_code,
        timed_out,
        duration_ms: started.elapsed().as_millis() as u64,
        output: keep_tail(&bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f46_utf8_locale_only_when_none_is_set() {
        if cfg!(windows) {
            assert_eq!(utf8_locale(|_| false), None);
            return;
        }
        assert!(utf8_locale(|_| false).is_some_and(|l| l.ends_with("UTF-8")));
        assert_eq!(utf8_locale(|k| k == "LANG"), None);
        assert_eq!(utf8_locale(|k| k == "LC_ALL"), None);
        assert_eq!(utf8_locale(|k| k == "LC_CTYPE"), None);
    }

    #[test]
    fn passes_fails_and_keeps_output_of_both_streams() {
        let dir = tempfile::tempdir().unwrap();
        let ok = run(dir.path(), "echo all good", Duration::from_secs(20)).unwrap();
        assert!(ok.ok);
        assert!(ok.output.contains("all good"));
        let fail = run(
            dir.path(),
            "echo broken 1>&2 && exit 3",
            Duration::from_secs(20),
        )
        .unwrap();
        assert!(!fail.ok);
        assert_eq!(fail.exit_code, Some(3));
        assert!(fail.output.contains("broken"));
        assert!(run(dir.path(), "  ", Duration::from_secs(1)).is_err());
    }

    #[test]
    fn stops_a_command_that_runs_too_long() {
        let dir = tempfile::tempdir().unwrap();
        let slow = if cfg!(windows) {
            "ping -n 30 127.0.0.1 >NUL"
        } else {
            "sleep 30"
        };
        let r = run(dir.path(), slow, Duration::from_millis(500)).unwrap();
        assert!(r.timed_out);
        assert!(!r.ok);
        assert!(r.duration_ms < 10_000);
    }

    /// Whether a process with this id is still running.
    fn alive(pid: u32) -> bool {
        if cfg!(windows) {
            let mut c = Command::new("tasklist");
            c.args(["/NH", "/FI", &format!("PID eq {pid}")]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
            }
            c.output()
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .split_whitespace()
                        .any(|w| w == pid.to_string())
                })
                .unwrap_or(false)
        } else {
            #[cfg(unix)]
            {
                // SAFETY: signal 0 only checks that the process exists.
                unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
            }
            #[cfg(not(unix))]
            false
        }
    }

    #[test]
    fn kill_tree_stops_the_process_and_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("child.pid");
        // A parent that starts a long-running child, writes the child's id and waits for it.
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("powershell");
            c.args([
                "-NoProfile",
                "-Command",
                &format!(
                    "$p = Start-Process ping -ArgumentList '-n','60','127.0.0.1' -PassThru -WindowStyle Hidden; \
                     Set-Content -Path '{}' -Value $p.Id; Start-Sleep 60",
                    pid_file.display()
                ),
            ]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
            }
            c
        } else {
            let mut c = Command::new("sh");
            c.args([
                "-c",
                &format!("sleep 60 & echo $! > '{}'; wait", pid_file.display()),
            ]);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                c.process_group(0);
            }
            c
        };
        let mut parent = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // A cold PowerShell on a busy CI runner can take well over 20 seconds to start the child.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let child = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the child never started"
            );
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(alive(child));
        let parent_pid = parent.id();
        // Windows: held handles, not ids. Under the full suite a stopped process's id was given to a new process
        // within seconds and tasklist found "the child still running" (failed the 0.1.62 release baseline once).
        #[cfg(windows)]
        let held = [hold(child), hold(parent_pid)];
        kill_tree(&mut parent);
        #[cfg(windows)]
        {
            let [c, p] = held;
            assert!(ended(p), "the parent is still running");
            assert!(ended(c), "the child is still running");
        }
        #[cfg(not(windows))]
        {
            // A stopped process can linger a moment before the system clears it.
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            while (alive(child) || alive(parent_pid)) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(!alive(parent_pid), "the parent is still running");
            assert!(!alive(child), "the child is still running");
        }
    }

    /// A handle that waits for the process to end; it names that process even after its id is given to another.
    #[cfg(windows)]
    fn hold(pid: u32) -> windows_sys::Win32::Foundation::HANDLE {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        // SAFETY: plain call; a null handle is checked below.
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(!h.is_null(), "process {pid} could not be held");
        h
    }

    /// The held process ended (waits up to 15 s; a busy machine can be slow to finish a stop), then lets go of it.
    #[cfg(windows)]
    fn ended(h: windows_sys::Win32::Foundation::HANDLE) -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: h came from OpenProcess and is closed once, here.
        unsafe {
            let done = WaitForSingleObject(h, 15_000) == WAIT_OBJECT_0;
            CloseHandle(h);
            done
        }
    }

    /// b11 (Windows split run, 2026-11-29): a check written as a shell command (variables, test, &&) ran in cmd on
    /// Windows and could never pass; with Git for Windows it runs in Git Bash, as the agent's own commands do.
    #[test]
    fn a_shell_written_check_runs_in_git_bash_on_windows() {
        if cfg!(windows) && crate::agent_tools::git_bash().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let r = run_like_agent(
            dir.path(),
            r#"x=1; [ "$x" = 1 ] && echo "ok-$x" && test -d /tmp"#,
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(r.ok, "{}", r.output);
        assert!(r.output.contains("ok-1"), "{}", r.output);
    }

    #[test]
    fn keeps_the_end_of_very_long_output() {
        let long = vec![b'x'; MAX_OUTPUT_BYTES + 10];
        let kept = keep_tail(&long);
        assert!(kept.starts_with("[… earlier output cut …]"));
        assert!(kept.len() <= MAX_OUTPUT_BYTES + 40);
    }
}
