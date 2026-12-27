//! PLAN-SELF 2: the chats' tools for the user's linked machines (devices signed in to the same Jagnar account, and
//! paired servers). Owner 2026-12-27: a chat on Windows, asked to find the jagnar project on the Mac, said it could not
//! use the Mac. `machines_list` names them, `machine_files` lists, reads and finds files there (read-only, a look), and
//! `machine_run` runs one shell command there (asked: the user's Allow for that machine, see agent::MACHINE_RUN_TOOL).
//!
//! All three go through the master the chat belongs to, the same way `jagnar-master on <machine> run` does
//! (master_cli_on.rs: `reach` opens and connects the machine, `run_on` runs a command in a terminal there; PowerShell
//! on Windows). The files commands are fixed scripts; the path and the name are quoted as literals, never spliced into
//! the shell as they are. Names only: no addresses, emails or keys in what the tools answer.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// A text file read is cut after this many bytes (with a note).
pub const READ_CAP: usize = 200 * 1024;
/// At most this many entries of a folder, or names found.
const LIST_CAP: usize = 500;
const FIND_CAP: usize = 200;
/// How many matches a find reads before it orders them (folders first, the shallowest first) and keeps FIND_CAP.
/// Owner's Zorin 2026-12-27: "find the jagnar project" came back as 56 release archives and .claude folders, cut
/// before ~/jagnar-release was reached.
const FIND_SCAN: usize = 5000;
/// A command's output kept for the chat: its start and its end, this much of each.
const RUN_KEEP: usize = 30 * 1024;
/// The files commands' time limit.
const FILES_SECS: u64 = 120;
/// machine_run's time limit: default and most.
const RUN_SECS: u64 = 120;
const RUN_MAX_SECS: u64 = 600;

/// The three tools as the chats see them.
pub fn tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "machines_list",
            "description": "The user's linked machines: the computers signed in to the same Jagnar account and the paired servers, with kind (desktop, server, phone), system, online or offline, and which one this chat runs on. Use their names with machine_files and machine_run. Offline ones may still answer: try before saying one cannot be reached.",
            "inputSchema": {"type": "object", "properties": {}}
        }),
        json!({
            "name": "machine_files",
            "description": "Look at files on one of the user's linked machines, read-only: list a folder, read a text file (the first 200 KB, with a note when cut) or find files and folders by a piece of their name under a folder (up to 200, inside folders like node_modules and .git left out). Paths are that machine's own (~ is its home folder, the default). Use it to find a project or a file there, like \"find the jagnar project on the Mac\".",
            "inputSchema": {"type": "object", "properties": {
                "machine": {"type": "string", "description": "The machine's name, as machines_list gives it."},
                "action": {"type": "string", "enum": ["list", "read", "find"], "description": "list a folder, read a file, or find by name."},
                "path": {"type": "string", "description": "The folder (list, find) or file (read) on that machine; default its home folder."},
                "name": {"type": "string", "description": "find: a piece of the name to look for (any case); * and ? work as wildcards."}
            }, "required": ["machine", "action"]}
        }),
        json!({
            "name": "machine_run",
            "description": "Run one shell command on one of the user's linked machines and get its output and exit code. On a Windows machine the command is PowerShell, elsewhere that machine's own shell; it starts in the home folder. Jagnar asks the user Allow / Deny first (the user may allow that machine for the rest of this chat). Prefer machine_files for looking at files. Long output is cut in the middle.",
            "inputSchema": {"type": "object", "properties": {
                "machine": {"type": "string", "description": "The machine's name, as machines_list gives it."},
                "command": {"type": "string", "description": "The command, for that machine's shell."},
                "timeout_s": {"type": "integer", "description": "Seconds before it is stopped: default 120, at most 600."}
            }, "required": ["machine", "command"]}
        }),
    ]
}

/// `machines_list`'s text from the master's `machines_linked` answer.
pub fn list_text(v: &Value) -> String {
    let this = v["this"].as_str().unwrap_or("").trim();
    let mut out = format!(
        "This chat runs on: {}.\n",
        if this.is_empty() {
            "this computer"
        } else {
            this
        }
    );
    let machines = v["machines"].as_array().cloned().unwrap_or_default();
    let mut lines = Vec::new();
    for m in &machines {
        let raw = m["name"].as_str().unwrap_or("").trim();
        let name = crate::self_brief::clean_name(raw);
        let id = m["id"].as_str().unwrap_or("");
        // A name that had to be cleaned (an address as a name) cannot be used to reach it: its id is given instead.
        let shown = if name.is_empty() || name != raw {
            if id.is_empty() {
                continue;
            }
            let what = if name.is_empty() { "unnamed" } else { &name };
            format!("{what} (use machine id {id})")
        } else {
            name
        };
        let what: Vec<&str> = [m["system"].as_str(), m["kind"].as_str()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect();
        let state = m["state"].as_str().unwrap_or("unknown");
        let phone = if m["kind"] == "phone" {
            "; cannot run commands"
        } else {
            ""
        };
        lines.push(format!(
            "- {shown}: {}{state}{phone}",
            if what.is_empty() {
                String::new()
            } else {
                format!("{}, ", what.join(" "))
            }
        ));
    }
    if lines.is_empty() {
        out.push_str("No other linked machines (sign in to the same Jagnar account on another computer, or pair a server in Settings, Servers).");
    } else {
        out.push_str("Linked machines:\n");
        out.push_str(&lines.join("\n"));
    }
    out
}

/// A text as a POSIX shell literal: in single quotes, a quote inside as '\''.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A text as a PowerShell literal: in single quotes, a quote inside doubled (curly quotes count as quotes there).
fn ps_quote(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// The path as a shell expression: the home folder when empty or `~`, a path under it for `~/...`.
fn path_expr(windows: bool, path: &str) -> String {
    let p = path.trim();
    let rest = if p.is_empty() || p == "~" {
        Some("")
    } else {
        p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\"))
    };
    match (windows, rest) {
        (false, Some("")) => "\"$HOME\"".into(),
        (false, Some(r)) => format!("\"$HOME\"/{}", sh_quote(r)),
        // A path starting with "-" would be read by find as an expression ("-delete"): it goes in as "./-...".
        (false, None) if p.starts_with('-') => sh_quote(&format!("./{p}")),
        (false, None) => sh_quote(p),
        (true, Some("")) => "$HOME".into(),
        (true, Some(r)) => format!("(Join-Path $HOME {})", ps_quote(r)),
        (true, None) => ps_quote(p),
    }
}

/// What a read answers before the file's text: its size in bytes, on a line of its own.
const SIZE_MARK: &str = "__jagnar_size__";

/// The fixed read-only command for a files action on a machine (`windows`: PowerShell). The path and name go in as
/// quoted literals.
pub fn files_command(
    windows: bool,
    action: &str,
    path: &str,
    name: &str,
) -> Result<String, String> {
    let at = path_expr(windows, path);
    let name = name.trim();
    let pattern = if name.contains(['*', '?']) {
        name.to_string()
    } else {
        format!("*{name}*")
    };
    let (a, b) = SIZE_MARK.split_at(8);
    Ok(match (action, windows) {
        ("list", false) => format!("ls -lAp -- {at} 2>&1 | head -n {}", LIST_CAP + 1),
        ("list", true) => format!(
            "Get-ChildItem -Force -LiteralPath {at} -ErrorAction Stop | Select-Object -First {LIST_CAP} | ForEach-Object {{ '{{0}}  {{1:yyyy-MM-dd HH:mm}}  {{2,12}}  {{3}}' -f $_.Mode, $_.LastWriteTime, $(if ($_.PSIsContainer) {{ '' }} else {{ $_.Length }}), $(if ($_.PSIsContainer) {{ $_.Name + '\\' }} else {{ $_.Name }}) }}"
        ),
        ("read", false) => format!(
            "f={at}; if [ ! -f \"$f\" ]; then echo \"Not a file: $f\"; exit 2; fi; printf '%s%s %s\\n' '{a}' '{b}' \"$(wc -c < \"$f\" | tr -d ' ')\"; head -c {READ_CAP} -- \"$f\""
        ),
        ("read", true) => format!(
            "$f = {at}; if (-not (Test-Path -LiteralPath $f -PathType Leaf)) {{ Write-Output \"Not a file: $f\"; exit 2 }}; $n = (Get-Item -LiteralPath $f).Length; Write-Output ('{a}' + '{b} ' + $n); $b = New-Object byte[] ([Math]::Min($n, {READ_CAP})); $s = [IO.File]::OpenRead($f); $r = 0; while ($r -lt $b.Length) {{ $k = $s.Read($b, $r, $b.Length - $r); if ($k -le 0) {{ break }}; $r += $k }}; $s.Close(); Write-Output ([Text.Encoding]::UTF8.GetString($b, 0, $r))"
        ),
        ("find", _) if name.is_empty() => {
            return Err("find needs a name (a piece of it) to look for.".into());
        }
        // Folders end in "/" and come first, then what is outside hidden and app-data folders (.claude, .config,
        // Library, AppData), the shallowest first: a project folder is found before its files and tool caches.
        ("find", false) => format!(
            "find {at} \\( -name node_modules -o -name .git -o -name target -o -name .cache -o -name .Trash \\) -prune -o -iname {q} -type d -exec sh -c 'for p do printf \"%s/\\n\" \"$p\"; done' _ {{}} + -o -iname {q} -print 2>/dev/null | head -n {FIND_SCAN} | awk '{{ n = gsub(\"/\", \"/\"); printf \"%d %d %05d %s\\n\", ($0 ~ /\\/$/) ? 0 : 1, ($0 ~ /\\/\\.|\\/Library\\//) ? 1 : 0, n, $0 }}' | LC_ALL=C sort | cut -d' ' -f4- | head -n {}",
            FIND_CAP + 1,
            q = sh_quote(&pattern),
        ),
        ("find", true) => format!(
            "Get-ChildItem -LiteralPath {at} -Recurse -Force -ErrorAction SilentlyContinue -Filter {} | Where-Object {{ $_.FullName -notmatch '\\\\(node_modules|\\.git|target)\\\\' }} | Select-Object -First {FIND_SCAN} | Sort-Object @{{Expression = {{ -not $_.PSIsContainer }}}}, @{{Expression = {{ $_.FullName -match '\\\\\\.|\\\\AppData\\\\' }}}}, @{{Expression = {{ ($_.FullName -split '\\\\').Count }}}} | Select-Object -First {} | ForEach-Object {{ if ($_.PSIsContainer) {{ $_.FullName + '\\' }} else {{ $_.FullName }} }}",
            ps_quote(&pattern),
            FIND_CAP + 1
        ),
        _ => return Err("action is list, read or find.".into()),
    })
}

/// A read's answer as the chat gets it: the text, with a note when it was cut or does not look like text.
pub fn read_answer(output: &str) -> String {
    let Some(at) = output.find(SIZE_MARK) else {
        return output.trim_end().to_string();
    };
    let rest = &output[at + SIZE_MARK.len()..];
    let (first, text) = rest.split_once('\n').unwrap_or((rest, ""));
    let size: usize = first.trim().parse().unwrap_or(0);
    if text.contains('\0') {
        return format!("That file ({size} bytes) does not look like text; it was not shown.");
    }
    if size > READ_CAP {
        format!(
            "{text}\n[Cut: the first {} KB of {size} bytes shown.]",
            READ_CAP / 1024
        )
    } else {
        text.to_string()
    }
}

/// Output lines past `cap` are left out with a note (a list or a find answers one more line than it shows).
fn capped_lines(output: &str, cap: usize, what: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    if lines.len() > cap {
        format!(
            "{}\n[Only the first {cap} {what} shown.]",
            lines[..cap].join("\n")
        )
    } else if lines.is_empty() {
        format!("No {what}.")
    } else {
        lines.join("\n")
    }
}

/// A command's output as it comes: its start and its end kept, the middle left out when long.
#[derive(Default)]
pub struct Kept {
    head: String,
    tail: String,
    cut: usize,
}

impl Kept {
    pub fn push(&mut self, s: &str) {
        if self.head.len() < RUN_KEEP {
            let room = RUN_KEEP - self.head.len();
            let mut take = s.len().min(room);
            while !s.is_char_boundary(take) {
                take -= 1;
            }
            self.head.push_str(&s[..take]);
            self.tail.push_str(&s[take..]);
        } else {
            self.tail.push_str(s);
        }
        if self.tail.len() > 2 * RUN_KEEP {
            let mut from = self.tail.len() - RUN_KEEP;
            while !self.tail.is_char_boundary(from) {
                from += 1;
            }
            self.cut += from;
            self.tail.drain(..from);
        }
    }

    pub fn text(&self) -> String {
        let mut tail = self.tail.as_str();
        let mut cut = self.cut;
        if tail.len() > RUN_KEEP {
            let mut from = tail.len() - RUN_KEEP;
            while !tail.is_char_boundary(from) {
                from += 1;
            }
            cut += from;
            tail = &tail[from..];
        }
        if cut == 0 {
            format!("{}{tail}", self.head)
        } else {
            format!(
                "{}\n[... {cut} bytes of output left out ...]\n{tail}",
                self.head
            )
        }
    }
}

/// The machine named in a tool's arguments.
fn machine_arg(args: &Value) -> Result<String, String> {
    let m = args["machine"].as_str().unwrap_or("").trim();
    if m.is_empty() {
        return Err("Name the machine (machines_list gives the names).".into());
    }
    Ok(m.to_string())
}

/// Runs `command` (made for the machine's system) on the machine through `dir`'s master; its output and exit code.
fn run_there(
    dir: &Path,
    machine: &str,
    command: &dyn Fn(bool) -> String,
    secs: u64,
) -> Result<(Kept, i32), String> {
    let server = crate::master::machine_reach(dir, machine)?;
    let mut kept = Kept::default();
    let code =
        crate::master::machine_run_on(dir, &server, command, Duration::from_secs(secs), &mut |s| {
            kept.push(s)
        });
    match code {
        Ok(code) => Ok((kept, code)),
        Err(e) => {
            let got = kept.text();
            Err(if got.trim().is_empty() {
                e
            } else {
                format!("{e}\nWhat it printed before:\n{got}")
            })
        }
    }
}

/// `machines_list`.
pub fn machines_list(dir: &Path) -> Result<String, String> {
    Ok(list_text(&crate::master::service_call(
        dir,
        "machines_linked",
        json!({}),
    )?))
}

/// `machine_files`.
pub fn machine_files(dir: &Path, args: &Value) -> Result<String, String> {
    let machine = machine_arg(args)?;
    let action = args["action"].as_str().unwrap_or("").trim().to_string();
    let path = args["path"].as_str().unwrap_or("").to_string();
    let name = args["name"].as_str().unwrap_or("").to_string();
    // Checked here first, so a wrong action or a missing name never opens the machine.
    files_command(false, &action, &path, &name)?;
    let (kept, code) = run_there(
        dir,
        &machine,
        &|windows| files_command(windows, &action, &path, &name).unwrap_or_default(),
        FILES_SECS,
    )?;
    let out = kept.text();
    if code != 0 && action != "find" {
        return Err(format!(
            "{} (exit code {code}).",
            out.trim().lines().take(5).collect::<Vec<_>>().join("\n")
        ));
    }
    Ok(match action.as_str() {
        "read" => read_answer(&out),
        "list" => capped_lines(&out, LIST_CAP, "entries"),
        _ => capped_lines(&out, FIND_CAP, "names found"),
    })
}

/// The time limit machine_run was given: default 120 s, at most 600 s.
pub fn run_secs(args: &Value) -> u64 {
    args["timeout_s"]
        .as_u64()
        .unwrap_or(RUN_SECS)
        .clamp(1, RUN_MAX_SECS)
}

/// `machine_run`, once the user's Allow came with it (mcp.rs checks that first).
pub fn machine_run(dir: &Path, args: &Value) -> Result<String, String> {
    let machine = machine_arg(args)?;
    let command = args["command"].as_str().unwrap_or("").trim().to_string();
    if command.is_empty() {
        return Err("Give the command to run.".into());
    }
    let (kept, code) = run_there(dir, &machine, &|_| command.clone(), run_secs(args))?;
    let out = kept.text();
    Ok(format!(
        "{}\n[Exit code {code}]",
        if out.trim().is_empty() {
            "(no output)"
        } else {
            out.trim_end()
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_names_machines_with_kind_state_and_this_one_and_no_address() {
        // Owner 2026-12-27: a chat on Windows did not know the Mac was linked through the account.
        let v = json!({"this": "Windows-PC", "machines": [
            {"name": "Mac-mini", "kind": "desktop", "system": "macOS", "state": "online", "id": "d1"},
            {"name": "neel-X390", "kind": "desktop", "system": "Linux", "state": "offline", "id": "d2"},
            {"name": "Pixel 8", "kind": "phone", "system": "Android", "state": "unknown", "id": "d3"},
            {"name": "neel@192.168.0.230", "kind": "server", "system": "", "state": "online", "id": "s-7"},
        ]});
        let text = list_text(&v);
        assert!(text.contains("This chat runs on: Windows-PC."), "{text}");
        assert!(text.contains("- Mac-mini: macOS desktop, online"), "{text}");
        assert!(
            text.contains("- neel-X390: Linux desktop, offline"),
            "{text}"
        );
        assert!(
            text.contains("- Pixel 8: Android phone, unknown; cannot run commands"),
            "{text}"
        );
        // A server named by its address: shown by id, the address never.
        assert!(
            text.contains("unnamed (use machine id s-7): server, online"),
            "{text}"
        );
        assert!(!text.contains("192.168") && !text.contains('@'), "{text}");
        // Ids only where the name cannot be used.
        assert!(!text.contains("d1"), "{text}");
        let none = list_text(&json!({"this": "", "machines": []}));
        assert!(none.contains("this computer") && none.contains("No other linked machines"));
    }

    #[test]
    /// A path that looks like an option ("-delete") must never become one: find would delete under the home folder.
    fn a_path_starting_with_a_dash_stays_a_path() {
        let c = files_command(false, "find", "-delete", "x").unwrap();
        assert!(c.starts_with("find './-delete' "), "{c}");
        let c = files_command(false, "list", "-rf", "").unwrap();
        assert!(c.contains("-- './-rf'"), "{c}");
    }

    #[test]
    fn windows_machines_get_powershell_and_paths_go_in_quoted() {
        // Owner 2026-12-27: "find the jagnar project on the Mac" from Windows; the right shell for each machine.
        let posix = files_command(false, "find", "~/Documents", "jagnar").unwrap();
        assert!(posix.starts_with("find \"$HOME\"/'Documents' "), "{posix}");
        assert!(posix.contains("-iname '*jagnar*'"), "{posix}");
        let ps = files_command(true, "find", "~/Documents", "jagnar").unwrap();
        assert!(
            ps.starts_with("Get-ChildItem -LiteralPath (Join-Path $HOME 'Documents')"),
            "{ps}"
        );
        assert!(ps.contains("-Filter '*jagnar*'"), "{ps}");
        // A quote, a $ or a ; in a path or name stays a literal: it never ends the quoting.
        let bad = "x'; rm -rf ~; echo '$(id)";
        let posix = files_command(false, "read", bad, "").unwrap();
        assert!(
            posix.starts_with("f='x'\\''; rm -rf ~; echo '\\''$(id)'; "),
            "{posix}"
        );
        let ps = files_command(true, "list", "C:\\it's $env:X; del", "").unwrap();
        assert!(ps.contains("-LiteralPath 'C:\\it''s $env:X; del'"), "{ps}");
        assert!(ps_quote("a\u{2019}b").contains("\u{2019}\u{2019}"));
        // The home folder is the default.
        assert!(
            files_command(false, "list", "", "")
                .unwrap()
                .contains("-- \"$HOME\"")
        );
        assert!(
            files_command(true, "list", "~", "")
                .unwrap()
                .contains("-LiteralPath $HOME ")
        );
        assert!(files_command(false, "find", "~", " ").is_err());
        assert!(files_command(false, "delete", "~", "").is_err());
    }

    /// Owner's Zorin 2026-12-27: many matching files near the top hid the project folder. Folders come first, the
    /// shallowest first, marked with "/".
    #[cfg(unix)]
    #[test]
    fn a_find_lists_folders_first_the_shallowest_first() {
        // A plain name: tempdir()'s own ".tmp..." would make every path look hidden.
        let tmp = tempfile::Builder::new()
            .prefix("findtest")
            .tempdir()
            .unwrap();
        let root = tmp.path();
        for i in 0..5 {
            std::fs::write(root.join(format!("Jagnar_0.1.{i}.tar.gz")), "x").unwrap();
        }
        std::fs::create_dir_all(root.join("a/b/jagnar-deep")).unwrap();
        std::fs::create_dir_all(root.join(".claude/jagnar-notes")).unwrap();
        std::fs::create_dir_all(root.join("Library/jagnar-cache")).unwrap();
        std::fs::create_dir_all(root.join("jagnar-release/node_modules/jagnar-x")).unwrap();
        std::fs::write(root.join("jagnar-release/jagnar.txt"), "x").unwrap();
        let cmd = files_command(false, "find", &root.to_string_lossy(), "JAGNAR").unwrap();
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .output()
            .unwrap();
        let lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| {
                l.strip_prefix(&*root.to_string_lossy())
                    .unwrap_or(l)
                    .to_string()
            })
            .collect();
        assert_eq!(lines[0], "/jagnar-release/", "{lines:?}");
        assert_eq!(lines[1], "/a/b/jagnar-deep/", "{lines:?}");
        // Hidden and app-data folders after the plain ones, even when shallower.
        assert_eq!(lines[2], "/.claude/jagnar-notes/", "{lines:?}");
        assert_eq!(lines[3], "/Library/jagnar-cache/", "{lines:?}");
        assert!(lines[4].starts_with("/Jagnar_0.1."), "{lines:?}");
        assert_eq!(lines.len(), 10, "{lines:?}");
        assert!(
            !lines.iter().any(|l| l.contains("node_modules")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_read_is_cut_at_200_kb_with_a_note_and_binary_is_not_shown() {
        let big = format!("__jagnar_size__ 900000\n{}", "a".repeat(READ_CAP));
        let text = read_answer(&big);
        assert!(
            text.ends_with("[Cut: the first 200 KB of 900000 bytes shown.]"),
            "{}",
            &text[text.len() - 80..]
        );
        assert_eq!(read_answer("__jagnar_size__ 3\nabc"), "abc");
        assert!(read_answer("__jagnar_size__ 3\na\0c").contains("does not look like text"));
        // The command reads no more than the cap, and never types the size mark whole.
        let cmd = files_command(false, "read", "~/a.txt", "").unwrap();
        assert!(
            cmd.contains(&format!("head -c {READ_CAP} ")) && !cmd.contains(SIZE_MARK),
            "{cmd}"
        );
        let cmd = files_command(true, "read", "~/a.txt", "").unwrap();
        assert!(cmd.contains(&format!("[Math]::Min($n, {READ_CAP})")) && !cmd.contains(SIZE_MARK));
    }

    #[test]
    fn long_output_keeps_its_start_and_end_and_lists_are_capped() {
        let mut k = Kept::default();
        for i in 0..20_000 {
            k.push(&format!("line {i}\n"));
        }
        let text = k.text();
        assert!(text.starts_with("line 0\n") && text.ends_with("line 19999\n"));
        assert!(text.contains("bytes of output left out"));
        assert!(text.len() < 3 * RUN_KEEP);
        let mut small = Kept::default();
        small.push("ok\n");
        assert_eq!(small.text(), "ok\n");
        let many: String = (0..300).map(|i| format!("/home/a/{i}\n")).collect();
        let found = capped_lines(&many, FIND_CAP, "names found");
        assert!(found.ends_with("[Only the first 200 names found shown.]"));
        assert_eq!(capped_lines("", FIND_CAP, "names found"), "No names found.");
        assert_eq!(run_secs(&json!({})), 120);
        assert_eq!(run_secs(&json!({"timeout_s": 5000})), 600);
    }
}
