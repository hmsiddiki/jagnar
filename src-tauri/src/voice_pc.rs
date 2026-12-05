//! A2: the voice's actions on this computer (This PC's own Jagnar only). Safe things are done at once: open a website,
//! a folder or a file, open an installed app, find a file by its name. Anything that changes something (closing an
//! app) is asked first in words by the window; nothing here removes anything.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// The system's own opener: a website in the browser, a folder in the file manager, a file in its program.
/// Windows: ShellExecute, as a double-click does (live 2026-12-04, Windows 11 26200: "explorer <web address>" opened a
/// Documents window instead of the browser, for every address).
#[cfg(windows)]
fn system_open(what: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let (verb, file) = (wide("open"), wide(what));
    // SAFETY: both strings end in a 0 and live until the call returns; no window owns the call.
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // A value above 32 is success (the documented old-style result).
    if r as isize > 32 {
        Ok(())
    } else {
        Err(format!(
            "It could not be opened (Windows said {}).",
            r as isize
        ))
    }
}

#[cfg(not(windows))]
fn system_open(what: &str) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    quiet(&mut Command::new(opener))
        .arg(what)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("It could not be opened: {e}"))
}

/// A web address as it is opened: only http and https (never a file, a script or a program by another name); a bare
/// "example.com" gets https.
pub fn web_address(url: &str) -> Result<String, String> {
    let url = url.trim();
    let url = if url.contains("://") {
        url.to_string()
    } else {
        // "javascript:...", "mailto:...": a scheme of its own, not a site ("example.com:8080" keeps its port).
        let head = url.split(['/', ':']).next().unwrap_or("");
        if url.contains(':') && !head.contains('.') && head != "localhost" {
            return Err("That is not a web address.".into());
        }
        format!("https://{url}")
    };
    let ok = (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 500
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '"');
    if ok {
        Ok(url)
    } else {
        Err("That is not a web address.".into())
    }
}

/// Opens a website in the browser.
pub fn open_url(url: &str) -> Result<String, String> {
    let url = web_address(url)?;
    system_open(&url)?;
    Ok(url)
}

/// A folder or a file that is there.
pub fn open_path(path: &str) -> Result<String, String> {
    let p = Path::new(path.trim());
    if !p.is_absolute() || !p.exists() {
        return Err(format!("{} is not on this computer.", path.trim()));
    }
    system_open(&p.to_string_lossy())?;
    Ok(p.to_string_lossy().into_owned())
}

/// Lowercase words of letters and digits ("Visual Studio Code" -> ["visual", "studio", "code"]).
fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// How well a name fits what was asked for (0-100): the same name, then one inside the other (the more of the longer
/// one it covers, the better: "chrome" is "Google Chrome" before "Chrome Remote Desktop"), then shared words.
pub fn fit(asked: &str, name: &str) -> u32 {
    let (a, n) = (words(asked).join(" "), words(name).join(" "));
    if a.is_empty() || n.is_empty() {
        return 0;
    }
    if a == n {
        return 100;
    }
    if n.contains(&a) || a.contains(&n) {
        let (short, long) = (a.len().min(n.len()), a.len().max(n.len()));
        return 60 + (35 * short / long) as u32;
    }
    let (aw, nw) = (words(asked), words(name));
    let shared = aw.iter().filter(|w| nw.contains(w)).count();
    (shared * 60 / aw.len().max(nw.len())) as u32
}

/// The best fitting name, when it fits well enough.
pub fn best<'a, T>(asked: &str, items: &'a [T], name: impl Fn(&T) -> &str) -> Option<&'a T> {
    items
        .iter()
        .map(|i| (fit(asked, name(i)), i))
        .filter(|(f, _)| *f >= 40)
        .max_by_key(|(f, _)| *f)
        .map(|(_, i)| i)
}

/// An installed app: its name as the system shows it, and what starts it.
#[derive(Debug, Clone)]
pub struct App {
    pub name: String,
    pub start: PathBuf,
}

/// The installed apps: the Start menu's shortcuts (Windows), the Applications folders (macOS), the menu's entries
/// (Linux).
pub fn apps() -> Vec<App> {
    let mut out = Vec::new();
    let mut add_dir = |dir: PathBuf, ext: &str, depth: usize| {
        walk(&dir, depth, &mut |p| {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                let name = if ext == "desktop" {
                    desktop_name(p)
                } else {
                    None
                };
                let name = name.or_else(|| p.file_stem().map(|s| s.to_string_lossy().into_owned()));
                if let Some(name) = name {
                    out.push(App {
                        name,
                        start: p.to_path_buf(),
                    });
                }
            }
        })
    };
    for (dir, ext, depth) in app_dirs(std::env::consts::OS, home().as_deref()) {
        add_dir(dir, ext, depth);
    }
    // Uninstallers and help pages are not what anyone asks to open.
    out.retain(|a| {
        let n = a.name.to_lowercase();
        !n.contains("uninstall") && !n.contains("readme") && !n.contains("help")
    });
    out
}

/// Where a system keeps its apps: (folder, the app files' extension, how deep to look).
fn app_dirs(os: &str, home: Option<&Path>) -> Vec<(PathBuf, &'static str, usize)> {
    let mut v = Vec::new();
    match os {
        "windows" => {
            for base in [
                std::env::var("ProgramData").ok(),
                std::env::var("APPDATA").ok(),
            ]
            .into_iter()
            .flatten()
            {
                v.push((
                    Path::new(&base).join("Microsoft/Windows/Start Menu/Programs"),
                    "lnk",
                    4,
                ));
            }
        }
        "macos" => {
            v.push((PathBuf::from("/Applications"), "app", 1));
            v.push((PathBuf::from("/System/Applications"), "app", 1));
            if let Some(h) = home {
                v.push((h.join("Applications"), "app", 1));
            }
        }
        _ => {
            // The menu's entries: the system's, Flatpak's and Snap's, and the user's own (a Flatpak installed for
            // the user only, as Deskflow on the laptop, 2026-12-05).
            for d in [
                "/usr/share/applications",
                "/usr/local/share/applications",
                "/var/lib/flatpak/exports/share/applications",
                "/var/lib/snapd/desktop/applications",
            ] {
                v.push((PathBuf::from(d), "desktop", 1));
            }
            if let Some(h) = home {
                v.push((h.join(".local/share/applications"), "desktop", 1));
                v.push((
                    h.join(".local/share/flatpak/exports/share/applications"),
                    "desktop",
                    1,
                ));
            }
        }
    }
    v
}

/// How a Linux menu entry is started, in order: gio with the entry's own file (any folder), then gtk-launch by its id
/// (the folders the desktop knows).
fn linux_launchers(entry: &Path) -> Vec<(&'static str, Vec<String>)> {
    let id = entry
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    vec![
        (
            "gio",
            vec!["launch".into(), entry.to_string_lossy().into_owned()],
        ),
        ("gtk-launch", vec![id]),
    ]
}

/// The user's own folders as Linux names them (~/.config/user-dirs.dirs: "Schreibtisch", "Téléchargements"…): only
/// the six a file is looked for in, never the home folder itself (a folder turned off points there).
fn user_dirs_from(text: &str, home: &Path) -> Vec<PathBuf> {
    const KEYS: [&str; 6] = [
        "DESKTOP",
        "DOWNLOAD",
        "DOCUMENTS",
        "PICTURES",
        "MUSIC",
        "VIDEOS",
    ];
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once('=')?;
            let key = k.strip_prefix("XDG_")?.strip_suffix("_DIR")?;
            if !KEYS.contains(&key) {
                return None;
            }
            let v = v.trim().trim_matches('"');
            let p = match v.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(v),
            };
            (p.has_root() && p.components().ne(home.components())).then_some(p)
        })
        .collect()
}

fn desktop_name(p: &Path) -> Option<String> {
    let text = std::fs::read_to_string(p).ok()?;
    if text.lines().any(|l| l.trim() == "NoDisplay=true") {
        return None;
    }
    text.lines()
        .find_map(|l| l.strip_prefix("Name="))
        .map(|s| s.trim().to_string())
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Opens the installed app that fits the name best; gives its name.
pub fn open_app(asked: &str) -> Result<String, String> {
    let all = apps();
    let Some(app) = best(asked, &all, |a| &a.name) else {
        // Windows' own small apps (Notepad, Paint, Calculator) have no Start menu shortcut file: a program of that
        // name on the system's path starts instead.
        if let Some(exe) = on_path(asked) {
            quiet(&mut Command::new(&exe))
                .spawn()
                .map_err(|e| format!("{asked} could not be started: {e}"))?;
            return Ok(asked.trim().to_string());
        }
        return Err(format!("I found no app called {asked} on this computer."));
    };
    let started = if cfg!(target_os = "macos") {
        quiet(&mut Command::new("open"))
            .arg("-a")
            .arg(&app.start)
            .spawn()
            .map(|_| ())
    } else if cfg!(windows) {
        quiet(&mut Command::new("explorer"))
            .arg(&app.start)
            .spawn()
            .map(|_| ())
    } else {
        let mut last = Err(std::io::Error::other("no launcher"));
        for (prog, args) in linux_launchers(&app.start) {
            // Each tried in turn until one runs and says it started the app.
            last = quiet(&mut Command::new(prog))
                .args(&args)
                .status()
                .and_then(|st| {
                    if st.success() {
                        Ok(())
                    } else {
                        Err(std::io::Error::other(format!("{prog} said {st}")))
                    }
                });
            if last.is_ok() {
                break;
            }
        }
        last
    };
    started.map_err(|e| format!("{} could not be started: {e}", app.name))?;
    Ok(app.name.clone())
}

/// Programs that run commands or scripts: never started by a spoken name (they do nothing visible, or anything).
const NOT_BY_NAME: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "wscript",
    "cscript",
    "mshta",
    "rundll32",
    "regsvr32",
    "reg",
    "bash",
    "wsl",
    "sh",
    "certutil",
    "bitsadmin",
    "msiexec",
    "schtasks",
    "sc",
    "net",
    "shutdown",
    "format",
    "diskpart",
    "del",
    "taskkill",
];

/// A Windows program of a single-word name on the system's path ("notepad" -> C:\Windows\System32\notepad.exe).
fn on_path(asked: &str) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let name = asked.trim().to_lowercase();
    if name.is_empty()
        || !name.chars().all(|c| c.is_ascii_alphanumeric())
        || NOT_BY_NAME.contains(&name.as_str())
    {
        return None;
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(format!("{name}.exe")))
        .find(|p| p.is_file())
}

/// Folders never looked through for a file: tools' own, hidden, and the system's.
fn skipped(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "node_modules"
                | "target"
                | "AppData"
                | "Library"
                | "__pycache__"
                | "vendor"
                | "build"
                | "dist"
        )
}

fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() && !p.extension().is_some_and(|x| x == "app") {
            if depth > 0 && !skipped(&e.file_name().to_string_lossy()) {
                walk(&p, depth - 1, f);
            }
        } else {
            f(&p);
        }
    }
}

/// The user's own folders a file is looked for in (the projects' folders are added by the caller).
pub fn user_folders() -> Vec<PathBuf> {
    if cfg!(target_os = "linux")
        && let Some(h) = home()
        && let Ok(text) = std::fs::read_to_string(h.join(".config/user-dirs.dirs"))
    {
        let named = user_dirs_from(&text, &h);
        if !named.is_empty() {
            return named;
        }
    }
    home()
        .map(|h| {
            [
                "Desktop",
                "Documents",
                "Downloads",
                "Pictures",
                "Music",
                "Videos",
            ]
            .iter()
            .map(|d| h.join(d))
            .collect()
        })
        .unwrap_or_default()
}

/// Files whose names have every word asked for, in the folders given, newest first; at most `limit`, looked for no
/// longer than three seconds.
pub fn find(asked: &str, roots: &[PathBuf], limit: usize) -> Vec<PathBuf> {
    let want = words(asked);
    if want.is_empty() {
        return Vec::new();
    }
    let roots = roots.to_vec();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for root in roots {
        walk(&root, 6, &mut |p| {
            if Instant::now() > deadline || found.len() >= 200 {
                return;
            }
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if want.iter().all(|w| name.contains(w.as_str())) {
                let when = p
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                found.push((when, p.to_path_buf()));
            }
        });
    }
    // A project inside the user's folders is looked through twice: each file once.
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found.dedup_by(|a, b| a.1 == b.1);
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().take(limit).map(|(_, p)| p).collect()
}

/// The program a Linux menu entry starts: its Exec= line's program, past "env NAME=value"; for a Flatpak, the
/// program inside it (--command=).
fn menu_program(entry: &str) -> Option<String> {
    let exec = entry.lines().find_map(|l| l.trim().strip_prefix("Exec="))?;
    let mut parts = exec
        .split_whitespace()
        .filter(|w| *w != "env" && !w.contains('='));
    let program = parts.next()?.rsplit('/').next()?.to_string();
    if program == "flatpak" {
        return exec
            .split_whitespace()
            .find_map(|w| w.strip_prefix("--command="))
            .map(|c| c.rsplit('/').next().unwrap_or(c).to_string());
    }
    Some(program)
}

/// The running name a program has: its own, or its first 15 letters (all the system keeps on Linux).
fn running_as(program: &str, running: &[String]) -> Option<String> {
    let short: String = program.chars().take(15).collect();
    running
        .iter()
        .find(|r| **r == program || **r == short)
        .cloned()
}

/// The programs running now, by name (Windows: "spotify.exe"; elsewhere the process name).
fn running() -> Vec<String> {
    let out = if cfg!(windows) {
        quiet(&mut Command::new("tasklist"))
            .args(["/FO", "CSV", "/NH"])
            .output()
    } else {
        quiet(&mut Command::new("ps"))
            .args(["-A", "-o", "comm="])
            .output()
    };
    let Ok(out) = out else { return Vec::new() };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let n = if cfg!(windows) {
                l.split("\",\"").next()?.trim_start_matches('"')
            } else {
                l.rsplit('/').next()?
            };
            (!n.trim().is_empty()).then(|| n.trim().to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Closes a running program the way its own close button does (never forced, so it can ask to save). The window
/// asks the user first. Gives the program's name.
pub fn close_app(asked: &str) -> Result<String, String> {
    let all = running();
    let stem = |n: &String| n.strip_suffix(".exe").unwrap_or(n).to_string();
    let stems: Vec<String> = all.iter().map(stem).collect();
    let name = best(asked, &stems, |s| s).cloned().or_else(|| {
        // Linux: the menu's name ("Text Editor") is not the process's ("gnome-text-edit"): the program the
        // fitting menu entry starts, found running.
        if cfg!(windows) || cfg!(target_os = "macos") {
            return None;
        }
        let apps = apps();
        let app = best(asked, &apps, |a| &a.name)?;
        let program = menu_program(&std::fs::read_to_string(&app.start).ok()?)?;
        running_as(&program, &stems)
    });
    let name = name.ok_or_else(|| format!("{asked} is not running."))?;
    // Jagnar itself is never closed this way.
    if name.to_lowercase().starts_with("jagnar") {
        return Err("I do not close Jagnar itself.".into());
    }
    let status = if cfg!(windows) {
        quiet(&mut Command::new("taskkill"))
            .args(["/IM", &format!("{name}.exe")])
            .status()
    } else if cfg!(target_os = "macos") {
        quiet(&mut Command::new("osascript"))
            .args(["-e", &format!("quit app \"{}\"", name.replace('"', ""))])
            .status()
    } else {
        quiet(&mut Command::new("pkill"))
            .args(["-TERM", "-x", &name])
            .status()
    };
    match status {
        Ok(s) if s.success() => Ok(name),
        _ => Err(format!("{name} did not close.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_by_their_words() {
        assert_eq!(fit("spotify", "Spotify"), 100);
        assert!(fit("visual studio", "Visual Studio Code") >= 75);
        assert!(fit("chrome", "Google Chrome") > fit("chrome", "Chrome Remote Desktop"));
        assert!(super::on_path("cmd").is_none() && super::on_path("note pad").is_none());
        assert!(fit("code", "Visual Studio Code") >= 40);
        assert_eq!(fit("spotify", "Steam"), 0);
        let apps = ["Steam", "Spotify", "Spotify Uninstall"];
        assert_eq!(best("spotify", &apps, |a| a), Some(&"Spotify"));
        assert_eq!(best("photoshop", &apps, |a| a), None);
    }

    #[test]
    fn only_web_addresses_open_as_websites() {
        // Checked without opening anything.
        assert!(web_address("file:///C:/Windows/System32/cmd.exe").is_err());
        assert!(web_address("javascript:alert(1)").is_err());
        assert!(web_address("mailto:someone@example.com").is_err());
        assert!(web_address("example.com/a b").is_err());
        assert_eq!(web_address("example.com").unwrap(), "https://example.com");
        assert_eq!(
            web_address("example.com:8080/x").unwrap(),
            "https://example.com:8080/x"
        );
        assert_eq!(
            web_address("http://localhost:3000").unwrap(),
            "http://localhost:3000"
        );
    }

    #[test]
    fn a_path_must_be_whole_and_there() {
        assert!(open_path("Documents").is_err());
        assert!(open_path("C:/no/such/folder/here").is_err());
    }

    #[test]
    fn linux_apps_come_from_every_menu_folder() {
        let h = Path::new("/home/u");
        let dirs: Vec<PathBuf> = app_dirs("linux", Some(h))
            .into_iter()
            .map(|(d, _, _)| d)
            .collect();
        for want in [
            "/usr/share/applications",
            "/var/lib/flatpak/exports/share/applications",
            "/var/lib/snapd/desktop/applications",
            "/home/u/.local/share/applications",
            "/home/u/.local/share/flatpak/exports/share/applications",
        ] {
            assert!(dirs.contains(&PathBuf::from(want)), "{want} missing");
        }
        assert!(
            app_dirs("linux", Some(h))
                .iter()
                .all(|(_, ext, _)| *ext == "desktop")
        );
        let mac: Vec<PathBuf> = app_dirs("macos", Some(h))
            .into_iter()
            .map(|(d, _, _)| d)
            .collect();
        assert!(
            mac.contains(&PathBuf::from("/Applications"))
                && mac.contains(&PathBuf::from("/home/u/Applications"))
        );
    }

    #[test]
    fn a_linux_app_starts_from_its_own_menu_file() {
        let p = Path::new(
            "/home/u/.local/share/flatpak/exports/share/applications/org.deskflow.deskflow.desktop",
        );
        let tries = linux_launchers(p);
        assert_eq!(tries[0].0, "gio");
        assert_eq!(
            tries[0].1,
            vec!["launch".to_string(), p.to_string_lossy().into_owned()]
        );
        assert_eq!(
            tries[1],
            ("gtk-launch", vec!["org.deskflow.deskflow".to_string()])
        );
    }

    #[test]
    fn a_linux_app_is_known_by_the_program_its_menu_entry_starts() {
        let entry = "[Desktop Entry]\nName=Text Editor\nExec=gnome-text-editor %U\n";
        assert_eq!(menu_program(entry).as_deref(), Some("gnome-text-editor"));
        let entry =
            "[Desktop Entry]\nExec=env GDK_BACKEND=x11 /opt/google/chrome/google-chrome --new\n";
        assert_eq!(menu_program(entry).as_deref(), Some("google-chrome"));
        let entry = "Exec=/usr/bin/flatpak run --branch=stable --command=warp --file-forwarding app.drey.Warp @@u %u @@\n";
        assert_eq!(menu_program(entry).as_deref(), Some("warp"));
        assert_eq!(menu_program("Name=Nothing\n"), None);
    }

    #[test]
    fn a_linux_program_is_found_running_under_its_shortened_name() {
        // The system keeps only a process name's first 15 letters.
        let running = vec![
            "bash".to_string(),
            "gnome-text-edit".to_string(),
            "warp".to_string(),
        ];
        assert_eq!(
            running_as("gnome-text-editor", &running).as_deref(),
            Some("gnome-text-edit")
        );
        assert_eq!(running_as("warp", &running).as_deref(), Some("warp"));
        assert_eq!(running_as("gnome-text", &running), None);
        assert_eq!(running_as("firefox", &running), None);
    }

    #[test]
    fn linux_user_folders_follow_their_own_names() {
        let h = Path::new("/home/u");
        let text = "# written by xdg-user-dirs-update
XDG_DESKTOP_DIR=\"$HOME/Schreibtisch\"
XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"
XDG_DOCUMENTS_DIR=\"/data/docs\"
XDG_TEMPLATES_DIR=\"$HOME/Vorlagen\"
XDG_PUBLICSHARE_DIR=\"$HOME/\"
";
        assert_eq!(
            user_dirs_from(text, h),
            vec![
                PathBuf::from("/home/u/Schreibtisch"),
                PathBuf::from("/home/u/Downloads"),
                PathBuf::from("/data/docs")
            ]
        );
    }

    #[test]
    fn files_are_found_by_every_word_newest_first() {
        let dir = std::env::temp_dir().join(format!("jagnar-voice-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("deep/er")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("Tax Report 2025.pdf"), "a").unwrap();
        std::fs::write(dir.join("deep/er/tax-report-2026.pdf"), "b").unwrap();
        std::fs::write(dir.join("node_modules/tax report.js"), "c").unwrap();
        std::fs::write(dir.join("report.txt"), "d").unwrap();
        let got = find("tax report", std::slice::from_ref(&dir), 5);
        let names: Vec<String> = got
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"Tax Report 2025.pdf".to_string()));
        assert!(names.contains(&"tax-report-2026.pdf".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod live {
    /// The apps this computer has (read only; nothing is started).
    /// cargo test --lib voice_pc::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn the_installed_apps_are_found() {
        let all = super::apps();
        println!("{} apps", all.len());
        for asked in ["chrome", "visual studio code", "notepad", "file explorer"] {
            println!("  on the path: {:?}", super::on_path(asked));
            println!(
                "{asked} -> {:?}",
                super::best(asked, &all, |a| &a.name).map(|a| &a.name)
            );
        }
        assert!(!all.is_empty());
    }

    /// The voice's actions done for real on this computer: opens the Downloads folder and a website, finds files,
    /// starts the app JAGNAR_LIVE_APP names (e.g. "text editor") and closes it again.
    /// JAGNAR_LIVE_APP="text editor" cargo test --lib voice_pc::live::the_voice_acts -- --ignored --nocapture
    #[test]
    #[ignore]
    fn the_voice_acts_on_this_computer() {
        let folders = super::user_folders();
        println!("user folders: {folders:?}");
        let downloads = folders
            .iter()
            .find(|p| p.ends_with("Downloads"))
            .expect("a Downloads folder");
        println!(
            "open folder -> {:?}",
            super::open_path(&downloads.to_string_lossy())
        );
        println!("open website -> {:?}", super::open_url("example.com"));
        println!("find 'jagnar' -> {:?}", super::find("jagnar", &folders, 3));
        if let Ok(app) = std::env::var("JAGNAR_LIVE_APP") {
            println!("open app -> {:?}", super::open_app(&app));
            std::thread::sleep(std::time::Duration::from_secs(4));
            println!("close app -> {:?}", super::close_app(&app));
        }
    }
}
