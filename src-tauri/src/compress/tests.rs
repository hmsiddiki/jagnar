use super::*;

fn store() -> (tempfile::TempDir, Store) {
    let d = tempfile::tempdir().unwrap();
    let s = Store::new(d.path());
    (d, s)
}

fn build_log() -> String {
    let mut s = String::new();
    for i in 0..400 {
        s.push_str(&format!(
            "2026-11-27T08:{:02}:{:02} INFO worker {i} handled request in {} ms\n",
            i / 60,
            i % 60,
            i % 17
        ));
        if i == 250 {
            s.push_str("2026-11-27T08:04:10 FATAL database connection refused: port 5432\n");
        }
    }
    s
}

#[test]
fn small_output_and_code_are_never_touched() {
    let small = "a\nb\nc\n";
    assert_eq!(compress(small, &Hint::default(), None).text, small);
    let code = "fn main() {}\n".repeat(400);
    let c = compress(
        &code,
        &Hint {
            tool: "Read",
            ..Default::default()
        },
        None,
    );
    assert_eq!(c.kind, Kind::Code);
    assert_eq!(c.text, code);
    assert_eq!(c.id, None);
}

#[test]
fn a_log_keeps_the_fatal_line_whole_and_says_repeats_once() {
    let (_d, s) = store();
    let log = build_log();
    let c = compress(
        &log,
        &Hint {
            tool: "Bash",
            command: "cat app.log",
            ..Default::default()
        },
        Some(&s),
    );
    assert_eq!(c.kind, Kind::Log);
    assert!(
        c.text
            .contains("2026-11-27T08:04:10 FATAL database connection refused: port 5432")
    );
    assert!(c.after * 5 < c.before, "{} -> {}", c.before, c.after);
    let id = c.id.clone().unwrap();
    assert!(c.text.contains(&format!("{RETRIEVE_TOOL} id \"{id}\"")));
    // The original comes back whole, or only the lines asked for.
    assert_eq!(s.get(&id, None).unwrap(), log);
    let only = s.get(&id, Some("fatal")).unwrap();
    assert!(only.starts_with("252: 2026-11-27T08:04:10 FATAL"), "{only}");
}

#[test]
fn the_same_text_always_gives_the_same_result() {
    let log = build_log();
    let a = compress(&log, &Hint::default(), None);
    let b = compress(&log, &Hint::default(), None);
    assert_eq!(a, b);
    assert!(
        !a.text.contains(RETRIEVE_TOOL),
        "no store: no promise of retrieval"
    );
}

#[test]
fn json_arrays_keep_ends_errors_and_outliers() {
    let mut items = Vec::new();
    for i in 0..200 {
        let status = if i == 120 { "error" } else { "ok" };
        let ms = if i == 77 { 9_000 } else { 100 + (i % 7) };
        items.push(
            serde_json::json!({"id": i, "status": status, "ms": ms, "name": format!("item-{i}")}),
        );
    }
    let text = serde_json::to_string_pretty(&items).unwrap();
    let c = compress(&text, &Hint::default(), None);
    assert_eq!(c.kind, Kind::Json);
    assert!(c.after * 10 < c.before, "{} -> {}", c.before, c.after);
    for must in [
        "\"id\":0",
        "\"id\":199",
        "\"id\":120",
        "\"id\":77",
        "similar items left out",
    ] {
        assert!(c.text.contains(must), "missing {must}");
    }
}

#[test]
fn search_results_name_every_file_and_count_the_rest() {
    let mut text = String::new();
    for f in 0..30 {
        for n in 0..20 {
            text.push_str(&format!(
                "src/mod{f}.rs:{}:    let value = compute(x, {n});\n",
                n * 3 + 1
            ));
        }
    }
    let c = compress(
        &text,
        &Hint {
            tool: "Grep",
            ..Default::default()
        },
        None,
    );
    assert_eq!(c.kind, Kind::Search);
    for f in 0..30 {
        assert!(
            c.text.contains(&format!("src/mod{f}.rs:1:")),
            "file {f} named"
        );
    }
    assert!(c.text.contains("src/mod7.rs: [... 15 more matches ...]"));
    assert!(c.text.contains("600 matches in 30 files"));
}

#[test]
fn diffs_keep_changes_and_cut_context() {
    let mut text = String::from(
        "diff --git a/x.rs b/x.rs\nindex 1..2 100644\n--- a/x.rs\n+++ b/x.rs\n@@ -1,300 +1,300 @@\n",
    );
    for i in 0..300 {
        if i == 150 {
            text.push_str("-    old line\n+    new line\n");
        } else {
            text.push_str(&format!("     context line {i}\n"));
        }
    }
    let c = compress(&text, &Hint::default(), None);
    assert_eq!(c.kind, Kind::Diff);
    assert!(c.text.contains("-    old line\n+    new line"));
    assert!(c.text.contains("+++ b/x.rs"));
    assert!(c.after * 5 < c.before);
}

#[test]
fn html_becomes_plain_text() {
    let mut text = String::from(
        "<!DOCTYPE html><html><head><style>.a{color:red}</style><script>var x=1;</script></head><body>",
    );
    for i in 0..100 {
        text.push_str(&format!(
            "<div class=\"row\"><span>Row {i}</span> &amp; more</div>\n"
        ));
    }
    text.push_str("</body></html>");
    let c = compress(&text, &Hint::default(), None);
    assert_eq!(c.kind, Kind::Html);
    assert!(c.text.contains("Row 42 & more"));
    assert!(
        !c.text.contains("<div") && !c.text.contains("var x=1") && !c.text.contains("color:red")
    );
}

#[test]
fn retrieval_ids_are_checked_and_old_ones_said_plainly() {
    let (_d, s) = store();
    assert!(s.get("../etc", None).unwrap_err().contains("is not a"));
    assert!(
        s.get("abcdef", None)
            .unwrap_err()
            .contains("kept for a day")
    );
}

#[test]
fn search_lines_are_told_from_log_lines_and_windows_paths_work() {
    assert!(looks_like_match("src/a.rs:12:    let x = 1;"));
    assert!(looks_like_match(r"C:\p\a.rs:12:let x"));
    assert_eq!(match_file(r"C:\p\a.rs:12:let x"), r"C:\p\a.rs");
    assert!(!looks_like_match("2026-11-27T08:00:00 INFO started"));
    assert!(!looks_like_match("Note: 12: something"));
}

/// 24w: the measurement against Headroom. Runs only on request, on a folder of real tool outputs:
/// JAGNAR_O3_CORPUS=<folder> cargo test --lib measure_corpus -- --ignored --nocapture
#[test]
#[ignore]
fn measure_corpus() {
    let dir = std::env::var("JAGNAR_O3_CORPUS").expect("JAGNAR_O3_CORPUS");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    names.sort();
    for p in names {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let t = std::time::Instant::now();
        let c = compress(
            &text,
            &Hint {
                tool: "Bash",
                ..Default::default()
            },
            None,
        );
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "{:<18} {:?} {} -> {} ({:.0}% saved, {ms:.1} ms)",
            p.file_name().unwrap().to_string_lossy(),
            c.kind,
            c.before,
            c.after,
            100.0 * (1.0 - c.after as f64 / c.before.max(1) as f64)
        );
        std::fs::write(p.with_extension("jagnar.out"), &c.text).ok();
    }
}

/// Owner 2026-11-27: off until proven; Free models covers Jagnar's own agent only, All models Claude Code too.
#[test]
fn the_built_in_compression_is_off_until_chosen() {
    let set = |v: Option<&str>| {
        let mut m = serde_json::Map::new();
        if let Some(v) = v {
            m.insert(SETTING.into(), Value::String(v.into()));
        }
        m
    };
    assert_eq!(mode_of(&set(None)), Mode::Off);
    assert!(!own_on(&set(None)));
    assert_eq!(mode_of(&set(Some("free"))), Mode::Free);
    assert!(own_on(&set(Some("free"))));
    assert_eq!(mode_of(&set(Some("all"))), Mode::All);
    // 0.1.50's values: "builtin" was every model; Automatic, Headroom and Off are off now.
    assert_eq!(mode_of(&set(Some("builtin"))), Mode::All);
    for old in ["", "headroom", "off"] {
        assert_eq!(mode_of(&set(Some(old))), Mode::Off, "{old}");
    }
    assert!(
        looks_like_headroom("http://127.0.0.1:8787")
            && !looks_like_headroom("https://api.anthropic.com")
    );
}

/// A test run like the 24w benchmark's: 2,900 passing lines with three failures in the middle.
fn build_test_run() -> String {
    let mut s = String::from("> bench@1.0.0 test\n> node test/run.js\n\n");
    for n in 1..=2900 {
        if [700, 1500, 2300].contains(&n) {
            s.push_str(&format!(
                "not ok {n} - total of {n} items\n  expected: {}\n  got: {}\n",
                n * 2,
                n * 3
            ));
        } else {
            s.push_str(&format!("ok {n} - check {n} ({} ms)\n", (n * 7) % 13));
        }
    }
    s.push_str("# 2900 tests, 3 failed\n");
    s
}

#[test]
fn a_test_run_keeps_every_failing_test_and_its_expected_and_got_lines() {
    let run = build_test_run();
    let c = compress(
        &run,
        &Hint {
            tool: "Bash",
            command: "npm test",
            ..Default::default()
        },
        None,
    );
    assert!(c.after * 5 < c.before, "{} -> {}", c.before, c.after);
    for n in [700, 1500, 2300] {
        assert!(
            c.text.contains(&format!("not ok {n} - total of {n} items")),
            "{n}"
        );
        assert!(c.text.contains(&format!("  expected: {}", n * 2)), "{n}");
        assert!(c.text.contains(&format!("  got: {}", n * 3)), "{n}");
    }
    assert!(c.text.contains("# 2900 tests, 3 failed"));
}

#[test]
fn a_saved_command_output_read_back_is_shortened_but_a_code_read_is_not() {
    let (_d, s) = store();
    let run = build_test_run();
    // Claude Code's Read: "     12\t" before each line.
    let numbered: String = run
        .lines()
        .enumerate()
        .map(|(i, l)| format!("{:>6}\t{l}\n", i + 1))
        .collect();
    let saved = Hint {
        tool: "Read",
        path: r"C:\Users\u\.claude\projects\E--p\0a1b\tool-results\b0inhke.txt",
        ..Default::default()
    };
    assert!(is_saved_output(&saved));
    let c = compress(&numbered, &saved, Some(&s));
    assert!(c.after * 5 < c.before, "{} -> {}", c.before, c.after);
    let last = run.lines().count();
    assert!(
        c.text.starts_with(&format!("[Lines 1-{last} of ")),
        "{}",
        &c.text[..120]
    );
    for n in [700, 1500, 2300] {
        assert!(
            c.text.contains(&format!("not ok {n} - total of {n} items")),
            "{n}"
        );
    }
    // The original (without the numbers) comes back whole.
    assert_eq!(s.get(c.id.as_ref().unwrap(), None).unwrap(), run);
    // Deterministic, like every compressor.
    assert_eq!(compress(&numbered, &saved, Some(&s)).text, c.text);
    // Not readable here: the note says retrieval gives this part only.
    assert!(
        c.text.contains(&format!("gives lines 1-{last} only")),
        "{}",
        c.text
    );
    // A part of a saved file that is on disk: retrieval gives the whole file, and says so.
    let dir = tempfile::tempdir().unwrap();
    let file = dir
        .path()
        .join(".claude/projects/E--p/0a1b/tool-results/b1.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, &run).unwrap();
    let part: String = numbered
        .lines()
        .take(2000)
        .map(|l| format!("{l}\n"))
        .collect();
    let file_s = file.to_string_lossy().to_string();
    let on_disk = Hint {
        tool: "Read",
        path: &file_s,
        ..Default::default()
    };
    let p = compress(&part, &on_disk, Some(&s));
    assert!(
        p.text.starts_with("[Lines 1-2000 of "),
        "{}",
        &p.text[..100]
    );
    assert!(
        p.text.contains(&format!(
            "all {} lines, not only this part",
            run.lines().count()
        )),
        "{}",
        p.text
    );
    let whole = s.get(p.id.as_ref().unwrap(), Some("not ok")).unwrap();
    assert!(
        whole.contains("not ok 2300"),
        "the failure after line 2000 is found: {whole}"
    );
    // The same text read from a project file is code: whole.
    let code = Hint {
        tool: "Read",
        path: "E:/p/logs/app.log",
        ..Default::default()
    };
    assert!(!is_saved_output(&code));
    assert_eq!(compress(&numbered, &code, None).text, numbered);
    // A saved output without line numbers (not a Read's format) is left as it came.
    assert_eq!(compress(&run, &saved, None).text, run);
}

#[test]
fn an_output_already_cut_by_the_agents_tool_is_not_called_whole() {
    let (_d, s) = store();
    let mut run = String::from("Exit code 1\n\n> bench@1.0.0 test\n> node test/run.js\n\n");
    for n in 1..150 {
        run.push_str(&format!("ok {n} - total of {n} items ({} ms)\n", n % 13));
    }
    run.push_str("\n... [20012 characters truncated] ...\n\n");
    for n in 2750..2906 {
        run.push_str(&format!("ok {n} - format {n} ({} ms)\n", n % 13));
    }
    let hint = Hint {
        tool: "Bash",
        command: "npm test",
        ..Default::default()
    };
    let c = compress(&run, &hint, Some(&s));
    assert!(c.id.is_some());
    assert!(
        c.text.contains("had already left out 20012 characters"),
        "{}",
        c.text
    );
    assert!(!c.text.contains("gives the whole output"), "{}", c.text);
    assert_eq!(cut_by_agent("plain output\n"), None);
}

/// Live 2026-12-08: a 60-line output well under the target was cut to its first 15 and last 25 lines, and source shown
/// through the shell was cut like a log; each time the agent had to read again, which costs more than the cut saved.
#[test]
fn output_under_the_target_and_source_shown_by_the_shell_stay_whole() {
    let bash = |command| Hint {
        tool: "Bash",
        command,
        ..Default::default()
    };
    let mid: String = (0..60)
        .map(|i| format!("step {i}: copied file number {i} to the build folder\n"))
        .collect();
    assert!(mid.len() > MIN_CHARS && mid.len() <= TARGET_CHARS);
    assert_eq!(compress(&mid, &bash("make copy"), None).text, mid);
    // Source through cat, sed -n, head or tail (also after a cd, or piped): whole, as a Read.
    let src: String = (0..400)
        .map(|i| format!("    let value_{i} = compute({i});\n"))
        .collect();
    for cmd in [
        "sed -n 1,400p src/main.rs",
        "cd src-tauri/src && cat compress.rs",
        "head -400 \"lib/app.ts\" | nl",
        "/usr/bin/tail -n 400 mobile/lib/main.dart",
    ] {
        let c = compress(&src, &bash(cmd), None);
        assert_eq!((c.kind, c.text == src), (Kind::Code, true), "{cmd}");
    }
    // A log through the same viewers is still a log, cut when it is long.
    for cmd in [
        "tail -n 400 app.log",
        "cat build-output.txt",
        "grep -n x src/main.rs",
    ] {
        assert!(!shows_source(cmd), "{cmd}");
    }
    let log = build_log();
    let c = compress(&log, &bash("tail -n 500 app.log"), None);
    assert_eq!(c.kind, Kind::Log);
    assert!(c.after < c.before / 2, "{} -> {}", c.before, c.after);
}

/// A long log keeps more of its start and end than 15 and 25 lines when they fit the target.
#[test]
fn a_long_log_fills_the_target_with_its_start_and_end() {
    let log: String = (0..2000)
        .map(|i| format!("line {i:04} {}\n", ["alpha", "beta", "gamma"][i % 3]))
        .collect();
    let c = compress(&log, &Hint::default(), None);
    assert_eq!(c.kind, Kind::Log);
    assert!(
        c.text.contains("line 0030 alpha") && c.text.contains("line 1950 alpha"),
        "{}",
        c.text
    );
    assert!(!c.text.contains("line 1000 "), "{}", c.text);
    assert!(c.after <= TARGET_CHARS + 400, "{}", c.after);
}

// PLAN-COMPRESS step 2: the lossless pass.

fn medium(body: &str) -> String {
    // Padded with plain distinct lines so the text is past the lossless size.
    let mut s = String::from(body);
    for i in 0..12 {
        s.push_str(&format!("plain line number {i} of the padding\n"));
    }
    s
}

#[test]
fn lossless_removes_colour_codes_and_keeps_the_words() {
    let text = medium(
        "\u{1b}[31merror\u{1b}[0m: build failed \u{1b}]8;;http://x\u{7}link\u{1b}]8;;\u{7}\n",
    );
    let out = lossless(&text).unwrap();
    assert!(out.starts_with("error: build failed link\n"), "{out}");
    assert!(!out.contains('\u{1b}'));
}

#[test]
fn lossless_keeps_a_progress_line_as_shown_last() {
    let text = medium("Downloading 10%\rDownloading 50%\rDownloading 100%\r\ndone\n");
    let out = lossless(&text).unwrap();
    assert!(out.starts_with("Downloading 100%\ndone\n"), "{out}");
}

#[test]
fn lossless_folds_blank_runs_trailing_spaces_and_repeats() {
    let w = "warning: unused variable `x` in src/lib.rs";
    let text = medium(&format!(
        "a   \n\n\n\nb\n{w}\n{w}\n{w}\n{w}\nc\nc\nok\nok\nok\n"
    ));
    let out = lossless(&text).unwrap();
    assert!(
        out.starts_with(&format!(
            "a\n\nb\n{w}\n[the line above repeated 3 more times]\nc\nc\nok\nok\nok\n"
        )),
        "{out}"
    );
}

#[test]
fn lossless_changes_nothing_on_clean_text() {
    let text = medium("");
    assert_eq!(lossless(&text), None);
    // The same input always gives the same bytes.
    let messy = medium("x  \n\n\n\ny\n");
    assert_eq!(lossless(&messy), lossless(&messy));
}

#[test]
fn medium_output_gets_the_lossless_pass_but_code_and_diffs_do_not() {
    let text = medium("\u{1b}[32mok\u{1b}[0m   \n\n\n\n");
    let bash = Hint {
        tool: "Bash",
        command: "npm test",
        path: "",
    };
    let c = compress(&text, &bash, None);
    assert!(c.after < c.before);
    assert!(c.text.starts_with("ok\n\n"));
    let read = Hint {
        tool: "Read",
        command: "",
        path: "/p/a.rs",
    };
    assert_eq!(compress(&text, &read, None).text, text);
    let diff = format!(
        "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a  \n+b  \n{}",
        medium("")
    );
    assert_eq!(compress(&diff, &bash, None).text, diff);
}

/// Dirova run 2026-12-16 (B18, B19): the step brief from step_get (36k characters) was cut and the agent fetched it back
/// whole, paying twice; code read through the index (read_lines) was cut in the middle. Jagnar's own run tools and its
/// code-index tools are never cut; a long command log still is.
#[test]
fn jagnar_own_words_and_index_reads_are_never_cut() {
    let (_d, s) = store();
    let brief =
        "## This step\nStep 6a: Customer claim and merge\n- a line of the brief that matters\n"
            .repeat(500);
    let code = "    $x = dv_route('orders');\n".repeat(400);
    for tool in [
        "mcp__jagnar-run__step_get",
        "mcp__jagnar-run__notes_get",
        "mcp__jagnar__read_lines",
        "mcp__jagnar__outline",
        "mcp__jagnar__find_symbol",
        "mcp__jagnar__index_get",
    ] {
        let text = if tool.contains("run__") {
            &brief
        } else {
            &code
        };
        let c = compress(
            text,
            &Hint {
                tool,
                ..Default::default()
            },
            Some(&s),
        );
        assert!(c.text == *text, "{tool} was cut");
        assert_eq!(c.id, None, "{tool} was stored for retrieval");
    }
    let log = build_log();
    let c = compress(
        &log,
        &Hint {
            tool: "Bash",
            command: "php tests/run.php",
            ..Default::default()
        },
        Some(&s),
    );
    assert!(c.text.len() < log.len(), "a long command log is still cut");
}
