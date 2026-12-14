//! After a new logo, the systems keep showing the old one (owner 2026-12-04, 0.1.76 on all three machines): each keeps
//! its own copy of an app's icon and an update in place does not tell it. Once per new icon (a stamp of the icon's
//! bytes, kept in the data folder) the app tells its system:
//! - macOS: the Dock's own icon cache is removed, the app registered again and the Dock restarted (it closes nothing);
//! - Windows: the Start menu entry points at an icon file named by the stamp, the shell is told, and its icon cache is
//!   refreshed (the taskbar may keep the old picture until the next sign-in; restarting Explorer would close the
//!   user's folder windows, so it is never done);
//! - Linux: the menu entry points at an icon file named by the stamp (GNOME keeps pictures by file name).

use std::path::{Path, PathBuf};

/// The app icon as built in (the same picture on every system's menu and dock).
const ICON_PNG: &[u8] = include_bytes!("../icons/128x128.png");
#[cfg(windows)]
const ICON_ICO: &[u8] = include_bytes!("../icons/icon.ico");

const STAMP_FILE: &str = "icon-stamp";

/// A short stamp of the icon's bytes (FNV-1a, 64 bits, as hex): a new logo gives a new stamp.
pub fn stamp(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Whether the icon changed since the stamp kept in `data` (none kept: changed).
pub fn changed(data: &Path, now: &str) -> bool {
    std::fs::read_to_string(data.join(STAMP_FILE))
        .map(|s| s.trim() != now)
        .unwrap_or(true)
}

/// Run once at the app's start (on a thread of its own): refreshes the system's icon when the icon is new here.
pub fn after_start(data: &Path) {
    let now = stamp(ICON_PNG);
    // Linux: every start (the updater writes the plain icon name again; this only writes when the entry is wrong).
    // Windows: also when the Start menu shortcut was written after the stamp (by an installer or another build).
    if !changed(data, &now) && !cfg!(target_os = "linux") && !link_rewritten(data) {
        return;
    }
    match refresh(data, &now) {
        Ok(()) => {
            let _ = std::fs::write(data.join(STAMP_FILE), &now);
        }
        Err(e) => eprintln!("icon refresh: {e}"),
    }
}

/// The Start menu shortcut of the installed app (Windows).
#[cfg(windows)]
fn start_menu_link() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(Path::new(&appdata).join(r"Microsoft\Windows\Start Menu\Programs\Jagnar\Jagnar.lnk"))
}

/// Whether a file at `link` changed after the stamp kept in `data` was written: someone else (an installer, or a
/// test build pointing the shortcut at its own data folder) wrote it, so its icon must be checked again.
pub fn rewritten_after_stamp(data: &Path, link: &Path) -> bool {
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    match (modified(link), modified(&data.join(STAMP_FILE))) {
        (Some(l), Some(s)) => l > s,
        _ => false,
    }
}

#[cfg(windows)]
fn link_rewritten(data: &Path) -> bool {
    start_menu_link().is_some_and(|l| rewritten_after_stamp(data, &l))
}

#[cfg(not(windows))]
fn link_rewritten(_data: &Path) -> bool {
    false
}

/// The Linux menu entry with its `Icon=` line pointing at `icon` (other lines kept as they are).
pub fn entry_with_icon(entry: &str, icon: &Path) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut seen = false;
    for line in entry.lines() {
        if line.starts_with("Icon=") {
            out.push(format!("Icon={}", icon.display()));
            seen = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !seen {
        out.push(format!("Icon={}", icon.display()));
    }
    out.join("\n") + "\n"
}

/// The icon file for this stamp in `dir`, written when missing; older stamped Jagnar icons there are removed.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn stamped_file(
    dir: &Path,
    stem: &str,
    ext: &str,
    now: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("{stem}-{now}.{ext}"));
    if !file.is_file() {
        std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if let Ok(list) = std::fs::read_dir(dir) {
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&format!("{stem}-"))
                && name.ends_with(&format!(".{ext}"))
                && e.path() != file
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn refresh(_data: &Path, now: &str) -> Result<(), String> {
    let home = PathBuf::from(std::env::var("HOME").map_err(|_| "no home folder")?);
    let entry_file = home.join(".local/share/applications/Jagnar.desktop");
    let Ok(entry) = std::fs::read_to_string(&entry_file) else {
        return Ok(()); // not installed for the user (a system copy or a test build): nothing to refresh
    };
    let icons = home.join(".local/share/icons/hicolor/128x128/apps");
    let icon = stamped_file(&icons, "jagnar", "png", now, ICON_PNG)?;
    let fixed = entry_with_icon(&entry, &icon);
    if fixed == entry {
        return Ok(());
    }
    std::fs::write(&entry_file, fixed).map_err(|e| e.to_string())?;
    let _ = std::process::Command::new("update-desktop-database")
        .arg(home.join(".local/share/applications"))
        .output();
    Ok(())
}

#[cfg(target_os = "macos")]
fn refresh(_data: &Path, _now: &str) -> Result<(), String> {
    use std::process::Command;
    // The app bundle this program runs from (…/Jagnar.app/Contents/MacOS/jagnar).
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let Some(bundle) = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
    else {
        return Ok(()); // a test build outside a bundle
    };
    let _ = Command::new("touch").arg(bundle).output();
    let _ = Command::new(
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
    )
    .args(["-f"])
    .arg(bundle)
    .output();
    if let Ok(o) = Command::new("getconf")
        .arg("DARWIN_USER_CACHE_DIR")
        .output()
    {
        let dir = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !dir.is_empty() {
            let _ = std::fs::remove_file(Path::new(&dir).join("com.apple.dock.iconcache"));
        }
    }
    let _ = Command::new("killall").arg("Dock").output();
    Ok(())
}

#[cfg(windows)]
fn refresh(data: &Path, now: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let icon = stamped_file(&data.join("icons"), "jagnar", "ico", now, ICON_ICO)?;
    let link = start_menu_link().ok_or("no APPDATA")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if link.is_file() {
        // The shortcut's icon through the shell's own object (no new library for one property); paths go in as
        // environment values, never inside the script text. Only the program the shortcut starts may change it: a
        // test build elsewhere pointed it at an icon in its own data folder, which went with that folder and left
        // the installed app's taskbar icon blank.
        let script = r#"$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:JAGNAR_LNK)
if (-not $s.TargetPath -or [System.IO.Path]::GetFullPath($s.TargetPath) -ne [System.IO.Path]::GetFullPath($env:JAGNAR_EXE)) { exit 0 }
$s.IconLocation = $env:JAGNAR_ICO + ',0'
$s.Save()
Add-Type -Namespace J -Name N -MemberDefinition '[DllImport("shell32.dll", CharSet=CharSet.Unicode)] public static extern void SHChangeNotify(int e, uint f, string a, System.IntPtr b);'
[J.N]::SHChangeNotify(0x00002000, 0x0005, $env:JAGNAR_LNK, [IntPtr]::Zero)
[J.N]::SHChangeNotify(0x08000000, 0x0000, $null, [IntPtr]::Zero)"#;
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("JAGNAR_LNK", &link)
            .env("JAGNAR_ICO", &icon)
            .env("JAGNAR_EXE", &exe)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| format!("powershell: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(300)
                .collect());
        }
    }
    let _ = std::process::Command::new("ie4uinit.exe")
        .arg("-show")
        .creation_flags(NO_WINDOW)
        .output();
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn refresh(_data: &Path, _now: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_icon_gives_a_new_stamp_and_is_seen_as_changed_once() {
        let a = stamp(b"old logo");
        let b = stamp(b"new logo");
        assert_ne!(a, b);
        assert_eq!(a.len(), 16);
        assert_eq!(stamp(ICON_PNG), stamp(ICON_PNG));
        let dir = std::env::temp_dir().join(format!("jagnar-icon-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(changed(&dir, &b));
        std::fs::write(dir.join(STAMP_FILE), &b).unwrap();
        assert!(!changed(&dir, &b));
        assert!(changed(&dir, &a));
        // The stamped icon file is written once and older stamped ones go.
        let f1 = stamped_file(&dir, "jagnar", "png", &a, b"1").unwrap();
        let f2 = stamped_file(&dir, "jagnar", "png", &b, b"2").unwrap();
        assert!(!f1.exists() && f2.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shortcut_written_after_the_stamp_is_checked_again() {
        let dir = std::env::temp_dir().join(format!("jagnar-icon-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("Jagnar.lnk");
        // No stamp or no shortcut: nothing to say.
        assert!(!rewritten_after_stamp(&dir, &link));
        std::fs::write(&link, b"old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join(STAMP_FILE), b"s").unwrap();
        assert!(!rewritten_after_stamp(&dir, &link));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&link, b"rewritten").unwrap();
        assert!(rewritten_after_stamp(&dir, &link));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_menu_entry_points_at_the_stamped_icon() {
        let entry =
            "[Desktop Entry]\nName=Jagnar\nIcon=/h/icons/jagnar.png\nStartupWMClass=jagnar\n";
        let out = entry_with_icon(entry, Path::new("/h/icons/jagnar-abc.png"));
        assert_eq!(
            out,
            "[Desktop Entry]\nName=Jagnar\nIcon=/h/icons/jagnar-abc.png\nStartupWMClass=jagnar\n"
        );
        assert!(entry_with_icon("[Desktop Entry]\n", Path::new("/x.png")).contains("Icon=/x.png"));
    }
}
