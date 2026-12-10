//! Test servers a step leaves running (PLAN-RUNNER-V2 64, owner 2026-12-10: a run on Windows left a second PHP
//! server behind). When a step ends, every server that listens now, did not listen when the step started and belongs
//! to the run (its working folder is in the project on Linux and macOS; on Windows it was started by an agent
//! session) is stopped, so the next step and the owner find the port free.

use std::process::Command;

/// A process listening on a TCP port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listener {
    pub pid: u32,
    pub port: u16,
}

/// The port at the end of an address (`127.0.0.1:8765`, `*:80`, `[::1]:3000`).
fn port_of(addr: &str) -> Option<u16> {
    addr.rsplit(':').next()?.trim().parse().ok()
}

/// `lsof -nP -iTCP -sTCP:LISTEN -Fpn` output: `p<pid>` lines, each followed by its `n<address>` lines.
pub fn parse_lsof(text: &str) -> Vec<Listener> {
    let mut out = Vec::new();
    let mut pid = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.trim().parse().ok();
        } else if let (Some(a), Some(pid)) = (line.strip_prefix('n'), pid)
            && let Some(port) = port_of(a)
        {
            out.push(Listener { pid, port });
        }
    }
    out.dedup();
    out
}

/// `ss -ltnpH` output: `LISTEN 0 5 127.0.0.1:8765 0.0.0.0:* users:(("php",pid=1234,fd=4))`.
pub fn parse_ss(text: &str) -> Vec<Listener> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let Some(port) = cols.get(3).and_then(|a| port_of(a)) else {
            continue;
        };
        for part in line.split("pid=").skip(1) {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(pid) = digits.parse() {
                out.push(Listener { pid, port });
            }
        }
    }
    out.dedup();
    out
}

/// `netstat -ano -p TCP` output (Windows): `  TCP    127.0.0.1:8765   0.0.0.0:0   LISTENING   1234`.
pub fn parse_netstat(text: &str) -> Vec<Listener> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5
            && cols[0].eq_ignore_ascii_case("TCP")
            && cols[3] == "LISTENING"
            && let (Some(port), Ok(pid)) = (port_of(cols[1]), cols[4].parse())
        {
            out.push(Listener { pid, port });
        }
    }
    out.dedup();
    out
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    crate::agent::no_window(&mut cmd);
    let out = cmd.output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Every process listening on a TCP port that this user may see (empty when the tool is missing).
pub fn listening() -> Vec<Listener> {
    if cfg!(windows) {
        return run("netstat", &["-ano", "-p", "TCP"])
            .map(|t| parse_netstat(&t))
            .unwrap_or_default();
    }
    if cfg!(target_os = "linux")
        && let Some(t) = run("ss", &["-ltnpH"])
    {
        let found = parse_ss(&t);
        if !found.is_empty() {
            return found;
        }
    }
    run("lsof", &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"])
        .map(|t| parse_lsof(&t))
        .unwrap_or_default()
}

/// The listeners in `now` that were not in `before` (by process and port).
pub fn new_since(before: &[Listener], now: &[Listener]) -> Vec<Listener> {
    let mut out: Vec<Listener> = now
        .iter()
        .filter(|l| !before.iter().any(|b| b.pid == l.pid))
        .copied()
        .collect();
    out.dedup_by_key(|l| l.pid);
    out
}

/// The process behind a listening port and what it was started with: which folder it runs in and its command line
/// (copy-first runs: a server the owner keeps for the project serves the original folder, not the run's copy).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServedBy {
    pub pid: u32,
    /// Its working folder (None where the system does not tell, as on Windows).
    pub cwd: Option<std::path::PathBuf>,
    /// Its command line, one argument each (empty when it could not be read).
    pub command: Vec<String>,
}

/// The process listening on `port` on this computer, with its folder and command line.
pub fn served_by(port: u16) -> Option<ServedBy> {
    let l = listening().into_iter().find(|l| l.port == port)?;
    Some(ServedBy {
        pid: l.pid,
        cwd: process_cwd(l.pid),
        command: process_command(l.pid),
    })
}

/// A process's working folder (Linux: /proc; macOS: lsof; Windows: not told).
pub fn process_cwd(pid: u32) -> Option<std::path::PathBuf> {
    if cfg!(target_os = "linux") {
        return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    }
    if cfg!(windows) {
        return None;
    }
    let out = run("lsof", &["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])?;
    out.lines()
        .find_map(|l| l.strip_prefix('n'))
        .map(std::path::PathBuf::from)
}

/// A process's command line, one argument each.
pub fn process_command(pid: u32) -> Vec<String> {
    if cfg!(target_os = "linux")
        && let Ok(b) = std::fs::read(format!("/proc/{pid}/cmdline"))
    {
        return b
            .split(|c| *c == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
    }
    let line = if cfg!(windows) {
        run(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                &format!("(Get-CimInstance Win32_Process -Filter \"ProcessId={pid}\").CommandLine"),
            ],
        )
    } else {
        run("ps", &["-ww", "-o", "command=", "-p", &pid.to_string()])
    };
    split_command_line(line.unwrap_or_default().trim())
}

/// A command line split into its arguments; double quotes keep spaces in one argument.
pub fn split_command_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// Stops a process and what it started (Windows: the whole tree).
pub fn stop(pid: u32) -> bool {
    if cfg!(windows) {
        return run("taskkill", &["/PID", &pid.to_string(), "/T", "/F"]).is_some();
    }
    let ok = Command::new("kill")
        .arg(pid.to_string())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        // A server that ignores TERM is killed after a short wait.
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if !alive(pid) {
                return true;
            }
        }
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    }
    ok
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsof_ss_and_netstat_name_each_listener() {
        let lsof = "p501\nn127.0.0.1:8765\np77\nn*:3000\nn[::1]:3000\n";
        assert_eq!(
            parse_lsof(lsof),
            vec![
                Listener {
                    pid: 501,
                    port: 8765
                },
                Listener {
                    pid: 77,
                    port: 3000
                }
            ]
        );
        let ss = "LISTEN 0 5 127.0.0.1:8765 0.0.0.0:* users:((\"php\",pid=1234,fd=4))\n\
                  LISTEN 0 4096 [::]:22 [::]:*\n";
        assert_eq!(
            parse_ss(ss),
            vec![Listener {
                pid: 1234,
                port: 8765
            }]
        );
        let netstat = "\r\nActive Connections\r\n\r\n  Proto  Local Address  Foreign Address  State  PID\r\n  \
                       TCP    127.0.0.1:8765   0.0.0.0:0   LISTENING   4321\r\n  \
                       TCP    127.0.0.1:50000  127.0.0.1:8765  ESTABLISHED  99\r\n";
        assert_eq!(
            parse_netstat(netstat),
            vec![Listener {
                pid: 4321,
                port: 8765
            }]
        );
    }

    #[test]
    fn only_servers_started_since_the_step_began_are_new() {
        let before = vec![Listener { pid: 1, port: 80 }];
        let now = vec![
            Listener { pid: 1, port: 80 },
            Listener { pid: 2, port: 8765 },
            Listener { pid: 2, port: 8766 },
        ];
        assert_eq!(
            new_since(&before, &now),
            vec![Listener { pid: 2, port: 8765 }]
        );
    }

    #[test]
    fn command_lines_split_with_quotes() {
        assert_eq!(
            split_command_line(r#"C:\php\php.exe -S "127.0.0.1:8000" -t "E:\Wnmp\my site""#),
            vec![
                r"C:\php\php.exe",
                "-S",
                "127.0.0.1:8000",
                "-t",
                r"E:\Wnmp\my site"
            ]
        );
        assert!(split_command_line("  ").is_empty());
    }

    /// A real server started in a folder, found listening, stopped, and its port free again.
    #[cfg(unix)]
    #[test]
    fn a_server_left_running_is_found_and_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let before = listening();
        let Ok(mut child) = Command::new("python3")
            .args(["-m", "http.server", "0", "--bind", "127.0.0.1"])
            .current_dir(dir.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return; // no python3 here: the parsing tests above still hold.
        };
        let pid = child.id();
        let mut found = Vec::new();
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            found = new_since(&before, &listening());
            if found.iter().any(|l| l.pid == pid) {
                break;
            }
        }
        assert!(found.iter().any(|l| l.pid == pid), "{found:?}");
        assert!(stop(pid));
        let _ = child.wait();
        assert!(!listening().iter().any(|l| l.pid == pid));
    }
}
