//! Stage K4 (docs/PLAN-TASKS.md): what the owner's hands do now, for a lesson ("watch me"): where the pointer is,
//! which mouse buttons and which keys are held, and how long since the last input. Read by polling (no hooks): a
//! lesson asks many times a second while it lasts, and nothing is read when no lesson is on.
//!
//! Keys: only Enter, Tab, Escape, the modifiers, and letters and digits (those count only as part of a shortcut such
//! as ctrl+c; plain typing is never put together from them: what was typed is read from the fields afterwards, and
//! never from a password field).

#[cfg_attr(not(feature = "desktop"), allow(unused_imports))]
use serde_json::{Value, json};

/// The keys a lesson notes, by name.
pub const KEYS: [&str; 9] = [
    "enter",
    "tab",
    "escape",
    "ctrl",
    "alt",
    "shift",
    "meta",
    "backspace",
    "delete",
];

/// The hands now: `{"x","y","left","right","keys":[...], "idleMs"}` (idleMs null when the system does not say).
pub fn poll() -> Result<Value, String> {
    imp::poll()
}

#[cfg(all(windows, feature = "desktop"))]
mod imp {
    use super::*;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;

    /// Held now, or pressed since the last read (a click shorter than one poll is not lost).
    fn down(vk: i32) -> bool {
        let s = unsafe { GetAsyncKeyState(vk) } as u16;
        s & 0x8000 != 0 || s & 1 != 0
    }

    pub fn poll() -> Result<Value, String> {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }
            .map_err(|e| format!("The pointer could not be read: {e}"))?;
        // VK_LBUTTON / VK_RBUTTON are the physical buttons; with the buttons swapped, the left one is the right.
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let (l, r) = (down(0x01), down(0x02));
        let (left, right) = if swapped { (r, l) } else { (l, r) };
        let mut keys: Vec<String> = Vec::new();
        for (vk, name) in [
            (0x0D, "enter"),
            (0x09, "tab"),
            (0x1B, "escape"),
            (0x11, "ctrl"),
            (0x12, "alt"),
            (0x10, "shift"),
            (0x5B, "meta"),
            (0x5C, "meta"),
            (0x08, "backspace"),
            (0x2E, "delete"),
        ] {
            if down(vk) && !keys.iter().any(|k| k == name) {
                keys.push(name.into());
            }
        }
        // Letters and digits only while a modifier is held (a shortcut), never plain typing.
        if keys
            .iter()
            .any(|k| k == "ctrl" || k == "alt" || k == "meta")
        {
            for vk in (0x41..=0x5A).chain(0x30..=0x39) {
                if down(vk) {
                    keys.push(((vk as u8) as char).to_ascii_lowercase().to_string());
                }
            }
        }
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let idle = if unsafe { GetLastInputInfo(&mut info) }.as_bool() {
            json!(unsafe { GetTickCount() }.wrapping_sub(info.dwTime))
        } else {
            Value::Null
        };
        Ok(json!({"x": p.x, "y": p.y, "left": left, "right": right, "keys": keys, "idleMs": idle}))
    }
}

#[cfg(all(target_os = "macos", feature = "desktop"))]
mod imp {
    use super::*;
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
        fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
        fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
        fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
    }
    /// The mouse-down counts at the last read (a click shorter than one poll is not lost).
    static DOWNS: std::sync::Mutex<(u32, u32)> = std::sync::Mutex::new((0, 0));
    /// kCGEventSourceStateCombinedSessionState.
    const SESSION: i32 = 0;
    /// kCGAnyInputEventType.
    const ANY_INPUT: u32 = !0;

    const LETTERS: [(u16, &str); 36] = [
        (0, "a"),
        (11, "b"),
        (8, "c"),
        (2, "d"),
        (14, "e"),
        (3, "f"),
        (5, "g"),
        (4, "h"),
        (34, "i"),
        (38, "j"),
        (40, "k"),
        (37, "l"),
        (46, "m"),
        (45, "n"),
        (31, "o"),
        (35, "p"),
        (12, "q"),
        (15, "r"),
        (1, "s"),
        (17, "t"),
        (32, "u"),
        (9, "v"),
        (13, "w"),
        (7, "x"),
        (16, "y"),
        (6, "z"),
        (29, "0"),
        (18, "1"),
        (19, "2"),
        (20, "3"),
        (21, "4"),
        (23, "5"),
        (22, "6"),
        (26, "7"),
        (28, "8"),
        (25, "9"),
    ];

    pub fn poll() -> Result<Value, String> {
        let at = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
            .ok()
            .and_then(|s| CGEvent::new(s).ok())
            .map(|e| e.location())
            .ok_or("macOS gave no pointer place.")?;
        let key = |k: u16| unsafe { CGEventSourceKeyState(SESSION, k) };
        let mut keys: Vec<String> = Vec::new();
        for (k, name) in [
            (36u16, "enter"),
            (76, "enter"),
            (48, "tab"),
            (53, "escape"),
            (59, "ctrl"),
            (62, "ctrl"),
            (58, "alt"),
            (61, "alt"),
            (56, "shift"),
            (60, "shift"),
            (55, "meta"),
            (54, "meta"),
            (51, "backspace"),
            (117, "delete"),
        ] {
            if key(k) && !keys.iter().any(|x| x == name) {
                keys.push(name.into());
            }
        }
        if keys
            .iter()
            .any(|k| k == "ctrl" || k == "alt" || k == "meta")
        {
            for (k, name) in LETTERS {
                if key(k) {
                    keys.push(name.into());
                }
            }
        }
        let idle = unsafe { CGEventSourceSecondsSinceLastEventType(SESSION, ANY_INPUT) };
        // kCGEventLeftMouseDown = 1, kCGEventRightMouseDown = 3.
        let (l, r) = unsafe {
            (
                CGEventSourceCounterForEventType(SESSION, 1),
                CGEventSourceCounterForEventType(SESSION, 3),
            )
        };
        let (new_l, new_r) = {
            let mut d = DOWNS.lock().unwrap_or_else(|e| e.into_inner());
            let fresh = d.0 == 0 && d.1 == 0;
            let out = (!fresh && l != d.0, !fresh && r != d.1);
            *d = (l, r);
            out
        };
        Ok(json!({
            "x": at.x.round() as i64,
            "y": at.y.round() as i64,
            "left": new_l || unsafe { CGEventSourceButtonState(SESSION, 0) },
            "right": new_r || unsafe { CGEventSourceButtonState(SESSION, 1) },
            "keys": keys,
            "idleMs": (idle * 1000.0).round() as i64,
        }))
    }
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
mod imp {
    use super::*;
    use std::sync::Mutex;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
    use x11rb::rust_connection::RustConnection;

    /// The X connection, its screen, and the keys looked up (key code, name).
    type Kept = (RustConnection, usize, Vec<(u8, &'static str)>);

    /// One connection kept while lessons poll (connecting many times a second would be wasteful).
    static CONN: Mutex<Option<Kept>> = Mutex::new(None);

    const SYMS: [(u32, &str); 14] = [
        (0xff0d, "enter"),
        (0xff8d, "enter"),
        (0xff09, "tab"),
        (0xff1b, "escape"),
        (0xffe3, "ctrl"),
        (0xffe4, "ctrl"),
        (0xffe9, "alt"),
        (0xffea, "alt"),
        (0xffe1, "shift"),
        (0xffe2, "shift"),
        (0xffeb, "meta"),
        (0xffec, "meta"),
        (0xff08, "backspace"),
        (0xffff, "delete"),
    ];
    const SHORT: [&str; 36] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t", "u", "v", "w", "x", "y", "z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9",
    ];

    /// Keycodes for the named keys (from the keyboard's own map).
    fn codes(conn: &RustConnection) -> Result<Vec<(u8, &'static str)>, String> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        let per = map.keysyms_per_keycode as usize;
        let mut out = Vec::new();
        for (i, chunk) in map.keysyms.chunks(per.max(1)).enumerate() {
            let code = min as usize + i;
            let Some(&sym) = chunk.first() else { continue };
            if let Some((_, name)) = SYMS.iter().find(|(s, _)| *s == sym) {
                out.push((code as u8, *name));
            } else if let Some(name) = SHORT.iter().find(|n| {
                let c = n.as_bytes()[0] as u32;
                sym == c
            }) {
                out.push((code as u8, *name));
            }
        }
        Ok(out)
    }

    pub fn poll() -> Result<Value, String> {
        let mut g = CONN.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            let (conn, screen) = x11rb::connect(None)
                .map_err(|e| format!("The screen could not be reached: {e}"))?;
            let map = codes(&conn)?;
            *g = Some((conn, screen, map));
        }
        let (conn, screen, map) = g.as_ref().unwrap();
        let root = conn.setup().roots[*screen].root;
        let read = || -> Result<Value, String> {
            let p = conn
                .query_pointer(root)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            let km = conn
                .query_keymap()
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            let held = |code: u8| km.keys[(code / 8) as usize] & (1 << (code % 8)) != 0;
            let mut keys: Vec<String> = Vec::new();
            for (code, name) in map.iter().filter(|(_, n)| n.len() > 1) {
                if held(*code) && !keys.iter().any(|k| k == name) {
                    keys.push((*name).into());
                }
            }
            if keys
                .iter()
                .any(|k| k == "ctrl" || k == "alt" || k == "meta")
            {
                for (code, name) in map.iter().filter(|(_, n)| n.len() == 1) {
                    if held(*code) && !keys.iter().any(|k| k == name) {
                        keys.push((*name).into());
                    }
                }
            }
            let mask = p.mask;
            Ok(json!({
                "x": p.root_x,
                "y": p.root_y,
                "left": mask.contains(KeyButMask::BUTTON1),
                "right": mask.contains(KeyButMask::BUTTON3),
                "keys": keys,
                "idleMs": Value::Null,
            }))
        };
        let r = read();
        if r.is_err() {
            // A broken connection is made again next time.
            *g = None;
        }
        r
    }
}

#[cfg(not(any(
    all(windows, feature = "desktop"),
    all(target_os = "macos", feature = "desktop"),
    all(target_os = "linux", feature = "desktop")
)))]
mod imp {
    use super::Value;

    pub fn poll() -> Result<Value, String> {
        Err("This machine has no screen to watch.".into())
    }
}
