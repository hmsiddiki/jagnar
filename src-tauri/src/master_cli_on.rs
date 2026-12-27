// `jagnar-master on <machine> run <command>`: runs a shell command on one of your machines (a device signed in to
// your account, or a server) in a terminal there, the way a window's terminal reaches it (the relay for a machine
// away from home), prints what it printed and ends with its exit code. For builds and checks on a machine that is not
// on this network; only your own linked machines answer, as for a window. On a Windows machine the command is a
// PowerShell one; elsewhere it is one for the machine's own shell.

use super::cli::call;
use super::{Value, ensure_service, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: jagnar-master on [--timeout <seconds>] <machine name or id> run <command …>
       jagnar-master on [--timeout <seconds>] <machine name or id> run -   (the command from standard input)
On a Windows machine the command runs in PowerShell.";

/// What the command's end is marked with in the terminal's output: the mark and its exit code.
const MARK: &str = "__jagnar_done_";
/// What the command's output starts after: the prompt and the typed line before it are not printed.
const START: &str = "__jagnar_start__";

/// `jagnar-master on …`; `args` are the words after `on`.
pub fn on_cli(dir: &Path, args: &[String]) -> Result<(), String> {
    let (machine, command, timeout) = parse(args)?;
    let command = if command == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| e.to_string())?;
        s
    } else {
        command
    };
    let server = reach(dir, &machine)?;
    let mut print = |shown: &str| {
        let mut o = std::io::stdout();
        let _ = o.write_all(shown.as_bytes());
        let _ = o.flush();
    };
    let code = run_on(
        dir,
        &server,
        &|_| command.clone(),
        Duration::from_secs(timeout.max(1)),
        &mut print,
    )?;
    if code != 0 {
        std::process::exit(code.clamp(1, 255));
    }
    Ok(())
}

/// The machine, the command (every word after `run`, as given) and the time limit (`--timeout` before the machine).
fn parse(args: &[String]) -> Result<(String, String, u64), String> {
    let mut timeout = 3600;
    let mut rest = args;
    while let [flag, value, more @ ..] = rest {
        if flag != "--timeout" {
            break;
        }
        timeout = value.parse().map_err(|_| USAGE.to_string())?;
        rest = more;
    }
    match rest {
        [machine, run, command @ ..] if run == "run" && !command.is_empty() => {
            Ok((machine.clone(), command.join(" "), timeout))
        }
        _ => Err(USAGE.into()),
    }
}

/// What a phone answers when a command or its files are asked for (PLAN-SELF 2).
pub const PHONES_CANNOT: &str =
    "Phones cannot run commands or show their files: pick a computer or a server.";

/// The server entry's id that reaches the machine named, opened (an account device not opened yet) and connected.
/// A phone is refused ([`PHONES_CANNOT`]). Used by `jagnar-master on` and by the chats' machine tools (mcp_machines.rs).
pub fn reach(dir: &Path, machine: &str) -> Result<String, String> {
    let servers = || -> Result<Vec<Value>, String> {
        Ok(call(dir, "servers_list", json!({}))?["servers"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    };
    let mut list = servers()?;
    let mut found = pick(&list, machine);
    if found.is_none() {
        let devices = call(dir, "account_list", json!({}))?;
        let devices = devices.as_array().cloned().unwrap_or_default();
        let Some(d) = pick(&devices, machine) else {
            let names: Vec<&str> = list
                .iter()
                .chain(devices.iter())
                .filter_map(|v| v["name"].as_str())
                .collect();
            return Err(format!(
                "No machine called {machine}. Yours: {}.",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        };
        if d["kind"] == "phone" {
            return Err(PHONES_CANNOT.into());
        }
        let id = call(dir, "account_device_open", json!({"id": d["id"]}))?["server"]
            .as_str()
            .unwrap_or("")
            .to_string();
        list = servers()?;
        found = list.iter().find(|s| s["id"] == id.as_str()).cloned();
    }
    let server = found.ok_or_else(|| format!("{machine} could not be opened."))?;
    let id = server["id"].as_str().unwrap_or("").to_string();
    let states = call(dir, "remote_states", json!({}))?;
    if states[&id]["state"] != "on" {
        call(dir, "remote_connect", server.clone())
            .map_err(|e| format!("{machine} did not connect: {e}"))?;
    }
    Ok(id)
}

/// The entry whose name (any case) or id is `machine`.
fn pick(list: &[Value], machine: &str) -> Option<Value> {
    let m = machine.trim().to_lowercase();
    list.iter()
        .find(|v| {
            v["name"].as_str().is_some_and(|n| n.to_lowercase() == m)
                || v["id"].as_str() == Some(machine)
                || v["machine"].as_str() == Some(machine)
                || v["machineId"].as_str() == Some(machine)
        })
        .cloned()
}

/// Runs a command in a new terminal on the server's machine; hands its output to `out` as it comes; answers its exit
/// code. `command` makes the command for the machine's system (true: Windows, where it is a PowerShell one).
pub fn run_on(
    dir: &Path,
    server: &str,
    command: &dyn Fn(bool) -> String,
    timeout: Duration,
    out: &mut dyn FnMut(&str),
) -> Result<i32, String> {
    let projects = call(
        dir,
        "remote_call",
        json!({"master": server, "cmd": "projects_list", "args": {}}),
    )?;
    // A terminal opens in a project folder there; the command starts in the home folder.
    let project = projects
        .as_array()
        .and_then(|a| a.first())
        .and_then(|p| p["id"].as_str())
        .ok_or(
            "That machine has no project open: a terminal there opens in one. Add one there first.",
        )?
        .to_string();
    let shells = call(
        dir,
        "remote_call",
        json!({"master": server, "cmd": "term_shells", "args": {}}),
    )?;
    let windows = is_windows(&shells);
    let command = command(windows);
    let command = command.as_str();
    let (stream, token) = ensure_service(dir)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut w = stream.try_clone().map_err(|e| e.to_string())?;
    let send = |w: &mut std::net::TcpStream, id: u64, cmd: &str, args: Value| {
        writeln!(
            w,
            "{}",
            json!({"id": id, "cmd": "remote_call", "args": {"master": server, "cmd": cmd, "args": args, "streams": cmd == "term_spawn", "onEvent": "t"}})
        )
        .map_err(|e| e.to_string())
    };
    writeln!(w, "{}", json!({"token": token, "from": "cli"})).map_err(|e| e.to_string())?;
    send(
        &mut w,
        1,
        "term_spawn",
        json!({"projectId": project, "shell": if windows { "cmd" } else { "" }, "cols": 200, "rows": 50}),
    )?;
    let mut reader = BufReader::new(stream);
    let mut term = String::new();
    let mut output = Output::default();
    let started = Instant::now();
    let mut line = String::new();
    let mut next_id = 2;
    loop {
        if started.elapsed() > timeout {
            if !term.is_empty() {
                let _ = send(&mut w, next_id, "term_kill", json!({"id": term}));
            }
            return Err(format!(
                "Stopped after {} s: it had not ended.",
                timeout.as_secs()
            ));
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return Err("The connection to the master ended.".into()),
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.to_string()),
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg["id"] == 1 {
            if let Some(e) = msg.get("err") {
                return Err(e
                    .as_str()
                    .unwrap_or("The terminal did not open.")
                    .to_string());
            }
            term = msg["ok"].as_str().unwrap_or("").to_string();
            // No echo of what is typed, then the command, then the mark with its exit code.
            let typed = if windows {
                typed_windows(command, &uuid::Uuid::new_v4().simple().to_string())
            } else {
                format!("stty -echo; cd ~; {}\n", wrapped(command))
            };
            send(
                &mut w,
                next_id,
                "term_write",
                json!({"id": term, "data": typed}),
            )?;
            next_id += 1;
            continue;
        }
        if msg["stream"] != "t" {
            continue;
        }
        let ev = &msg["event"];
        match ev["kind"].as_str() {
            Some("data") => {
                let (shown, done) = output.feed(ev["data"].as_str().unwrap_or(""));
                if !shown.is_empty() {
                    out(&shown);
                }
                if let Some(code) = done {
                    let _ = send(&mut w, next_id, "term_kill", json!({"id": term}));
                    return Ok(code);
                }
            }
            Some("exit") => {
                return Err("The terminal there closed before the command ended.".into());
            }
            _ => {}
        }
    }
}

/// The command as typed: in a group, so its own `exit` or a `cd` stays inside it, followed by the end mark. The mark's
/// text is put together by the shell, so the command's own echo of a typed line never matches it.
fn wrapped(command: &str) -> String {
    let (a, b) = MARK.split_at(8);
    let (c, d) = START.split_at(8);
    format!(
        "printf '%s%s\\n' '{c}' '{d}'; ( {}\n); printf '\\n%s%s%d\\n' '{a}' '{b}' $?",
        typed_body(command.trim())
    )
}

/// Whether the machine's shells (`term_shells`) are Windows'.
fn is_windows(shells: &Value) -> bool {
    shells
        .as_array()
        .is_some_and(|a| a.iter().any(|s| s["id"] == "cmd"))
}

/// The same for a Windows machine, typed into its Command Prompt (which keeps no history file, and takes lines typed
/// ahead). The command goes as base64 lines into a temporary file there, so no quote or length matters; PowerShell
/// reads the file, removes it and runs it, and the Command Prompt then prints the end mark with its exit code. The
/// typed lines never hold a mark whole (a caret stands in the end mark, the start mark is inside the base64).
fn typed_windows(command: &str, id: &str) -> String {
    let script = format!(
        "$ProgressPreference = 'SilentlyContinue'\nWrite-Host '{START}'\n{}\nif (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }} else {{ exit 1 }} }}\nexit 0\n",
        command.trim()
    );
    let file = format!("jagnar-run-{id}.txt");
    let mut typed = String::from("@echo off\rcd /d \"%USERPROFILE%\"\r");
    for l in crate::relay::b64(script.as_bytes()).as_bytes().chunks(1000) {
        typed.push_str(&format!(
            ">>\"%TEMP%\\{file}\" echo {}\r",
            std::str::from_utf8(l).unwrap_or("")
        ));
    }
    let (a, b) = MARK.split_at(8);
    typed.push_str(&format!(
        "cmd /v:on /s /c \"powershell -NoLogo -NoProfile -ExecutionPolicy Bypass -Command \"$f = Join-Path $env:TEMP '{file}'; $t = (Get-Content $f) -join ''; Remove-Item $f; Invoke-Expression ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($t)))\" & echo.& echo {a}^{b}!errorlevel!\"\r"
    ));
    typed
}

/// Longer commands than this go as base64 lines: a terminal takes at most about 4 KB on one typed line and drops the
/// rest without a word (Linux), so a long command would run cut.
const LONG: usize = 1000;

/// The command as it is typed: as it is when short; when long, its base64 in short lines of a here-document, put
/// back together and run there, so no typed line is long.
fn typed_body(command: &str) -> String {
    if command.len() <= LONG {
        return command.to_string();
    }
    let b64 = crate::relay::b64(command.as_bytes());
    let lines: Vec<&str> = b64
        .as_bytes()
        .chunks(76)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect();
    format!(
        "eval \"$(base64 -d <<'__jagnar_b64__'\n{}\n__jagnar_b64__\n)\"",
        lines.join("\n")
    )
}

/// The terminal's output read as it comes: colour and cursor codes taken out, what came before the start mark (the
/// prompt, the typed line) and the end mark left out.
#[derive(Default)]
struct Output {
    pending: String,
    started: bool,
}

impl Output {
    /// More output: what to print, and the exit code once the end mark came.
    fn feed(&mut self, data: &str) -> (String, Option<i32>) {
        self.pending.push_str(&plain(data));
        if !self.started {
            let Some(at) = self.pending.find(START) else {
                return (String::new(), None);
            };
            let Some(nl) = self.pending[at..].find('\n') else {
                return (String::new(), None);
            };
            self.pending.drain(..at + nl + 1);
            self.started = true;
        }
        if let Some(at) = self.pending.find(MARK) {
            let after = &self.pending[at + MARK.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() && after[digits.len()..].contains('\n') {
                let shown = self.pending[..at].trim_end_matches('\n').to_string();
                let shown = if shown.is_empty() {
                    shown
                } else {
                    format!("{shown}\n")
                };
                self.pending.clear();
                return (shown, Some(digits.parse().unwrap_or(1)));
            }
            return (String::new(), None);
        }
        // Everything but a tail that could be the start of the mark goes out now.
        let keep = (1..=MARK.len().min(self.pending.len()))
            .rev()
            .find(|&n| {
                self.pending.is_char_boundary(self.pending.len() - n)
                    && MARK.starts_with(&self.pending[self.pending.len() - n..])
            })
            .unwrap_or(0);
        let cut = self.pending.len() - keep;
        let shown = self.pending[..cut].to_string();
        self.pending.drain(..cut);
        (shown, None)
    }
}

/// Terminal text without its escape codes (colours, cursor moves, titles) and carriage returns.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: up to a letter.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC (a title): up to BEL or ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' | '\u{7}' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_printed_as_it_comes_and_ends_at_the_mark() {
        let mut o = Output::default();
        // The prompt and the typed line (its marks in quotes, so not matched) are not printed.
        assert_eq!(
            o.feed("me@host:~$ printf '%s%s\\n' '__jagnar' '_start__'; ( make\r\n> )")
                .0,
            ""
        );
        assert_eq!(o.feed("\r\n__jagnar_st").0, "");
        assert_eq!(
            o.feed("art__\r\n\u{1b}[32mbuilding\u{1b}[0m\r\n").0,
            "building\n"
        );
        // A piece that could be the start of the mark waits for the rest.
        let (shown, done) = o.feed("done\n__jagnar_");
        assert_eq!((shown.as_str(), done), ("done\n", None));
        let (shown, done) = o.feed("done_3");
        assert_eq!((shown.as_str(), done), ("", None));
        let (shown, done) = o.feed("\r\nuser@host:~$ ");
        assert_eq!((shown.as_str(), done), ("", Some(3)));
    }

    #[test]
    fn the_typed_command_never_carries_the_mark_itself() {
        let typed = wrapped("make && echo ok");
        assert!(!typed.contains(MARK) && !typed.contains(START), "{typed}");
        assert!(typed.contains("; ( make && echo ok\n);"));
        assert_eq!(plain("\u{1b}]0;title\u{7}a\u{1b}[1;2Hb"), "ab");
    }

    #[test]
    fn a_windows_machine_gets_a_powershell_command_whole_and_no_mark_is_typed() {
        assert!(is_windows(&json!([{"id": "powershell"}, {"id": "cmd"}])));
        assert!(!is_windows(&json!([{"id": "zsh"}, {"id": "bash"}])));
        let long = format!("echo \"it's 100%\" {}", "; echo ok".repeat(1500));
        let typed = typed_windows(&long, "x1");
        assert!(!typed.contains(MARK) && !typed.contains(START));
        // Enter is a carriage return there, and no line is longer than a Command Prompt takes.
        assert!(!typed.contains('\n'));
        assert!(typed.split('\r').all(|l| l.len() < 1200));
        let b64: String = typed
            .split('\r')
            .filter_map(|l| l.strip_prefix(">>\"%TEMP%\\jagnar-run-x1.txt\" echo "))
            .collect();
        let script = String::from_utf8(crate::relay::unb64(&b64).unwrap()).unwrap();
        assert!(script.contains(&long) && script.contains(START));
    }

    #[test]
    fn a_long_command_is_typed_in_short_lines_and_comes_back_whole() {
        let long = format!("echo start; {} echo end 'it''s'", "true; ".repeat(2000));
        let typed = wrapped(&long);
        assert!(
            typed.lines().all(|l| l.len() < 200),
            "a long line was typed"
        );
        let b64: String = typed
            .lines()
            .skip_while(|l| !l.contains("<<'__jagnar_b64__'"))
            .skip(1)
            .take_while(|l| *l != "__jagnar_b64__")
            .collect();
        let back = String::from_utf8(crate::relay::unb64(&b64).unwrap()).unwrap();
        assert_eq!(back, long.trim());
        assert!(!typed.contains(MARK) && !typed.contains(START));
        // A short command is typed as it is.
        assert!(wrapped("make").contains("( make\n)"));
    }

    #[test]
    fn the_command_is_every_word_after_run_flags_and_all() {
        let a = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse(&a(&["zorin", "run", "ls", "--all", "~"])).unwrap(),
            ("zorin".into(), "ls --all ~".into(), 3600)
        );
        assert_eq!(
            parse(&a(&["--timeout", "90", "zorin", "run", "-"]))
                .unwrap()
                .2,
            90
        );
        assert!(parse(&a(&["zorin", "run"])).is_err());
        assert!(parse(&a(&["zorin", "ls"])).is_err());
    }

    #[test]
    fn a_machine_is_found_by_name_in_any_case_or_by_id() {
        let list = vec![
            json!({"id": "account-s-1", "name": "neel-X390", "machineId": "m1"}),
            json!({"id": "account-s-2", "name": "DESKTOP-R8G3PAK"}),
        ];
        assert_eq!(pick(&list, "NEEL-x390").unwrap()["id"], "account-s-1");
        assert_eq!(
            pick(&list, "account-s-2").unwrap()["name"],
            "DESKTOP-R8G3PAK"
        );
        assert_eq!(pick(&list, "m1").unwrap()["id"], "account-s-1");
        assert!(pick(&list, "zorin").is_none());
    }
}
