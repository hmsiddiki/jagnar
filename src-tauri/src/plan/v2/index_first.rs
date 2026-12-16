//! PLAN-SLIM step 8: index-first reading. In a plan run's step session, a whole read of a big project source file
//! (Read with no range, `cat FILE`, or a big `sed -n 'A,Bp' FILE`) is answered with the file's outline from Jagnar's
//! project index (definitions with their line ranges) and the agent is told to read just the lines it needs. Small
//! files, other files (no outline: markdown, JSON, logs) and ranged Reads pass through; a second whole read of the
//! same file in the session passes, so the whole file is always one more read away.
//!
//! The tool names (Read, Bash) and the way the answer reaches the agent (a PreToolUse hook's refusal reason, agent.rs
//! `by_hook`) are Claude Code's; the reading of the call and the outline are agent-neutral.

use std::path::Path;

/// A read of more characters than this is answered with the outline first.
pub const WHOLE_READ_LIMIT: usize = 20_000;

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

/// The file a call reads whole (or a `sed` range of), None for anything else (ranged Reads, pipes, other commands).
pub fn target(tool: &str, input: &serde_json::Value) -> Option<Target> {
    match tool {
        "Read" => {
            if !input["offset"].is_null() || !input["limit"].is_null() {
                return None;
            }
            let path = input["file_path"].as_str()?.trim();
            (!path.is_empty()).then(|| Target {
                path: path.to_string(),
                cwd: None,
                lines: None,
            })
        }
        "Bash" => bash_target(input["command"].as_str()?),
        _ => None,
    }
}

fn words(seg: &str) -> Vec<String> {
    seg.split_whitespace()
        .map(|w| w.trim_matches(['"', '\'']).to_string())
        .collect()
}

/// `cat [-n] FILE` or `sed -n 'A,Bp' FILE`, after any number of `cd DIR &&` (or `;`); nothing piped or redirected.
fn bash_target(cmd: &str) -> Option<Target> {
    if cmd.contains(['|', '>', '<', '`', '$', '(', ')', '*', '?', '\n']) {
        return None;
    }
    let segs: Vec<&str> = cmd
        .split("&&")
        .flat_map(|s| s.split(';'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let (last, before) = segs.split_last()?;
    let mut cwd: Option<String> = None;
    for seg in before {
        let w = words(seg);
        match w.as_slice() {
            [cd, dir] if cd == "cd" => {
                cwd = Some(match cwd {
                    Some(c) if !dir.starts_with('/') && !dir.starts_with('~') => {
                        format!("{c}/{dir}")
                    }
                    _ => dir.clone(),
                })
            }
            _ => return None,
        }
    }
    let w = words(last);
    let (path, lines) = match w.first().map(String::as_str) {
        Some("cat") => {
            let files: Vec<&String> = w[1..].iter().filter(|a| *a != "-n").collect();
            if files.len() != 1 || files[0].starts_with('-') {
                return None;
            }
            (files[0].clone(), None)
        }
        Some("sed") if w.len() == 4 && w[1] == "-n" => {
            let (a, b) = w[2].strip_suffix('p')?.split_once(',')?;
            let (a, b) = (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?);
            if a == 0 || b < a {
                return None;
            }
            (w[3].clone(), Some((a, b)))
        }
        _ => return None,
    };
    Some(Target { path, cwd, lines })
}

/// The answer to a read of `abs` (shown as `rel`) when it is big and the index has an outline of it, None to let the
/// read go on.
pub fn answer(abs: &Path, rel: &str, lines: Option<(usize, usize)>) -> Option<String> {
    let lang = crate::index::language_of(rel)?;
    let meta = std::fs::metadata(abs).ok()?;
    if !meta.is_file() || (lines.is_none() && (meta.len() as usize) <= WHOLE_READ_LIMIT) {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(abs).ok()?).to_string();
    let total = text.lines().count();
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
        "{what}, so this read was answered with the file's outline from Jagnar's project index instead. Read just \
         the lines you need: Read with offset and limit (or read_lines, if you have Jagnar's index tools). If you \
         really need all of it, make the same read again and it goes through.\n\nOutline (lines, kind, name):\n"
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
    fn whole_reads_are_found_and_ranged_ones_pass() {
        let whole = |tool: &str, input| target(tool, &input);
        assert_eq!(
            whole("Read", json!({"file_path": "inc/a.php"}))
                .unwrap()
                .path,
            "inc/a.php"
        );
        assert!(
            whole(
                "Read",
                json!({"file_path": "inc/a.php", "offset": 10, "limit": 50})
            )
            .is_none()
        );
        assert!(whole("Read", json!({"file_path": "inc/a.php", "limit": 50})).is_none());
        let t = whole(
            "Bash",
            json!({"command": "cd /p && cd inc && cat -n a.php"}),
        )
        .unwrap();
        assert_eq!(
            (t.path.as_str(), t.cwd.as_deref()),
            ("a.php", Some("/p/inc"))
        );
        let t = whole("Bash", json!({"command": "sed -n '100,900p' inc/a.php"})).unwrap();
        assert_eq!(t.lines, Some((100, 900)));
        for c in [
            "cat a.php | head -50",
            "cat a.php b.php",
            "grep -n x a.php",
            "sed -i 's/a/b/' a.php",
            "echo x; cat a.php",
            "cat $(ls)",
        ] {
            assert!(whole("Bash", json!({"command": c})).is_none(), "{c}");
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
        let small = dir.path().join("small.php");
        std::fs::write(&small, "<?php\nfunction a() {}\n").unwrap();
        assert!(answer(&small, "small.php", None).is_none());
        // No outline for this kind of file: it passes.
        let log = dir.path().join("big.log");
        std::fs::write(&log, big_php()).unwrap();
        assert!(answer(&log, "big.log", None).is_none());
    }
}
