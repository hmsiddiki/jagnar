#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
//! PLAN-ASSISTANT 3: Chromium browsers and Electron apps on Linux keep their buttons from the screen reader.
//!
//! Measured on Zorin 18 with Brave 1.101 (2026-12-20): the desktop's accessibility switch (`org.a11y.Status.IsEnabled`,
//! which a look turns on) and GNOME's `toolkit-accessibility` setting only make the browser appear, with no parts, even
//! after a restart. Its parts come with `--force-renderer-accessibility` at its start, or when a screen reader is on
//! (`ScreenReaderEnabled`), which also starts Orca talking, so that way is not used. Brave's launcher reads no flags
//! file, so the flag goes into the user's own copy of each browser's menu launcher (a .desktop file in
//! ~/.local/share/applications, which wins over the system's). Asked once (the user's yes); until the browser is
//! started again, and when the user says no, looks that need a picture go to Gemini Flash-Lite (PLAN-ASSISTANT 1).

use crate::screen::Seen;
use std::path::{Path, PathBuf};

pub const FLAG: &str = "--force-renderer-accessibility";

/// Window program names of Chromium browsers and Electron apps, with the name said to the user.
const APPS: &[(&str, &str)] = &[
    ("brave", "Brave"),
    ("chrome", "Chrome"),
    ("google-chrome", "Chrome"),
    ("chromium", "Chromium"),
    ("chromium-browser", "Chromium"),
    ("vivaldi-bin", "Vivaldi"),
    ("msedge", "Edge"),
    ("opera", "Opera"),
    ("code", "VS Code"),
    ("electron", "this app"),
];

/// Their menu launchers (desktop file names): packages, Flatpak and Snap.
const LAUNCHERS: &[&str] = &[
    "brave-browser.desktop",
    "brave-browser-beta.desktop",
    "com.brave.Browser.desktop",
    "brave_brave.desktop",
    "google-chrome.desktop",
    "google-chrome-beta.desktop",
    "com.google.Chrome.desktop",
    "chromium.desktop",
    "chromium-browser.desktop",
    "chromium_chromium.desktop",
    "org.chromium.Chromium.desktop",
    "vivaldi-stable.desktop",
    "microsoft-edge.desktop",
    "com.microsoft.Edge.desktop",
    "opera.desktop",
    "code.desktop",
    "code_code.desktop",
    "com.visualstudio.code.desktop",
];

const NOTE: &str = "# Jagnar: started with accessibility on, so Jagnar can see this program's buttons (delete this \
file to undo).";

/// The name said to the user for a Chromium or Electron window, or None for other programs.
pub fn app_name(app: &str) -> Option<&'static str> {
    APPS.iter().find(|(a, _)| *a == app).map(|(_, n)| *n)
}

/// A launcher with the flag on each of its Exec lines (the main one and its actions), put before the file and link
/// codes (%U, Flatpak's @@u) so it goes to the browser and not to `flatpak run`; None when all have it already.
pub fn with_flag(text: &str) -> Option<String> {
    let mut changed = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        match line.strip_prefix("Exec=") {
            Some(cmd) if !cmd.split_whitespace().any(|w| w == FLAG) => {
                let words: Vec<&str> = cmd.split_whitespace().collect();
                let at = words
                    .iter()
                    .position(|w| w.starts_with('%') || w.starts_with("@@"))
                    .unwrap_or(words.len());
                let mut new = words[..at].to_vec();
                new.push(FLAG);
                new.extend_from_slice(&words[at..]);
                out.push(format!("Exec={}", new.join(" ")));
                changed = true;
            }
            _ => out.push(line.to_string()),
        }
    }
    if !changed {
        return None;
    }
    if !text.contains(NOTE) {
        out.insert(0, NOTE.to_string());
    }
    let mut s = out.join("\n");
    s.push('\n');
    Some(s)
}

/// Where launchers are: the user's folder first (it wins), then the system's.
pub struct Places {
    pub user: PathBuf,
    pub system: Vec<PathBuf>,
}

impl Places {
    pub fn here() -> Option<Places> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let dirs = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let mut system: Vec<PathBuf> = dirs
            .split(':')
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join("applications"))
            .collect();
        for extra in [
            data_home.join("flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/snapd/desktop/applications"),
        ] {
            if !system.contains(&extra) {
                system.push(extra);
            }
        }
        Some(Places {
            user: data_home.join("applications"),
            system,
        })
    }

    /// Each installed launcher: its name and the text that counts now (the user's copy, else the system's).
    fn launchers(&self) -> Vec<(&'static str, String)> {
        LAUNCHERS
            .iter()
            .filter_map(|name| {
                std::iter::once(&self.user)
                    .chain(self.system.iter())
                    .find_map(|d| std::fs::read_to_string(d.join(name)).ok())
                    .map(|t| (*name, t))
            })
            .collect()
    }

    /// The installed launchers still without the flag.
    pub fn off(&self) -> Vec<&'static str> {
        self.launchers()
            .into_iter()
            .filter(|(_, t)| with_flag(t).is_some())
            .map(|(n, _)| n)
            .collect()
    }

    /// Puts the flag into the user's copy of each installed launcher; the names changed.
    pub fn switch_on(&self) -> Result<Vec<&'static str>, String> {
        let mut done = Vec::new();
        for (name, text) in self.launchers() {
            if let Some(new) = with_flag(&text) {
                std::fs::create_dir_all(&self.user).map_err(|e| e.to_string())?;
                std::fs::write(self.user.join(name), new).map_err(|e| format!("{name}: {e}"))?;
                done.push(name);
            }
        }
        Ok(done)
    }
}

/// The user's answer, kept so it is asked once: Some(yes) once answered.
fn answer_file(data: &Path) -> PathBuf {
    data.join("linux-browser-access.txt")
}

pub fn answered(data: &Path) -> Option<bool> {
    match std::fs::read_to_string(answer_file(data)).ok()?.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

pub fn remember(data: &Path, yes: bool) {
    let _ = std::fs::write(answer_file(data), if yes { "yes\n" } else { "no\n" });
}

/// The program to ask about: the front window is a Chromium browser or Electron app whose list could not stand alone
/// (`list_enough` false), not answered before, and a launcher of it is still without the flag.
pub fn to_ask(
    seen: &Seen,
    list_enough: bool,
    data: &Path,
    places: &Places,
) -> Option<&'static str> {
    if list_enough || answered(data).is_some() {
        return None;
    }
    let front = seen.windows.iter().find(|w| !w.minimized)?;
    let name = app_name(&front.app)?;
    if places.off().is_empty() {
        return None;
    }
    Some(name)
}

pub fn question(name: &str) -> String {
    format!(
        "{name} keeps its buttons hidden from me unless it starts with accessibility on, so for now I read it from \
         pictures. Shall I set {name} and the other Chromium browsers here to start that way? It works from the next \
         time you open them."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::{Rect, Window};

    #[test]
    fn the_flag_goes_before_the_link_codes_on_every_exec_line() {
        let t = "[Desktop Entry]\nName=Brave\nExec=/usr/bin/brave-browser-stable %U\n\n[Desktop Action new-window]\nExec=/usr/bin/brave-browser-stable\n";
        let n = with_flag(t).unwrap();
        assert!(n.starts_with(NOTE));
        assert!(n.contains(&format!("Exec=/usr/bin/brave-browser-stable {FLAG} %U\n")));
        assert!(n.contains(&format!("Exec=/usr/bin/brave-browser-stable {FLAG}\n")));
        assert_eq!(with_flag(&n), None, "already on: nothing to change");
    }

    #[test]
    fn flatpak_launchers_give_the_flag_to_the_browser() {
        let t = "[Desktop Entry]\nExec=/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=brave --file-forwarding com.brave.Browser @@u %U @@\n";
        let n = with_flag(t).unwrap();
        assert!(n.contains(&format!("com.brave.Browser {FLAG} @@u %U @@")));
    }

    fn places(root: &Path) -> Places {
        Places {
            user: root.join("user"),
            system: vec![root.join("sys")],
        }
    }

    #[test]
    fn switching_on_writes_the_users_copy_and_keeps_the_users_own_changes() {
        let dir = tempfile::tempdir().unwrap();
        let p = places(dir.path());
        std::fs::create_dir_all(dir.path().join("sys")).unwrap();
        std::fs::create_dir_all(&p.user).unwrap();
        std::fs::write(
            dir.path().join("sys/brave-browser.desktop"),
            "Exec=brave %U\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("sys/google-chrome.desktop"),
            "Exec=chrome-sys %U\n",
        )
        .unwrap();
        // The user's own Chrome launcher wins over the system's and is changed in place.
        std::fs::write(
            p.user.join("google-chrome.desktop"),
            "Name=My Chrome\nExec=chrome-mine %U\n",
        )
        .unwrap();
        assert_eq!(
            p.off(),
            vec!["brave-browser.desktop", "google-chrome.desktop"]
        );
        let done = p.switch_on().unwrap();
        assert_eq!(done.len(), 2);
        let chrome = std::fs::read_to_string(p.user.join("google-chrome.desktop")).unwrap();
        assert!(
            chrome.contains("Name=My Chrome") && chrome.contains(&format!("chrome-mine {FLAG} %U"))
        );
        let brave = std::fs::read_to_string(p.user.join("brave-browser.desktop")).unwrap();
        assert!(brave.contains(&format!("Exec=brave {FLAG} %U")));
        // The system's files are never touched.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("sys/brave-browser.desktop")).unwrap(),
            "Exec=brave %U\n"
        );
        assert!(p.off().is_empty());
        assert!(p.switch_on().unwrap().is_empty());
    }

    fn seen(app: &str) -> Seen {
        Seen {
            screens: vec![],
            windows: vec![Window {
                id: 1,
                title: "Example".into(),
                app: app.into(),
                pid: 9,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                focused: true,
                minimized: false,
                maximized: false,
            }],
            elements: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn asked_once_for_a_chromium_window_whose_list_cannot_stand_alone() {
        let dir = tempfile::tempdir().unwrap();
        let p = places(dir.path());
        std::fs::create_dir_all(dir.path().join("sys")).unwrap();
        std::fs::write(
            dir.path().join("sys/brave-browser.desktop"),
            "Exec=brave %U\n",
        )
        .unwrap();
        let data = dir.path();
        assert_eq!(to_ask(&seen("brave"), false, data, &p), Some("Brave"));
        assert_eq!(
            to_ask(&seen("brave"), true, data, &p),
            None,
            "the list stands alone"
        );
        assert_eq!(
            to_ask(&seen("gedit"), false, data, &p),
            None,
            "not a Chromium program"
        );
        remember(data, false);
        assert_eq!(answered(data), Some(false));
        assert_eq!(
            to_ask(&seen("brave"), false, data, &p),
            None,
            "a no is kept: asked once"
        );
        std::fs::remove_file(answer_file(data)).unwrap();
        p.switch_on().unwrap();
        assert_eq!(to_ask(&seen("brave"), false, data, &p), None, "already on");
    }

    /// By hand on a Linux desktop: XDG_DATA_HOME=/tmp/x JAGNAR_SWITCH=1 cargo test --lib linux_access::tests::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live() {
        let p = Places::here().expect("HOME");
        eprintln!("user {:?}; off: {:?}", p.user, p.off());
        if std::env::var_os("JAGNAR_SWITCH").is_some() {
            eprintln!("switched on: {:?}", p.switch_on());
            eprintln!("off now: {:?}", p.off());
        }
    }
}
