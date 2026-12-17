//! PLAN-SLIM step 8: index-first reading. In a plan run's step session, a big read of a project source file (Read with
//! no range or a big one, `cat FILE`, `head -n N FILE`, a big `sed -n 'A,Bp' FILE`, also inside a longer command) is
//! answered with the outline of what it covers from Jagnar's project index (definitions with their line ranges) and the
//! agent is told to read just the lines it needs. Small reads, other files (no outline: markdown, JSON, logs) and piped
//! reads pass through; the same read made again passes, so any read is always one more call away.
//!
//! Why ranged reads too (dirova 2026-12-17): the step agent read `invoices.php` lines 600-1090 (35.8k characters) and
//! `orders.php` 600-1000 (27.7k) with Read's offset and limit; each stays in the session and is sent again on every
//! later call, so one 8-minute session re-read 5.2M tokens.
//!
//! The tool names (Read, Bash) and the way the answer reaches the agent (a PreToolUse hook's refusal reason, agent.rs
//! `by_hook`) are Claude Code's; the reading of the call and the outline are agent-neutral.

use std::path::Path;

/// A read of more characters than this (about 3k tokens) is answered with the outline first.
pub const WHOLE_READ_LIMIT: usize = 12_000;

/// At most this many outline lines; the rest is counted and left to the outline tool.
pub const OUTLINE_MAX: usize = 200;

/// The file a tool call reads whole or by a line range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The path as the call gave it.
    pub path: String,
    /// The folder a `cd` before the command went to, when the path is relative to it.
    pub cwd: Option<String>,
    /// The line range of a `sed -n 'A,Bp'` read (1-based, inclusive); None: the whole file.
    pub lines: Option<(usize, usize)>,
}

/// The first file a call reads (see `targets`), None when it reads none.
pub fn target(tool: &str, input: &serde_json::Value) -> Option<Target> {
    targets(tool, input).into_iter().next()
}

/// The files a call reads, whole or by a line range: Read (its offset and limit as a range), or in a Bash command each
/// `cat`, `head -n N` and `sed -n 'A,Bp'` of a file, with the folder the `cd`s before it went to. Piped, redirected or
/// generated parts are left out (their output is cut or unknown).
pub fn targets(tool: &str, input: &serde_json::Value) -> Vec<Target> {
    match tool {
        "Read" => {
            let path = input["file_path"].as_str().unwrap_or("").trim();
            if path.is_empty() {
                return Vec::new();
            }
            let num = |k: &str| input[k].as_u64().map(|n| n as usize);
            let lines = match (num("offset"), num("limit")) {
                (None, None) => None,
                (o, l) => {
                    let a = o.unwrap_or(1).max(1);
                    Some((a, l.map_or(usize::MAX, |l| a + l.max(1) - 1)))
                }
            };
            vec![Target {
                path: path.to_string(),
                cwd: None,
                lines,
            }]
        }
        "Bash" => input["command"]
            .as_str()
            .map(bash_targets)
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn words(seg: &str) -> Vec<String> {
    seg.split_whitespace()
        .map(|w| w.trim_matches(['"', '\'']).to_string())
        .collect()
}

/// Each read of a file in a Bash command: segments split at new lines, `&&`, `||` and `;` (a here-document's text is
/// left out); a plain `cd DIR` moves the folder (any other `cd` ends the reading, as the folder is then unknown); a
/// segment that pipes, redirects or builds its words (`| > < $ ( ) * ?` or a backtick) is skipped.
fn bash_targets(cmd: &str) -> Vec<Target> {
    let cmd = cmd.find("<<").map_or(cmd, |i| &cmd[..i]);
    let mut out = Vec::new();
    let mut cwd: Option<String> = None;
    for seg in cmd
        .split('\n')
        .flat_map(|l| l.split("&&"))
        .flat_map(|s| s.split("||"))
        .flat_map(|s| s.split(';'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let odd = seg.contains(['|', '>', '<', '`', '$', '(', ')', '*', '?']);
        let w = words(seg);
        if w.first().is_some_and(|c| c == "cd") {
            match w.as_slice() {
                [_, dir] if !odd => {
                    cwd = Some(match cwd {
                        Some(c) if !dir.starts_with('/') && !dir.starts_with('~') => {
                            format!("{c}/{dir}")
                        }
                        _ => dir.clone(),
                    })
                }
                _ => break,
            }
            continue;
        }
        if odd {
            continue;
        }
        let mut add = |path: &String, lines: Option<(usize, usize)>| {
            if !path.starts_with('-') {
                out.push(Target {
                    path: path.clone(),
                    cwd: cwd.clone(),
                    lines,
                });
            }
        };
        match w.first().map(String::as_str) {
            Some("cat") => {
                for f in w[1..].iter().filter(|a| *a != "-n") {
                    add(f, None);
                }
            }
            Some("head") => {
                let (n, file) = match &w[1..] {
                    [n, f] => (n.strip_prefix('-').and_then(|n| n.parse::<usize>().ok()), f),
                    [flag, n, f] if flag == "-n" => (n.parse::<usize>().ok(), f),
                    [f] => (Some(10), f),
                    _ => continue,
                };
                if let Some(n) = n.filter(|n| *n > 0) {
                    add(file, Some((1, n)));
                }
            }
            Some("sed") if w.len() == 4 && w[1] == "-n" => {
                let Some((a, b)) = w[2].strip_suffix('p').and_then(|r| r.split_once(',')) else {
                    continue;
                };
                if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>())
                    && a > 0
                    && b >= a
                {
                    add(&w[3], Some((a, b)));
                }
            }
            _ => {}
        }
    }
    out
}

/// The answer to a read of `abs` (shown as `rel`) when it is big and the index has an outline of it, None to let the
/// read go on.
pub fn answer(abs: &Path, rel: &str, lines: Option<(usize, usize)>) -> Option<String> {
    let lang = crate::index::language_of(rel)?;
    let meta = std::fs::metadata(abs).ok()?;
    // A small file is small by any range of it.
    if !meta.is_file() || (meta.len() as usize) <= WHOLE_READ_LIMIT {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(abs).ok()?).to_string();
    let total = text.lines().count();
    // Read's offset alone reads to the end: the range ends at the file's last line.
    let lines = match lines {
        Some((a, _)) if a > total => return None,
        l => l.map(|(a, b)| (a, b.min(total))),
    };
    let asked = match lines {
        Some((a, b)) => text
            .lines()
            .skip(a - 1)
            .take(b - a + 1)
            .map(|l| l.chars().count() + 1)
            .sum(),
        None => text.chars().count(),
    };
    if asked <= WHOLE_READ_LIMIT {
        return None;
    }
    let symbols = crate::index::extract(lang, &text);
    let ends: Vec<usize> = (0..symbols.len())
        .map(|i| {
            let member = symbols[i].container.is_some();
            symbols[i + 1..]
                .iter()
                .find(|s| member || s.container.is_none())
                .map_or(total, |s| s.line.saturating_sub(1).max(symbols[i].line))
        })
        .collect();
    let shown: Vec<String> = symbols
        .iter()
        .zip(&ends)
        .filter(|(s, end)| lines.is_none_or(|(a, b)| s.line <= b && **end >= a))
        .map(|(s, end)| {
            let indent = if s.container.is_some() { "  " } else { "" };
            format!("{indent}{}-{end}  {} {}", s.line, s.kind, s.name)
        })
        .collect();
    if shown.is_empty() {
        return None;
    }
    let what = match lines {
        Some((a, b)) => format!("Lines {a}-{b} of {rel} are {asked} characters"),
        None => format!("{rel} is {asked} characters ({total} lines)"),
    };
    let more = shown.len().saturating_sub(OUTLINE_MAX);
    let mut out = format!(
        "{what}, so this read was answered with the file's outline from Jagnar's project index instead. All a \
         session reads is sent again on each of its later calls, so read just the lines you need, about \
         {WHOLE_READ_LIMIT} characters at a time: Read with offset and limit (or read_lines, if you have Jagnar's \
         index tools). If you really need all of it, make the same read again and it goes through.\n\nOutline \
         (lines, kind, name):\n"
    );
    out.push_str(&shown[..shown.len() - more].join("\n"));
    if more > 0 {
        out.push_str(&format!(
            "\n... {more} more definitions (the outline tool lists them all)"
        ));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_are_found_whole_or_by_range_also_inside_longer_commands() {
        let one = |tool: &str, input| target(tool, &input);
        let all = |c: &str| targets("Bash", &json!({ "command": c }));
        let t = one("Read", json!({"file_path": "inc/a.php"})).unwrap();
        assert_eq!((t.path.as_str(), t.lines), ("inc/a.php", None));
        // dirova 2026-12-17: Read with offset 600 and limit 491 read 35.8k characters; a range is a read too.
        let r = |input| one("Read", input).unwrap().lines;
        assert_eq!(
            r(json!({"file_path": "a.php", "offset": 600, "limit": 491})),
            Some((600, 1090))
        );
        assert_eq!(r(json!({"file_path": "a.php", "limit": 50})), Some((1, 50)));
        assert_eq!(
            r(json!({"file_path": "a.php", "offset": 70})),
            Some((70, usize::MAX))
        );
        let t = one(
            "Bash",
            json!({"command": "cd /p && cd inc && cat -n a.php"}),
        )
        .unwrap();
        assert_eq!(
            (t.path.as_str(), t.cwd.as_deref()),
            ("a.php", Some("/p/inc"))
        );
        let t = one("Bash", json!({"command": "sed -n '100,900p' inc/a.php"})).unwrap();
        assert_eq!(t.lines, Some((100, 900)));
        // The agent's own shapes from that run: reads beside greps, several files, head.
        let ts = all(
            "cd /e/www/dirova/core; sed -n 95,140p tests/t.php; grep -n \"finally\" tests/t.php",
        );
        assert_eq!(ts.len(), 1);
        assert_eq!(
            (ts[0].path.as_str(), ts[0].cwd.as_deref(), ts[0].lines),
            ("tests/t.php", Some("/e/www/dirova/core"), Some((95, 140)))
        );
        let ts = all(
            "cd core; cat inc/delivery.php; cat plugin.php | head -80; head -n 300 inc/b.php; head -40 c.php",
        );
        let got: Vec<(&str, Option<(usize, usize)>)> =
            ts.iter().map(|t| (t.path.as_str(), t.lines)).collect();
        assert_eq!(
            got,
            vec![
                ("inc/delivery.php", None),
                ("inc/b.php", Some((1, 300))),
                ("c.php", Some((1, 40)))
            ]
        );
        assert_eq!(all("cat a.php b.php").len(), 2);
        assert_eq!(all("echo x; cat a.php").len(), 1);
        for c in [
            "cat a.php | head -50",
            "grep -n x a.php",
            "sed -i 's/a/b/' a.php",
            "cat $(ls)",
            "cat > a.php <<'EOF'\ncat b.php\nEOF",
            "cd $(git rev-parse --show-toplevel) && cat a.php",
        ] {
            assert!(all(c).is_empty(), "{c}");
        }
    }

    fn big_php() -> String {
        let mut s = String::from("<?php\n");
        for i in 0..40 {
            s.push_str(&format!("function f{i}($x) {{\n"));
            for _ in 0..12 {
                s.push_str("    $x = $x + 1; // a line of ordinary code to make the file long\n");
            }
            s.push_str("}\n");
        }
        s
    }

    #[test]
    fn a_big_file_gets_its_outline_with_line_ranges_and_a_small_one_passes() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.php");
        std::fs::write(&big, big_php()).unwrap();
        let a = answer(&big, "big.php", None).unwrap();
        assert!(a.contains("2-15  function f0"), "{a}");
        assert!(a.contains("function f39"), "{a}");
        assert!(a.contains("offset and limit"), "{a}");
        // A sed range: only the definitions it covers.
        let r = answer(&big, "big.php", Some((1, 400))).unwrap();
        assert!(
            r.contains("Lines 1-400") && r.contains("f0") && !r.contains("f39"),
            "{r}"
        );
        assert!(answer(&big, "big.php", Some((1, 40))).is_none());
        // Read's offset alone reads to the end: the range ends at the last line; past the end there is nothing to read.
        let to_end = answer(&big, "big.php", Some((100, usize::MAX))).unwrap();
        assert!(
            to_end.contains("Lines 100-")
                && to_end.contains("f39")
                && !to_end.contains("function f0\n"),
            "{to_end}"
        );
        assert!(answer(&big, "big.php", Some((100_000, usize::MAX))).is_none());
        let small = dir.path().join("small.php");
        std::fs::write(&small, "<?php\nfunction a() {}\n").unwrap();
        assert!(answer(&small, "small.php", None).is_none());
        // No outline for this kind of file: it passes.
        let log = dir.path().join("big.log");
        std::fs::write(&log, big_php()).unwrap();
        assert!(answer(&log, "big.log", None).is_none());
    }
}
