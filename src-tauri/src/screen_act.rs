//! Stage V, V2 Act: the voice's hands on this computer (docs/PLAN-TASKS.md, "OWNER DECISION (2026-12-04)"). Mouse
//! (move, click, double and right click, drag, scroll), typing in any language, key shortcuts, windows (focus,
//! minimize, maximize, restore, move, close) and opening apps, files and websites. Places are real screen pixels, as
//! V1 See gives them.
//!
//! Safety, as agreed for Stage V:
//! - the owner moving the mouse stops it: an act refuses when the pointer moved away from where Jagnar's last act
//!   left it (more than `MOUSE_DRIFT`; `STOPPED`), so the look-act-look loop ends and the owner has the machine;
//! - a locked screen, and a program run as administrator (Windows keeps it out of reach), are said plainly;
//! - closing a window comes here only after the user said yes (the voice asks in words first, as for closing an app).
//!
//! Windows here; macOS in screen_mac.rs, Linux (X11) in screen_linux.rs.

use serde::Deserialize;
use serde_json::{Value, json};

/// The start of the refusal when the owner took the mouse: the loop stops on it.
pub const STOPPED: &str = "Stopped: you moved the mouse";

/// After the user's mouse stopped the acts: how many times the job goes on again, each after this wait and only when
/// the mouse has been still (owner 2026-12-07). After that it stops and tells the user.
pub const MOUSE_TRIES: u32 = 2;
pub const MOUSE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// The two reads of the pointer that tell a still mouse are this far apart.
pub const STILL_FOR: std::time::Duration = std::time::Duration::from_secs(2);

/// How far the pointer may drift from where Jagnar's last act left it (screen points; pixels on Windows and Linux)
/// before it counts as the user taking the mouse: a touch of the desk or a trackpad's twitch is not.
pub const MOUSE_DRIFT: f64 = 16.0;

/// Whether the pointer at `now` really moved away from `left`, where Jagnar's last act left it.
pub fn moved_away(left: (f64, f64), now: (f64, f64)) -> bool {
    (now.0 - left.0).hypot(now.1 - left.1) > MOUSE_DRIFT
}

/// How waiting for the user's mouse ended.
#[derive(Debug, PartialEq)]
pub enum MouseWait {
    /// Still after the wait: go on (look again first). The number is this try (1 or 2).
    GoOn(u32),
    /// The tries are used up: stop and tell the user.
    GaveUp,
    /// The job was stopped while waiting.
    Stopped,
}

/// Waits after the user's mouse stopped the acts: `MOUSE_WAIT`, then two reads of the pointer `STILL_FOR` apart. A
/// mouse still moving uses up that try and waits again. `tries` counts the tries so far (kept by the caller for the
/// job or chat). `wait` sleeps and says false when the job was stopped meanwhile (tests give a fake clock); `cursor`
/// reads the pointer.
pub fn wait_for_still_mouse(
    tries: &mut u32,
    wait: &mut dyn FnMut(std::time::Duration) -> bool,
    cursor: &mut dyn FnMut() -> Option<(i64, i64)>,
) -> MouseWait {
    while *tries < MOUSE_TRIES {
        *tries += 1;
        if !wait(MOUSE_WAIT) {
            return MouseWait::Stopped;
        }
        let a = cursor();
        if !wait(STILL_FOR) {
            return MouseWait::Stopped;
        }
        let b = cursor();
        if let (Some(a), Some(b)) = (a, b)
            && (a.0 - b.0).abs() <= 3
            && (a.1 - b.1).abs() <= 3
        {
            return MouseWait::GoOn(*tries);
        }
    }
    MouseWait::GaveUp
}

/// The pointer's place from a `{"act": "cursor"}` answer.
pub fn cursor_of(v: &Value) -> Option<(i64, i64)> {
    Some((
        v["x"].as_f64()?.round() as i64,
        v["y"].as_f64()?.round() as i64,
    ))
}

/// Said for a locked screen. Windows keeps every program off its lock screen (only a person signs in there), so Jagnar
/// waits; while it works it keeps the screen from locking itself.
pub const LOCKED: &str = "The screen is locked. Windows lets no program onto the lock screen, so unlock it and Jagnar      goes on (while Jagnar works, it keeps the screen from locking itself).";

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
    /// Keep the screen on (and from locking itself) for this many minutes, for a job that waits between acts.
    Awake {
        minutes: u32,
    },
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
    if args["act"] == "allowed" {
        return allowed(args["window"].as_u64(), &mut imp::forget, &mut |a| {
            imp::act(a)
        });
    }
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

/// The user just pressed Allow for an asked act (`{"act": "allowed", "window": id}`, sent before that act). Pressing
/// Allow moved the mouse and brought Jagnar's window forward: the pointer's last place is forgotten, so the act is not
/// stopped as if the user took the mouse, and the window the act is for (from the last look) is put in front again,
/// so a click lands on it and not on Jagnar.
fn allowed(
    window: Option<u64>,
    forget: &mut dyn FnMut(),
    act: &mut dyn FnMut(&Act) -> Result<Value, String>,
) -> Result<Value, String> {
    forget();
    let mut said = "The user's Allow: the pointer's last place is forgotten.".to_string();
    if let Some(id) = window {
        let focus = Act::Window {
            id,
            action: "focus".into(),
            x: None,
            y: None,
            width: None,
            height: None,
        };
        match act(&focus) {
            Ok(_) => said.push_str(" The window the act is for is in front again."),
            Err(e) => said.push_str(&format!(" That window could not be put in front: {e}")),
        }
    }
    Ok(json!({"done": said}))
}

#[cfg(all(windows, feature = "desktop"))]
mod imp {
    use super::{Act, Button, Chord, Key, LOCKED, STOPPED, extended, parse_keys};
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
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
            if super::moved_away((p.x as f64, p.y as f64), (now.x as f64, now.y as f64)) {
                *last = None;
                return Err(format!("{STOPPED}, so Jagnar left it to you."));
            }
        }
        Ok(())
    }

    fn remember() {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((cursor(), Instant::now()));
        keep_awake(AWAKE_AFTER_ACT);
    }

    /// Forgets where Jagnar's last act left the pointer: the user's Allow for an asked act moved it to press Allow.
    pub fn forget() {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// While Jagnar works the screen must not lock itself (Windows keeps every program off the lock screen, so a job
    /// would stand still): the display stays on until this long after the last act.
    const AWAKE_AFTER_ACT: Duration = Duration::from_secs(5 * 60);
    static AWAKE_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

    /// Keeps the screen on and unlocked-by-idle until `for_` from now (one small thread while it lasts; it ends by
    /// itself and lets Windows' own timers count again).
    pub fn keep_awake(for_: Duration) {
        let until = Instant::now() + for_;
        let mut awake = AWAKE_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
        let running = awake.is_some();
        if awake.is_none_or(|u| u < until) {
            *awake = Some(until);
        }
        if running {
            return;
        }
        std::thread::spawn(|| {
            // SAFETY: this thread's own execution state, cleared before it ends.
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED)
            };
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let mut awake = AWAKE_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
                if awake.is_none_or(|u| Instant::now() >= u) {
                    *awake = None;
                    break;
                }
            }
            // SAFETY: as above.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        });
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
                "\"{}\" runs as administrator, so Windows keeps it from Jagnar. Say yes once to let Jagnar use such windows (Windows asks its admin question once; or jagnar-master screen-admin on).",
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
                "{x},{y} is outside every screen ({vx},{vy} to {},{}), so there is nothing there to use:                  the place was worked out wrong. Look again and take the place from the new look.",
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
        if !matches!(a, Act::Cursor | Act::Window { .. } | Act::Awake { .. }) {
            if crate::screen::locked() {
                return Err(LOCKED.into());
            }
            guard()?;
        }
        let done = match a {
            Act::Cursor => {
                let p = cursor();
                return Ok(json!({"x": p.x, "y": p.y}));
            }
            Act::Awake { minutes } => {
                let minutes = (*minutes).clamp(1, 240);
                keep_awake(Duration::from_secs(u64::from(minutes) * 60));
                return Ok(json!({"done": format!("The screen stays on for {minutes} minutes.")}));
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

#[cfg(all(target_os = "macos", feature = "desktop"))]
mod imp {
    pub use crate::screen_mac::{act, forget};
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
mod imp {
    pub use crate::screen_linux::{act, forget};
}

#[cfg(not(any(
    all(windows, feature = "desktop"),
    all(target_os = "macos", feature = "desktop"),
    all(target_os = "linux", feature = "desktop")
)))]
mod imp {
    use super::Act;
    use serde_json::Value;

    pub fn act(_: &Act) -> Result<Value, String> {
        Err("This Jagnar has no screen to use (a server without a desktop).".into())
    }

    pub fn forget() {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn act_of(v: Value) -> Act {
        serde_json::from_value(v).unwrap()
    }

    /// A small drift of the pointer is no taking of the mouse; a real move away is.
    #[test]
    fn only_a_real_move_of_the_mouse_stops_the_acts() {
        let left = (500.0, 300.0);
        assert!(!moved_away(left, left));
        assert!(!moved_away(left, (504.0, 297.0)), "a twitch");
        assert!(!moved_away(left, (510.0, 308.0)), "a small drift");
        assert!(moved_away(left, (520.0, 300.0)), "moved away");
        assert!(moved_away(left, (500.0, 200.0)), "moved far");
        assert!(moved_away(left, (488.0, 288.0)), "both ways add up");
    }

    /// The user's Allow moved the mouse: the pointer's last place is forgotten and the act's window put in front.
    #[test]
    fn the_users_allow_is_no_taking_of_the_mouse() {
        let mut forgot = 0;
        let mut done: Vec<Act> = Vec::new();
        let v = allowed(Some(7), &mut || forgot += 1, &mut |a| {
            done.push(a.clone());
            Ok(json!({"done": "in front"}))
        })
        .unwrap();
        assert_eq!(forgot, 1);
        assert_eq!(
            done,
            vec![act_of(json!({"act": "window", "id": 7, "do": "focus"}))]
        );
        assert!(v["done"].as_str().unwrap().contains("in front again"));
        // No window known: only forgotten. A window that cannot come forward is said, and the act still goes on.
        let mut forgot = 0;
        allowed(None, &mut || forgot += 1, &mut |_| panic!("no act")).unwrap();
        assert_eq!(forgot, 1);
        let v = allowed(Some(7), &mut || {}, &mut |_| Err("gone".into())).unwrap();
        assert!(
            v["done"]
                .as_str()
                .unwrap()
                .contains("could not be put in front: gone")
        );
    }

    /// Step 7 with a fake clock: two tries 30 s apart, each only with a still mouse, then the stop.
    #[test]
    fn the_users_mouse_gets_two_tries_thirty_seconds_apart() {
        use std::time::Duration;
        // A still mouse: go on after one 30 s wait (and the 2 s between the reads).
        let mut slept: Vec<Duration> = Vec::new();
        let mut tries = 0;
        let r = wait_for_still_mouse(
            &mut tries,
            &mut |d| {
                slept.push(d);
                true
            },
            &mut || Some((100, 200)),
        );
        assert_eq!(r, MouseWait::GoOn(1));
        assert_eq!(slept, [MOUSE_WAIT, STILL_FOR]);
        // A second stop in the same job: the second and last try.
        assert_eq!(
            wait_for_still_mouse(&mut tries, &mut |_| true, &mut || Some((100, 200))),
            MouseWait::GoOn(2)
        );
        // A third: the tries are used up, no more waiting.
        let mut slept = 0;
        assert_eq!(
            wait_for_still_mouse(
                &mut tries,
                &mut |_| {
                    slept += 1;
                    true
                },
                &mut || Some((100, 200))
            ),
            MouseWait::GaveUp
        );
        assert_eq!(slept, 0);
        // A mouse still moving uses up each try: two waits of 30 s, then the stop.
        let mut tries = 0;
        let mut x = 0;
        let mut waits = Vec::new();
        let r = wait_for_still_mouse(
            &mut tries,
            &mut |d| {
                waits.push(d);
                true
            },
            &mut || {
                x += 50;
                Some((x, 0))
            },
        );
        assert_eq!(r, MouseWait::GaveUp);
        assert_eq!(waits, [MOUSE_WAIT, STILL_FOR, MOUSE_WAIT, STILL_FOR]);
        // A tremble of a pixel or two is still.
        let mut tries = 0;
        let mut n = 0;
        assert_eq!(
            wait_for_still_mouse(&mut tries, &mut |_| true, &mut || {
                n += 2;
                Some((n, n))
            }),
            MouseWait::GoOn(1)
        );
        // No pointer to read counts as moving; a job stopped while waiting ends the wait.
        let mut tries = 0;
        assert_eq!(
            wait_for_still_mouse(&mut tries, &mut |_| true, &mut || None),
            MouseWait::GaveUp
        );
        let mut tries = 0;
        assert_eq!(
            wait_for_still_mouse(&mut tries, &mut |_| false, &mut || Some((0, 0))),
            MouseWait::Stopped
        );
        assert_eq!(cursor_of(&json!({"x": 10.4, "y": -3})), Some((10, -3)));
        assert_eq!(cursor_of(&json!({"done": "x"})), None);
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
        assert_eq!(
            act_of(json!({"act": "awake", "minutes": 30})),
            Act::Awake { minutes: 30 }
        );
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
