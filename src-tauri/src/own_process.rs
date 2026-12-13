//! Stopping a process the run itself started (found on a real run, 2026-11-28): a step started a demo server, the
//! never-list refused its `kill`, the server kept the port and the next step's check failed. A kill of a process
//! that belongs to the project or the run is the step cleaning up after itself; any other kill stays refused.

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// Told to the agent with a refused stop command, so it stops its own process the way the rules let it.
pub const STOP_HINT: &str = "To stop a process this project started (a server or watcher a step opened), give its \
     number itself: `kill 12345` (Linux, macOS) or `taskkill /PID 12345 /F` (Windows), alone in the command, not in \
     a variable; Jagnar allows it when the process belongs to the project. Find the number with `ps`, `pgrep -f` or \
     `lsof -i :PORT`.";

/// Whether a command part is a stop command at all (kill, taskkill, Stop-Process), whatever it names.
pub fn is_stop(part: &str) -> bool {
    static STOPS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s*(kill|taskkill|stop-process)\b").unwrap());
    STOPS.is_match(part)
}

/// `$(cat FILE)` and `` `cat FILE` `` with a process number written in FILE (a pid file, absolute or in the project)
/// put in, so `kill $(cat server.pid)` is judged by the number it names.
fn with_pid_files(part: &str, root: &Path) -> String {
    static CAT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#""?(?:\$\(\s*cat\s+([^\s)`"]+)\s*\)|`\s*cat\s+([^\s)`"]+)\s*`)"?"#).unwrap()
    });
    CAT.replace_all(part, |c: &regex::Captures| {
        let file = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str());
        let path = if Path::new(file).is_absolute() {
            Path::new(file).to_path_buf()
        } else {
            root.join(file)
        };
        std::fs::read_to_string(&path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().all(|ch| ch.is_ascii_digit()))
            .unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

/// The process ids a stop command names, when the whole command is only that: `kill [-SIG] <pid>...`,
/// `taskkill [/F] [/T] /PID <pid>...`, `Stop-Process [-Id] <pid>[,<pid>] [-Force]`, with an optional
/// `2>/dev/null` or `>/dev/null 2>&1` at the end. None for anything else (a name, a pattern, a variable).
pub fn stop_pids(part: &str) -> Option<Vec<u32>> {
    static TAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*(2>\s*/dev/null|>\s*/dev/null\s+2>&1)\s*$").unwrap());
    static KILL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^kill(\s+-(?:[0-9]+|[A-Z]+|s\s+[A-Z0-9]+))*((?:\s+[0-9]+)+)$").unwrap()
    });
    static TASKKILL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^taskkill((?:\s+/(?:f|t))*(?:\s+/pid\s+[0-9]+)+(?:\s+/(?:f|t))*)$")
            .unwrap()
    });
    static STOP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^stop-process(?:\s+-id)?\s+([0-9]+(?:\s*,\s*[0-9]+)*)(?:\s+-force)?$")
            .unwrap()
    });
    static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").unwrap());
    let p = TAIL.replace(part.trim(), "");
    let p = p.trim();
    let digits = if let Some(c) = KILL.captures(p) {
        c[2].to_string()
    } else if let Some(c) = TASKKILL.captures(p) {
        static PID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)/pid\s+([0-9]+)").unwrap());
        PID.captures_iter(&c[1])
            .map(|m| m[1].to_string())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        STOP.captures(p)?[1].to_string()
    };
    let pids: Vec<u32> = NUM
        .find_iter(&digits)
        .filter_map(|m| m.as_str().parse().ok())
        .collect();
    (!pids.is_empty()).then_some(pids)
}

/// Whether the process belongs to the project or the run: never this process, its parent or pid 0/1. On Linux and
/// macOS its working folder is inside the project; on Windows it was started (through
/// any number of steps) by this Jagnar.
pub fn belongs(pid: u32, root: &Path) -> bool {
    let me = std::process::id();
    if pid <= 1 || pid == me || Some(pid) == parent_of(me) {
        return false;
    }
    if cfg!(windows) {
        return in_agent_job(pid) || descends_from_me(pid);
    }
    let Some(cwd) = cwd_of(pid) else {
        return false;
    };
    std::fs::canonicalize(root)
        .map(|b| cwd.starts_with(&b))
        .unwrap_or(false)
}

/// A server a step left running that the runner may stop when the step ends (step 64): on Windows one started by an
/// agent session (in the agent job, never Jagnar's own helpers); elsewhere one whose working folder is in the project.
pub fn started_by_run(pid: u32, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let me = std::process::id();
        let _ = root;
        pid > 1 && pid != me && in_agent_job(pid)
    }
    #[cfg(not(windows))]
    {
        belongs(pid, root)
    }
}

/// `belongs` for a number that may be Windows' own or Git Bash's (`kill N` in Git Bash names Git Bash's number;
/// `taskkill` and `netstat -ano` name Windows'): the v2 gate sees only the number.
pub fn belongs_number(pid: u32, root: &Path) -> bool {
    belongs(pid, root) || msys_winpid(pid).is_some_and(|w| w != pid && belongs(w, root))
}

/// A stop command part whose every process belongs to the project or the run.
pub fn stops_own(part: &str, root: &Path) -> bool {
    let part = part.trim().trim_start_matches(['(', '{', ' ']);
    // b10 (Windows): `kill N` runs in Git Bash, where N is Git Bash's own number for the process; Windows knows it by
    // another. taskkill and Stop-Process name Windows numbers already.
    let in_bash = part.starts_with("kill");
    stop_pids(&with_pid_files(part, root)).is_some_and(|pids| {
        pids.iter().all(|&p| {
            let p = if in_bash {
                msys_winpid(p).unwrap_or(p)
            } else {
                p
            };
            belongs(p, root)
        })
    })
}

/// `kill $!`, or `kill $pid` where the same command set `pid=$!`: it stops the background job this very command
/// started, never anything else (an end check that starts the demo server, fetches it, and stops it again).
pub fn stops_own_job(part: &str, whole: &str) -> bool {
    static KILL_VAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^kill(?:\s+-(?:[0-9]+|[A-Z]+))*\s+"?\$(?:(!)|\{?([A-Za-z_][A-Za-z0-9_]*)\}?)"?(?:\s*(?:2>\s*/dev/null|>\s*/dev/null\s+2>&1|\|\|\s*true))?$"#,
        )
        .unwrap()
    });
    // ST3: `(node server.js & echo $! > /tmp/s.pid); ...; kill "$(cat /tmp/s.pid)"`: the pid file this same command
    // fills from $! (judged before it runs, the file still held an earlier run's number and the stop was refused).
    static KILL_FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"^kill(?:\s+-(?:[0-9]+|[A-Z]+))*\s+"?\$\(\s*cat\s+([^\s)`"]+)\s*\)"?(?:\s*(?:2>\s*/dev/null|>\s*/dev/null\s+2>&1|\|\|\s*true))?$"#,
        )
        .unwrap()
    });
    // A stop inside a group: `(kill $! 2>/dev/null; sleep 1)`.
    let part = part.trim().trim_start_matches(['(', '{', ' ']).trim();
    if let Some(c) = KILL_FILE.captures(part) {
        let file = regex::escape(&c[1]);
        return Regex::new(&format!(r#"echo\s+"?\$!"?\s*>\s*{file}(?:$|[\s;&|)])"#))
            .is_ok_and(|set| set.is_match(whole));
    }
    let Some(c) = KILL_VAR.captures(part) else {
        return false;
    };
    if c.get(1).is_some() {
        return true;
    }
    let name = regex::escape(&c[2]);
    Regex::new(&format!(r"(?:^|[\s;&|(]){name}=\$!(?:$|[\s;&|)])"))
        .is_ok_and(|set| set.is_match(whole))
}

#[cfg(target_os = "linux")]
fn cwd_of(pid: u32) -> Option<std::path::PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "macos")]
fn cwd_of(pid: u32) -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix('n'))
        .map(std::path::PathBuf::from)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn cwd_of(_pid: u32) -> Option<std::path::PathBuf> {
    None
}

/// What a running process is, told in words that stay true when its number changes.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcInfo {
    /// The program's file name (`php`, `php.exe`).
    pub name: String,
    /// Its whole command line.
    pub cmdline: String,
    /// The TCP ports it listens on.
    pub ports: Vec<u16>,
}

/// What the system says about a process number.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    Is(ProcInfo),
    /// There is no such process any more.
    Gone,
    /// The system could not be asked.
    Unknown,
}

/// What a process number is now: its program, command line and listening ports (a stop request is worded and granted
/// by these, never by a number that is reused or gone). On Windows a Git Bash number is tried as the Windows one too.
pub fn describe(pid: u32) -> Seen {
    if pid == 0 {
        return Seen::Gone;
    }
    match describe_system(pid) {
        Seen::Gone => match msys_winpid(pid).filter(|w| *w != pid) {
            Some(w) => describe_system(w),
            None => Seen::Gone,
        },
        other => other,
    }
}

#[cfg(unix)]
fn describe_system(pid: u32) -> Seen {
    let ps = |what: &str| {
        std::process::Command::new("ps")
            .args(["-o", what, "-p", &pid.to_string()])
            .output()
    };
    let (Ok(comm), Ok(args)) = (ps("comm="), ps("args=")) else {
        return Seen::Unknown;
    };
    let comm = String::from_utf8_lossy(&comm.stdout).trim().to_string();
    if comm.is_empty() {
        return Seen::Gone;
    }
    let name = comm.rsplit('/').next().unwrap_or(&comm).to_string();
    let ports = std::process::Command::new("lsof")
        .args([
            "-nP",
            "-a",
            "-p",
            &pid.to_string(),
            "-iTCP",
            "-sTCP:LISTEN",
            "-Fn",
        ])
        .output()
        .map(|o| listen_ports(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    Seen::Is(ProcInfo {
        name,
        cmdline: String::from_utf8_lossy(&args.stdout).trim().to_string(),
        ports,
    })
}

#[cfg(windows)]
fn describe_system(pid: u32) -> Seen {
    use std::os::windows::process::CommandExt;
    let run = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
    };
    let script = format!(
        "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}'; if ($p) {{ $p.Name; $p.CommandLine }}"
    );
    let Ok(out) = run(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &script],
    ) else {
        return Seen::Unknown;
    };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut lines = text.lines();
    let Some(name) = lines.next().map(str::trim).filter(|n| !n.is_empty()) else {
        return Seen::Gone;
    };
    let cmdline = lines.next().unwrap_or("").trim().to_string();
    let ports = run("netstat", &["-ano", "-p", "TCP"])
        .map(|o| netstat_ports(&String::from_utf8_lossy(&o.stdout), pid))
        .unwrap_or_default();
    Seen::Is(ProcInfo {
        name: name.to_string(),
        cmdline,
        ports,
    })
}

#[cfg(not(any(unix, windows)))]
fn describe_system(_pid: u32) -> Seen {
    Seen::Unknown
}

/// `lsof -Fn` lines (`n*:8765`, `n127.0.0.1:8765`, `n[::1]:8765`) read into ports.
#[cfg(any(unix, test))]
fn listen_ports(out: &str) -> Vec<u16> {
    let mut ports: Vec<u16> = out
        .lines()
        .filter_map(|l| l.strip_prefix('n'))
        .filter_map(|a| a.rsplit_once(':'))
        .filter_map(|(_, p)| p.trim().parse().ok())
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// `netstat -ano` lines of a process in LISTENING state read into ports.
#[cfg(any(windows, test))]
fn netstat_ports(out: &str, pid: u32) -> Vec<u16> {
    let mut ports: Vec<u16> = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .filter(|w| {
            w.len() >= 5 && w[3].eq_ignore_ascii_case("LISTENING") && w[4] == pid.to_string()
        })
        .filter_map(|w| w[1].rsplit_once(':').and_then(|(_, p)| p.parse().ok()))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

#[cfg(unix)]
fn parent_of(pid: u32) -> Option<u32> {
    if pid == std::process::id() {
        // SAFETY: getppid has no preconditions.
        return Some(unsafe { libc::getppid() } as u32);
    }
    None
}

#[cfg(windows)]
fn parent_of(pid: u32) -> Option<u32> {
    parents().get(&pid).copied()
}

#[cfg(not(any(unix, windows)))]
fn parent_of(_pid: u32) -> Option<u32> {
    None
}

#[cfg(windows)]
fn parents() -> std::collections::HashMap<u32, u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut map = std::collections::HashMap::new();
    // SAFETY: the snapshot handle is checked and closed; the entry struct is sized as the API requires.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return map;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                map.insert(e.th32ProcessID, e.th32ParentProcessID);
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    map
}

#[cfg(windows)]
fn descends_from_me(pid: u32) -> bool {
    let me = std::process::id();
    let map = parents();
    let mut at = pid;
    for _ in 0..64 {
        match map.get(&at) {
            Some(&p) if p == me => return true,
            Some(&p) if p != 0 && p != at => at = p,
            _ => return false,
        }
    }
    false
}

#[cfg(not(windows))]
fn descends_from_me(_pid: u32) -> bool {
    false
}

/// b10 (Windows): one job object for every agent session this Jagnar starts. Windows keeps a process in its job when
/// the process that started it ends, so a demo server started in the background by a shell that has since ended is
/// still known as the run's own. No limits are set: no breakaway (Git Bash's runtime leaves any job that allows it,
/// which made its background processes strangers again; Node's libuv never asks to leave), and nothing is ended when
/// the job closes.
#[cfg(windows)]
fn agent_job() -> Option<isize> {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::CreateJobObjectW;
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    // SAFETY: a new, unnamed job object; the handle is kept for the life of the process.
    *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        (!job.is_null()).then_some(job as isize)
    })
}

/// Puts an agent session's process into the agent job (Windows); elsewhere its process group does this already.
pub fn adopt(child: &std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        if let Some(job) = agent_job() {
            // SAFETY: the job handle lives as long as the process; the child's handle is valid while `child` is.
            unsafe {
                windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(
                    job as _,
                    child.as_raw_handle() as _,
                );
            }
        }
    }
    #[cfg(not(windows))]
    let _ = child;
}

#[cfg(windows)]
fn in_agent_job(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::IsProcessInJob;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let Some(job) = agent_job() else {
        return false;
    };
    // SAFETY: the process handle is checked and closed; IsProcessInJob only reads.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut inside = 0;
        let ok = IsProcessInJob(h, job as _, &mut inside) != 0;
        CloseHandle(h);
        ok && inside != 0
    }
}

#[cfg(not(windows))]
fn in_agent_job(_pid: u32) -> bool {
    false
}

/// b10 (Windows): the Windows number of a Git Bash process number (Git Bash keeps it in /proc/<n>/winpid), read with
/// Git's own `cat`. None when there is no Git Bash or no such process.
#[cfg(windows)]
fn msys_winpid(pid: u32) -> Option<u32> {
    use std::os::windows::process::CommandExt;
    let cat = git_root()?.join("usr").join("bin").join("cat.exe");
    let out = std::process::Command::new(cat)
        .arg(format!("/proc/{pid}/winpid"))
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(not(windows))]
fn msys_winpid(_pid: u32) -> Option<u32> {
    None
}

#[cfg(windows)]
use crate::agent_tools::git_root;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_plain_stop_commands_by_number() {
        assert_eq!(stop_pids("kill 67381"), Some(vec![67381]));
        assert_eq!(stop_pids("kill -9 12 34"), Some(vec![12, 34]));
        assert_eq!(stop_pids("kill -TERM 12 2>/dev/null"), Some(vec![12]));
        assert_eq!(stop_pids("kill -s KILL 12"), Some(vec![12]));
        assert_eq!(stop_pids("taskkill /F /PID 4412"), Some(vec![4412]));
        assert_eq!(stop_pids("taskkill /PID 1 /PID 2 /T"), Some(vec![1, 2]));
        assert_eq!(stop_pids("Stop-Process -Id 77 -Force"), Some(vec![77]));
        assert_eq!(stop_pids("kill $(cat server.pid)"), None);
        assert_eq!(stop_pids("kill %1"), None);
        assert_eq!(stop_pids("pkill -f node"), None);
        assert_eq!(stop_pids("taskkill /IM node.exe /F"), None);
        assert_eq!(stop_pids("kill 12; rm -rf /"), None);
    }

    #[test]
    fn never_this_process_or_init() {
        let root = std::env::temp_dir();
        assert!(!belongs(std::process::id(), &root));
        assert!(!belongs(1, &root));
        assert!(!belongs(0, &root));
    }

    /// b10 (Windows split run, 2026-11-29): a step's shell started its demo server in the background and ended; the
    /// agent's `kill <n>` named Git Bash's number for it and was refused twice, so the server stayed. A process an
    /// agent session started stays its own after its shell ended; one started outside the agent job does not.
    #[cfg(windows)]
    #[test]
    fn b10_a_background_process_from_an_ended_git_bash_is_the_runs_own_by_its_bash_number() {
        // Without Git for Windows there is no Git Bash to test with (and no Git Bash numbers to read).
        let Some(bash) = git_root().map(|g| g.join("bin").join("bash.exe")) else {
            eprintln!("no Git for Windows here: skipped");
            return;
        };
        assert!(bash.is_file(), "{}", bash.display());
        let root = std::env::temp_dir();
        let start = |adopted: bool| -> u32 {
            let child = std::process::Command::new(&bash)
                .args(["-c", "sleep 0.5; sleep 60 >/dev/null 2>&1 & echo $!"])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            if adopted {
                adopt(&child);
            }
            let out = child.wait_with_output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
        };
        let own = start(true);
        let other = start(false);
        let own_ok = stops_own(&format!("kill {own}"), &root);
        let other_ok = stops_own(&format!("kill {other}"), &root);
        for n in [own, other] {
            if let Some(w) = msys_winpid(n) {
                let _ = std::process::Command::new("taskkill")
                    .args(["/PID", &w.to_string(), "/F"])
                    .output();
            }
        }
        assert!(
            own_ok,
            "the run's own background process was not recognised"
        );
        assert!(
            !other_ok,
            "a process outside the agent job counted as the run's own"
        );
    }

    /// A process started in the project folder (Unix) or by this process (Windows) belongs; it can be stopped.
    #[test]
    fn a_process_started_in_the_project_belongs() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "ping -n 30 127.0.0.1 >NUL"])
                .current_dir(dir.path())
                .spawn()
                .unwrap()
        } else {
            std::process::Command::new("sleep")
                .arg("30")
                .current_dir(dir.path())
                .spawn()
                .unwrap()
        };
        let ok = belongs(child.id(), dir.path());
        let _ = child.kill();
        let _ = child.wait();
        assert!(ok);
    }

    #[test]
    fn listening_ports_are_read_from_lsof_and_netstat_lines() {
        assert_eq!(
            listen_ports("p1\nn*:8765\nn127.0.0.1:8765\nn[::1]:3000\n"),
            vec![3000, 8765]
        );
        let net = "  TCP    127.0.0.1:8765    0.0.0.0:0    LISTENING    35992\n  TCP    0.0.0.0:3306    0.0.0.0:0    LISTENING    4000\n";
        assert_eq!(netstat_ports(net, 35992), vec![8765]);
        assert!(netstat_ports(net, 1).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_running_process_is_described_and_a_gone_one_is_gone() {
        let mut c = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        match describe(c.id()) {
            Seen::Is(i) => {
                assert_eq!(i.name, "sleep");
                assert!(i.cmdline.contains("sleep 30"), "{i:?}");
            }
            other => panic!("{other:?}"),
        }
        c.kill().unwrap();
        c.wait().unwrap();
        assert_eq!(describe(c.id()), Seen::Gone);
    }
}
