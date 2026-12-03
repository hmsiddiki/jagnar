//! Stage V, V2 Act: the voice's hands on this computer (docs/PLAN-TASKS.md, "OWNER DECISION (2026-12-04)"). Mouse
//! (move, click, double and right click, drag, scroll), typing in any language, key shortcuts, windows (focus,
//! minimize, maximize, restore, move, close) and opening apps, files and websites. Places are real screen pixels, as
//! V1 See gives them.
//!
//! Safety, as agreed for Stage V:
//! - the owner moving the mouse stops it: an act refuses when the pointer is not where Jagnar's last act left it
//!   (`STOPPED`), so the look-act-look loop ends and the owner has the machine;
//! - a locked screen, and a program run as administrator (Windows keeps it out of reach), are said plainly;
//! - closing a window comes here only after the user said yes (the voice asks in words first, as for closing an app).
//!
//! This PC (Windows) first; macOS and Linux follow in Stage V's order and say so meanwhile.

use serde::Deserialize;
use serde_json::{Value, json};

/// The start of the refusal when the owner took the mouse: the loop stops on it.
pub const STOPPED: &str = "Stopped: you moved the mouse";

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

fn one() -> u32 {
    1
}

/// One act, as the voice (or `voice_act`) asks for it: `{"act": "click", "x": 100, "y": 200}`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "act", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Act {
    Move {
        x: i32,
        y: i32,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: Button,
        /// 2 = double click.
        #[serde(default = "one")]
        count: u32,
    },
    Drag {
        x: i32,
        y: i32,
        to_x: i32,
        to_y: i32,
        #[serde(default)]
        button: Button,
    },
    /// Wheel notches at a place: `dy` > 0 scrolls down, `dx` > 0 right.
    Scroll {
        x: i32,
        y: i32,
        #[serde(default)]
        dx: i32,
        #[serde(default)]
        dy: i32,
    },
    /// Text typed as it is, any language; a new line is Enter, a tab is Tab.
    Type {
        text: String,
    },
    /// Key presses: "ctrl+s", "alt+tab", "ctrl+a delete", "win+d", "enter".
    Keys {
        keys: String,
    },
    /// A window by its id from V1 See: "focus", "minimize", "maximize", "restore", "move" (x, y, width, height),
    /// "close" (asked first), "hide" / "show" (Jagnar's own windows only).
    Window {
        id: u64,
        #[serde(rename = "do")]
        action: String,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<i32>,
        height: Option<i32>,
    },
    /// "app", "path" or "url".
    Open {
        what: String,
        target: String,
    },
    /// Where the pointer is.
    Cursor,
}

/// A key as asked: a virtual key, or a character found on the keyboard's layout when pressed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key {
    Vk(u16),
    Char(char),
}

/// Keys pressed together: the modifiers held while the key is pressed.
#[derive(Debug, Clone, PartialEq)]
pub struct Chord {
    pub mods: Vec<u16>,
    pub key: Key,
}

const CTRL: u16 = 0x11;
const SHIFT: u16 = 0x10;
const ALT: u16 = 0x12;
const WIN: u16 = 0x5B;

fn modifier(name: &str) -> Option<u16> {
    Some(match name {
        "ctrl" | "control" | "ctl" => CTRL,
        "shift" => SHIFT,
        "alt" | "option" | "opt" => ALT,
        "win" | "windows" | "meta" | "super" | "cmd" | "command" | "start" => WIN,
        _ => return None,
    })
}

fn named_key(name: &str) -> Option<u16> {
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok())
        && (1..=24).contains(&n)
    {
        return Some(0x70 + n - 1);
    }
    Some(match name {
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "space" | "spacebar" => 0x20,
        "backspace" | "back" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "up" | "arrowup" => 0x26,
        "down" | "arrowdown" => 0x28,
        "left" | "arrowleft" => 0x25,
        "right" | "arrowright" => 0x27,
        "capslock" => 0x14,
        "printscreen" | "prtsc" => 0x2C,
        "menu" | "apps" | "contextmenu" => 0x5D,
        "plus" => 0xBB,
        "minus" => 0xBD,
        "volumeup" => 0xAF,
        "volumedown" => 0xAE,
        "mute" | "volumemute" => 0xAD,
        "playpause" | "play" | "pause" => 0xB3,
        "nexttrack" | "next" => 0xB0,
        "prevtrack" | "previous" => 0xB1,
        _ => return None,
    })
}

/// Keys that Windows marks as extended (the arrow block, Windows keys ...): sent without the mark, some programs read
/// them as the number pad.
pub fn extended(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90
    )
}

/// "ctrl+shift+t, enter" as chords pressed one after another (spaces or commas between them, "+" within one).
pub fn parse_keys(keys: &str) -> Result<Vec<Chord>, String> {
    let mut out = Vec::new();
    for chord in keys.split([' ', ',']).filter(|c| !c.is_empty()) {
        let parts: Vec<String> = chord.split('+').map(|p| p.trim().to_lowercase()).collect();
        if parts.iter().any(String::is_empty) {
            return Err(format!(
                "\"{chord}\" is not a key (write a plus as \"plus\")."
            ));
        }
        let (last, held) = parts.split_last().expect("split gives at least one part");
        let mut mods = Vec::new();
        for m in held {
            mods.push(
                modifier(m).ok_or_else(|| {
                    format!("\"{m}\" is not a key to hold (ctrl, shift, alt, win).")
                })?,
            );
        }
        let key = if let Some(vk) = named_key(last).or_else(|| modifier(last)) {
            Key::Vk(vk)
        } else {
            let mut chars = last.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphabetic() => {
                    Key::Vk(c.to_ascii_uppercase() as u16)
                }
                (Some(c), None) if c.is_ascii_digit() => Key::Vk(c as u16),
                (Some(c), None) => Key::Char(c),
                _ => return Err(format!("\"{last}\" is not a key.")),
            }
        };
        out.push(Chord { mods, key });
    }
    if out.is_empty() {
        return Err("No keys were given.".into());
    }
    Ok(out)
}

/// Does one act on this computer's screen.
pub fn act(args: &Value) -> Result<Value, String> {
    let a: Act = serde_json::from_value(args.clone()).map_err(|e| format!("Not an act: {e}"))?;
    if let Act::Open { what, target } = &a {
        return match what.as_str() {
            "url" => crate::voice_pc::open_url(target),
            "path" => crate::voice_pc::open_path(target),
            "app" => crate::voice_pc::open_app(target),
            other => Err(format!(
                "Nothing to open as \"{other}\" (app, path or url)."
            )),
        }
        .map(|d| json!({"done": d}));
    }
    imp::act(&a)
}

#[cfg(all(windows, feature = "desktop"))]
mod imp {
    use super::{Act, Button, Chord, Key, STOPPED, extended, parse_keys};
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow,
        GetSystemMetrics, GetWindowThreadProcessId, IsIconic, IsWindow, IsZoomed, PostMessageW,
        SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
        SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        SetCursorPos, SetForegroundWindow, SetWindowPos, ShowWindow, WHEEL_DELTA, WM_CLOSE,
        WindowFromPoint,
    };

    /// Where Jagnar's last act left the pointer, and when. Older than this, it no longer counts.
    static LAST: Mutex<Option<(POINT, Instant)>> = Mutex::new(None);
    const LAST_COUNTS: Duration = Duration::from_secs(120);

    fn cursor() -> POINT {
        let mut p = POINT::default();
        // SAFETY: fills a local POINT.
        let _ = unsafe { GetCursorPos(&mut p) };
        p
    }

    /// Refuses when the owner moved the mouse since Jagnar's last act (and forgets that act, so asking again works).
    fn guard() -> Result<(), String> {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((p, at)) = *last
            && at.elapsed() < LAST_COUNTS
        {
            let now = cursor();
            if (now.x - p.x).abs() > 3 || (now.y - p.y).abs() > 3 {
                *last = None;
                return Err(format!("{STOPPED}, so Jagnar left it to you."));
            }
        }
        Ok(())
    }

    fn remember() {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((cursor(), Instant::now()));
    }

    fn pid_of(h: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: plain query; fails quietly for a gone window.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    }

    /// A window Windows keeps out of reach (run as administrator while Jagnar is not).
    fn out_of_reach(h: HWND) -> Result<(), String> {
        if !h.is_invalid() && crate::screen::raised_above_us(pid_of(h)) {
            return Err(format!(
                "\"{}\" runs as administrator, so this Jagnar cannot use it. Start Jagnar as administrator to work in it.",
                crate::screen::window_title(h.0 as usize as u64)
            ));
        }
        Ok(())
    }

    fn on_screen(x: i32, y: i32) -> Result<(), String> {
        // SAFETY: plain metrics.
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if x < vx || y < vy || x >= vx + vw || y >= vy + vh {
            return Err(format!(
                "{x},{y} is off the screens ({vx},{vy} to {},{}).",
                vx + vw - 1,
                vy + vh - 1
            ));
        }
        Ok(())
    }

    fn send(inputs: &[INPUT]) -> Result<(), String> {
        // SAFETY: the inputs are fully built above; SendInput copies them.
        let n = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if n as usize != inputs.len() {
            return Err(
                "Windows did not take the input (a window run as administrator may be in front)."
                    .into(),
            );
        }
        Ok(())
    }

    fn key(vk: u16, up: bool) -> INPUT {
        let mut flags = if up {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        };
        if extended(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    // SAFETY: a plain table lookup.
                    wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn unicode(unit: u16, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE
                        | if up {
                            KEYEVENTF_KEYUP
                        } else {
                            KEYBD_EVENT_FLAGS(0)
                        },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: data as u32,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn buttons(b: Button) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
        match b {
            Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        }
    }

    fn point_to(x: i32, y: i32) -> Result<(), String> {
        on_screen(x, y)?;
        // SAFETY: moves the pointer; the thread is per-monitor DPI aware, so these are real pixels.
        unsafe { SetCursorPos(x, y) }.map_err(|e| format!("The pointer could not be moved: {e}"))
    }

    fn window_at(x: i32, y: i32) -> HWND {
        // SAFETY: plain queries.
        unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
    }

    fn pause(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    pub fn act(a: &Act) -> Result<Value, String> {
        // SAFETY: this thread's DPI awareness only.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if !matches!(a, Act::Cursor | Act::Window { .. }) {
            if crate::screen::locked() {
                return Err(
                    "The screen is locked; Jagnar cannot use it until you unlock it.".into(),
                );
            }
            guard()?;
        }
        let done = match a {
            Act::Cursor => {
                let p = cursor();
                return Ok(json!({"x": p.x, "y": p.y}));
            }
            Act::Move { x, y } => {
                point_to(*x, *y)?;
                format!("Moved the pointer to {x},{y}.")
            }
            Act::Click {
                x,
                y,
                button,
                count,
            } => {
                out_of_reach(window_at(*x, *y))?;
                point_to(*x, *y)?;
                pause(30);
                let (down, up) = buttons(*button);
                for i in 0..(*count).clamp(1, 3) {
                    if i > 0 {
                        pause(40);
                    }
                    send(&[mouse(down, 0), mouse(up, 0)])?;
                }
                let what = match (button, count) {
                    (Button::Right, _) => "Right-clicked",
                    (Button::Middle, _) => "Middle-clicked",
                    (_, 2) => "Double-clicked",
                    (_, 3) => "Triple-clicked",
                    _ => "Clicked",
                };
                format!("{what} at {x},{y}.")
            }
            Act::Drag {
                x,
                y,
                to_x,
                to_y,
                button,
            } => {
                on_screen(*to_x, *to_y)?;
                out_of_reach(window_at(*x, *y))?;
                point_to(*x, *y)?;
                pause(30);
                let (down, up) = buttons(*button);
                send(&[mouse(down, 0)])?;
                // In steps, as a hand moves: some programs only start a drag after a few moves.
                const STEPS: i32 = 12;
                for i in 1..=STEPS {
                    pause(15);
                    let (px, py) = (x + (to_x - x) * i / STEPS, y + (to_y - y) * i / STEPS);
                    // SAFETY: moves the pointer.
                    let _ = unsafe { SetCursorPos(px, py) };
                    send(&[mouse(MOUSEEVENTF_MOVE, 0)])?;
                }
                pause(30);
                send(&[mouse(up, 0)])?;
                format!("Dragged from {x},{y} to {to_x},{to_y}.")
            }
            Act::Scroll { x, y, dx, dy } => {
                out_of_reach(window_at(*x, *y))?;
                point_to(*x, *y)?;
                let mut inputs = Vec::new();
                if *dy != 0 {
                    inputs.push(mouse(MOUSEEVENTF_WHEEL, -dy * WHEEL_DELTA as i32));
                }
                if *dx != 0 {
                    inputs.push(mouse(MOUSEEVENTF_HWHEEL, dx * WHEEL_DELTA as i32));
                }
                send(&inputs)?;
                format!("Scrolled at {x},{y}.")
            }
            Act::Type { text } => {
                // SAFETY: plain query.
                out_of_reach(unsafe { GetForegroundWindow() })?;
                type_text(text)?;
                format!("Typed {} characters.", text.chars().count())
            }
            Act::Keys { keys } => {
                let chords = parse_keys(keys)?;
                // SAFETY: plain query.
                out_of_reach(unsafe { GetForegroundWindow() })?;
                for (i, c) in chords.iter().enumerate() {
                    if i > 0 {
                        pause(60);
                    }
                    press(c)?;
                }
                format!("Pressed {keys}.")
            }
            Act::Window {
                id,
                action,
                x,
                y,
                width,
                height,
            } => {
                return window(*id, action, *x, *y, *width, *height).map(|d| json!({"done": d}));
            }
            Act::Open { .. } => unreachable!("opened in screen_act::act"),
        };
        pause(50);
        remember();
        Ok(json!({"done": done}))
    }

    fn type_text(text: &str) -> Result<(), String> {
        let mut batch = Vec::new();
        for c in text.chars() {
            match c {
                '\r' => continue,
                '\n' => batch.extend([key(0x0D, false), key(0x0D, true)]),
                '\t' => batch.extend([key(0x09, false), key(0x09, true)]),
                c => {
                    let mut units = [0u16; 2];
                    for u in c.encode_utf16(&mut units) {
                        batch.extend([unicode(*u, false), unicode(*u, true)]);
                    }
                }
            }
            // In small batches: a program reading slowly loses no characters.
            if batch.len() >= 40 {
                send(&batch)?;
                batch.clear();
                pause(10);
            }
        }
        if !batch.is_empty() {
            send(&batch)?;
        }
        Ok(())
    }

    fn press(c: &Chord) -> Result<(), String> {
        let mut mods = c.mods.clone();
        let vk = match c.key {
            Key::Vk(vk) => vk,
            Key::Char(ch) => {
                // SAFETY: a plain layout lookup.
                let scan = unsafe { VkKeyScanW(ch as u16) };
                if scan == -1 {
                    return Err(format!("\"{ch}\" has no key on this keyboard."));
                }
                let shifts = (scan >> 8) as u8;
                for (bit, m) in [(1, super::SHIFT), (2, super::CTRL), (4, super::ALT)] {
                    if shifts & bit != 0 && !mods.contains(&m) {
                        mods.push(m);
                    }
                }
                (scan & 0xFF) as u16
            }
        };
        let mut inputs: Vec<INPUT> = mods.iter().map(|m| key(*m, false)).collect();
        if !mods.contains(&vk) {
            inputs.extend([key(vk, false), key(vk, true)]);
        }
        inputs.extend(mods.iter().rev().map(|m| key(*m, true)));
        send(&inputs)
    }

    fn window(
        id: u64,
        action: &str,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<i32>,
        height: Option<i32>,
    ) -> Result<String, String> {
        let h = HWND(id as usize as *mut _);
        // SAFETY: window calls on a handle checked to be a window; they fail quietly if it goes meanwhile.
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return Err("That window is not open any more.".into());
            }
            let title = crate::screen::window_title(id);
            out_of_reach(h)?;
            match action {
                "focus" => {
                    if IsIconic(h).as_bool() {
                        let _ = ShowWindow(h, SW_RESTORE);
                    }
                    // Windows lets a program bring another forward only with the input of the one in front.
                    let front = GetForegroundWindow();
                    let theirs = GetWindowThreadProcessId(front, None);
                    let ours = GetCurrentThreadId();
                    let joined = theirs != 0
                        && theirs != ours
                        && AttachThreadInput(ours, theirs, true).as_bool();
                    let _ = SetForegroundWindow(h);
                    let _ = BringWindowToTop(h);
                    if joined {
                        let _ = AttachThreadInput(ours, theirs, false);
                    }
                    pause(80);
                    if GetForegroundWindow() != h {
                        // An Alt tap counts as input; then once more.
                        send(&[key(super::ALT, false), key(super::ALT, true)])?;
                        let _ = SetForegroundWindow(h);
                        pause(80);
                    }
                    if GetForegroundWindow() != h {
                        return Err(format!("Windows kept \"{title}\" behind."));
                    }
                    Ok(format!("\"{title}\" is in front."))
                }
                "minimize" => {
                    let _ = ShowWindow(h, SW_MINIMIZE);
                    Ok(format!("Minimized \"{title}\"."))
                }
                "maximize" => {
                    let _ = ShowWindow(h, SW_MAXIMIZE);
                    Ok(format!("Maximized \"{title}\"."))
                }
                "restore" => {
                    let _ = ShowWindow(h, SW_RESTORE);
                    Ok(format!("Restored \"{title}\"."))
                }
                "move" => {
                    let (Some(x), Some(y)) = (x, y) else {
                        return Err("Moving a window needs x and y.".into());
                    };
                    if IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
                        let _ = ShowWindow(h, SW_RESTORE);
                    }
                    let (w, hh, size) = match (width, height) {
                        (Some(w), Some(hh)) => (w, hh, Default::default()),
                        _ => (0, 0, SWP_NOSIZE),
                    };
                    SetWindowPos(h, None, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE | size)
                        .map_err(|e| format!("\"{title}\" could not be moved: {e}"))?;
                    Ok(format!("Moved \"{title}\" to {x},{y}."))
                }
                "close" => {
                    PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0))
                        .map_err(|e| format!("\"{title}\" could not be closed: {e}"))?;
                    Ok(format!("Asked \"{title}\" to close."))
                }
                "hide" | "show" => {
                    if !crate::screen::program_of(pid_of(h))
                        .to_lowercase()
                        .starts_with("jagnar")
                    {
                        return Err(
                            "Only Jagnar's own windows are hidden or shown this way.".into()
                        );
                    }
                    let _ = ShowWindow(h, if action == "hide" { SW_HIDE } else { SW_SHOW });
                    Ok(format!(
                        "{} \"{title}\".",
                        if action == "hide" { "Hid" } else { "Showed" }
                    ))
                }
                other => Err(format!(
                    "A window cannot \"{other}\" (focus, minimize, maximize, restore, move, close)."
                )),
            }
        }
    }
}

#[cfg(not(all(windows, feature = "desktop")))]
mod imp {
    use super::Act;
    use serde_json::Value;

    pub fn act(_: &Act) -> Result<Value, String> {
        Err(if cfg!(feature = "desktop") {
            "Using the screen works on Windows so far; this system comes next.".into()
        } else {
            "This Jagnar has no screen to use (a server without a desktop).".into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn act_of(v: Value) -> Act {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn acts_read_as_the_voice_writes_them() {
        assert_eq!(
            act_of(json!({"act": "click", "x": 10, "y": 20})),
            Act::Click {
                x: 10,
                y: 20,
                button: Button::Left,
                count: 1
            }
        );
        assert_eq!(
            act_of(json!({"act": "click", "x": 1, "y": 2, "button": "right", "count": 2})),
            Act::Click {
                x: 1,
                y: 2,
                button: Button::Right,
                count: 2
            }
        );
        assert_eq!(
            act_of(json!({"act": "drag", "x": 1, "y": 2, "toX": 3, "toY": 4})),
            Act::Drag {
                x: 1,
                y: 2,
                to_x: 3,
                to_y: 4,
                button: Button::Left
            }
        );
        assert_eq!(
            act_of(json!({"act": "scroll", "x": 5, "y": 6, "dy": 3})),
            Act::Scroll {
                x: 5,
                y: 6,
                dx: 0,
                dy: 3
            }
        );
        assert_eq!(
            act_of(json!({"act": "window", "id": 77, "do": "move", "x": 0, "y": 0})),
            Act::Window {
                id: 77,
                action: "move".into(),
                x: Some(0),
                y: Some(0),
                width: None,
                height: None
            }
        );
        assert_eq!(act_of(json!({"act": "cursor"})), Act::Cursor);
        assert!(serde_json::from_value::<Act>(json!({"act": "explode"})).is_err());
        assert!(serde_json::from_value::<Act>(json!({"act": "click", "x": 1})).is_err());
    }

    #[test]
    fn shortcuts_become_chords() {
        assert_eq!(
            parse_keys("ctrl+shift+t").unwrap(),
            vec![Chord {
                mods: vec![CTRL, SHIFT],
                key: Key::Vk(b'T' as u16)
            }]
        );
        assert_eq!(
            parse_keys("Ctrl+A, delete").unwrap(),
            vec![
                Chord {
                    mods: vec![CTRL],
                    key: Key::Vk(b'A' as u16)
                },
                Chord {
                    mods: vec![],
                    key: Key::Vk(0x2E)
                }
            ]
        );
        assert_eq!(
            parse_keys("win").unwrap(),
            vec![Chord {
                mods: vec![],
                key: Key::Vk(WIN)
            }]
        );
        assert_eq!(parse_keys("alt+f4").unwrap()[0].key, Key::Vk(0x73));
        assert_eq!(parse_keys("f12").unwrap()[0].key, Key::Vk(0x7B));
        assert_eq!(parse_keys("ctrl+/").unwrap()[0].key, Key::Char('/'));
        assert_eq!(parse_keys("ctrl+plus").unwrap()[0].key, Key::Vk(0xBB));
        assert_eq!(parse_keys("enter 5").unwrap()[1].key, Key::Vk(b'5' as u16));
        assert!(parse_keys("").is_err());
        assert!(parse_keys("ctrl++").is_err());
        assert!(parse_keys("hyper+x").is_err());
        assert!(parse_keys("ctrl+banana").is_err());
    }

    #[test]
    fn the_arrow_block_is_sent_as_extended_keys() {
        for vk in [0x25, 0x26, 0x27, 0x28, 0x2E, 0x24, 0x23, WIN] {
            assert!(extended(vk), "{vk:#x}");
        }
        for vk in [b'A' as u16, 0x0D, CTRL, SHIFT] {
            assert!(!extended(vk), "{vk:#x}");
        }
    }

    #[test]
    fn opening_takes_only_app_path_or_url() {
        let e = act(&json!({"act": "open", "what": "script", "target": "x"})).unwrap_err();
        assert!(e.contains("app, path or url"), "{e}");
    }
}
