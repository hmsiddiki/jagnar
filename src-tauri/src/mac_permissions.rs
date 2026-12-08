//! The Mac's two allows Jagnar's master needs for the screen (owner 2026-12-05: what to do must be described in the app,
//! step by step, so a user understands it): Screen Recording (to see windows and their titles) and Accessibility (to
//! use the mouse, keys and windows). macOS keeps them per program, and after an update it may treat the new program as
//! a new one and forget them, so the window shows their state, opens the right macOS page, shows the program to add
//! in Finder, and Jagnar says so in the Inbox when one is missing.
//!
//! The program that needs them is this master (on a Mac: Jagnar Master, inside Jagnar.app's Helpers folder).
//!
//! The voice adds a third, the Microphone: macOS asks for it itself the first time the voice helper listens (on behalf
//! of the app that started it, with the text in its Info.plist); the page shows its state and, once it was refused,
//! how to turn it on. It is not part of the screen's two and never raises the Inbox item: only the voice needs it.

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
            "microphone": microphone(),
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

/// The microphone's state for this program: "allowed", "denied", "restricted" (a profile or parental control blocks
/// it), "not_asked" (macOS asks the first time the voice listens), or "unknown" (not a Mac, or macOS did not say).
/// Asks macOS nothing.
pub fn microphone() -> &'static str {
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};
        #[link(name = "AVFoundation", kind = "framework")]
        unsafe extern "C" {
            static AVMediaTypeAudio: &'static AnyObject;
        }
        let Some(class) = AnyClass::get(c"AVCaptureDevice") else {
            return "unknown";
        };
        // SAFETY: a class method that only reads the state; AVMediaTypeAudio is AVFoundation's own constant.
        let state: isize =
            unsafe { msg_send![class, authorizationStatusForMediaType: AVMediaTypeAudio] };
        return microphone_word(state);
    }
    #[allow(unreachable_code)]
    {
        let _ = microphone_word;
        "unknown"
    }
}

/// AVAuthorizationStatus in words.
fn microphone_word(state: isize) -> &'static str {
    match state {
        0 => "not_asked",
        1 => "restricted",
        2 => "denied",
        3 => "allowed",
        _ => "unknown",
    }
}

/// Why the voice cannot listen on this Mac (None when it may, or macOS will ask): the voice says it instead of
/// listening to silence.
pub fn microphone_refused() -> Option<String> {
    match microphone() {
        "denied" => Some(
            "macOS does not let Jagnar use the microphone. Settings, Mac permissions shows how to turn it on.".into(),
        ),
        "restricted" => Some(
            "The microphone is blocked on this Mac by a profile or by Screen Time, so Jagnar cannot listen.".into(),
        ),
        _ => None,
    }
}

/// Opens macOS's own page for one allow ("screen", "accessibility", "microphone", or "files": Files and Folders, where
/// a program is let into Documents, Desktop and Downloads).
pub fn open_page(which: &str) -> Result<(), String> {
    let anchor = match which {
        "screen" => "Privacy_ScreenCapture",
        "accessibility" => "Privacy_Accessibility",
        "microphone" => "Privacy_Microphone",
        "files" => "Privacy_FilesAndFolders",
        _ => return Err("Which page: screen, accessibility, microphone or files?".into()),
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
        assert_eq!(microphone_word(0), "not_asked");
        assert_eq!(microphone_word(2), "denied");
        assert_eq!(microphone_word(3), "allowed");
        assert_eq!(microphone_word(9), "unknown");
        // The microphone never raises the screen's Inbox item.
        let mic_off = json!({"mac": true, "screenRecording": true, "accessibility": true, "microphone": "denied"});
        assert!(inbox_text(&mic_off).is_none());
    }
}
