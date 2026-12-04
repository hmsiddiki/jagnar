//! The Mac's two allows Jagnar's master needs for the screen (owner 2026-12-05: what to do must be described in the app,
//! step by step, so a user understands it): Screen Recording (to see windows and their titles) and Accessibility (to
//! use the mouse, keys and windows). macOS keeps them per program, and after an update it may treat the new program as
//! a new one and forget them, so the window shows their state, opens the right macOS page, shows the program to add
//! in Finder, and Jagnar says so in the Inbox when one is missing.
//!
//! The program that needs them is this master (on a Mac: Jagnar Master, inside Jagnar.app's Helpers folder).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The Inbox item's key while an allow is missing.
pub const INBOX_KEY: &str = "mac-permissions";

/// The app bundle this master runs from ("…/Jagnar Master.app"), or the program itself outside a bundle.
pub fn program() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    bundle_of(&exe).unwrap_or(exe)
}

/// The nearest folder ending in ".app" above a program.
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

/// The name macOS lists the program under ("Jagnar Master").
fn listed_name(program: &Path) -> String {
    program
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "jagnar-master".into())
}

/// `{"mac": false}` elsewhere; on a Mac, each allow's state and the program they belong to. Asks macOS nothing (no
/// question pops up): it only reads.
pub fn status() -> Value {
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    {
        let p = program();
        let (record, access) = crate::screen_mac::allows_now();
        return json!({
            "mac": true,
            "screenRecording": record,
            "accessibility": access,
            "program": p.display().to_string(),
            "name": listed_name(&p),
            "folder": p.parent().map(|f| f.display().to_string()).unwrap_or_default(),
        });
    }
    #[allow(unreachable_code)]
    {
        let _ = listed_name;
        json!({"mac": false})
    }
}

/// Opens macOS's own page for one allow ("screen" or "accessibility").
pub fn open_page(which: &str) -> Result<(), String> {
    let anchor = match which {
        "screen" => "Privacy_ScreenCapture",
        "accessibility" => "Privacy_Accessibility",
        _ => return Err("Which page: screen or accessibility?".into()),
    };
    if !cfg!(target_os = "macos") {
        return Err("These pages are on a Mac.".into());
    }
    std::process::Command::new("open")
        .arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{anchor}"
        ))
        .status()
        .map_err(|e| format!("System Settings did not open: {e}"))
        .map(|_| ())
}

/// Shows the program in Finder, selected, so it can be dragged into the macOS list.
pub fn reveal() -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Finder is on a Mac.".into());
    }
    std::process::Command::new("open")
        .arg("-R")
        .arg(program())
        .status()
        .map_err(|e| format!("Finder did not open: {e}"))
        .map(|_| ())
}

/// The Inbox item for missing allows (None when both are on, or not a Mac).
pub fn inbox_text(st: &Value) -> Option<(String, String)> {
    if st["mac"] != true {
        return None;
    }
    let mut missing = Vec::new();
    if st["screenRecording"] != true {
        missing.push("Screen Recording (to see windows)");
    }
    if st["accessibility"] != true {
        missing.push("Accessibility (to use the mouse and keys)");
    }
    if missing.is_empty() {
        return None;
    }
    Some((
        "Jagnar needs a Mac permission".into(),
        format!(
            "macOS has not given {} the {} permission{}, so jobs on the screen cannot work here. This can happen after an update: macOS sees the new version as a new program. Settings, Mac permissions shows the steps and opens the right page.",
            st["name"].as_str().unwrap_or("Jagnar Master"),
            missing.join(" and "),
            if missing.len() > 1 { "s" } else { "" }
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_and_the_inbox_line() {
        let exe = Path::new(
            "/Applications/Jagnar.app/Contents/Helpers/Jagnar Master.app/Contents/MacOS/jagnar-master",
        );
        let b = bundle_of(exe).unwrap();
        assert_eq!(
            b,
            Path::new("/Applications/Jagnar.app/Contents/Helpers/Jagnar Master.app")
        );
        assert_eq!(listed_name(&b), "Jagnar Master");
        assert!(bundle_of(Path::new("/usr/local/bin/jagnar-master")).is_none());

        assert!(inbox_text(&json!({"mac": false})).is_none());
        let ok = json!({"mac": true, "screenRecording": true, "accessibility": true, "name": "Jagnar Master"});
        assert!(inbox_text(&ok).is_none());
        let (title, text) = inbox_text(
            &json!({"mac": true, "screenRecording": false, "accessibility": true, "name": "Jagnar Master"}),
        )
        .unwrap();
        assert_eq!(title, "Jagnar needs a Mac permission");
        assert!(text.contains("Jagnar Master the Screen Recording (to see windows) permission,"));
        assert!(text.contains("Settings, Mac permissions"));
        let (_, both) = inbox_text(
            &json!({"mac": true, "screenRecording": false, "accessibility": false, "name": "Jagnar Master"}),
        )
        .unwrap();
        assert!(both.contains("and Accessibility (to use the mouse and keys) permissions"));
        assert!(open_page("other").is_err());
    }
}
