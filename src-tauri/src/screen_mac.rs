//! Stage V on the Mac: V1 See and V2 Act for macOS (docs/PLAN-TASKS.md, "OWNER DECISION (2026-12-04)").
//!
//! - Pictures: the system's own `screencapture` (one rectangle per screen) scaled with `sips`; needs the Mac's
//!   Screen Recording allow (without it macOS gives only the wallpaper, and window titles are empty).
//! - Windows: CoreGraphics' window list (front first), titles and minimized/full-screen from Accessibility.
//! - Parts: the Accessibility (AX) tree of the front windows, read with one call per part.
//! - Acts: CoreGraphics events (mouse, keys, typing any language) and AX for windows (raise, minimize, zoom, move,
//!   close). Needs the Mac's Accessibility allow: when it is missing, macOS is asked to show its own question once
//!   and the answer says where to turn it on.
//!
//! All places are macOS points in the whole desktop's coordinates (top left of the main screen = 0,0), the same as
//! the pointer and Accessibility use; `scale` maps a picture's pixels to them.

use crate::screen::{Element, Look, Rect, Screen, Seen, Window, clip, worth_giving};
use crate::screen_act::{Act, Button, Chord, Key, STOPPED, parse_keys};
use base64::Engine;
use core_foundation::array::{CFArray, CFArrayGetTypeID, CFArrayRef};
use core_foundation::base::{
    CFEqual, CFGetTypeID, CFRelease, CFRetain, CFType, CFTypeRef, TCFType,
};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryGetTypeID, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::{CGPoint, CGSize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(el: CFTypeRef, attr: CFStringRef, out: *mut CFTypeRef) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(
        el: CFTypeRef,
        attrs: CFArrayRef,
        options: u32,
        out: *mut CFArrayRef,
    ) -> i32;
    fn AXUIElementSetAttributeValue(el: CFTypeRef, attr: CFStringRef, value: CFTypeRef) -> i32;
    fn AXUIElementPerformAction(el: CFTypeRef, action: CFStringRef) -> i32;
    fn AXUIElementSetMessagingTimeout(el: CFTypeRef, seconds: f32) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetType(v: CFTypeRef) -> u32;
    fn AXValueGetValue(v: CFTypeRef, kind: u32, out: *mut c_void) -> bool;
    fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;
    fn _AXUIElementGetWindow(el: CFTypeRef, id: *mut u32) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGEventCreateScrollWheelEvent(
        source: CFTypeRef,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        ...
    ) -> CFTypeRef;
    fn CGEventPost(tap: u32, event: CFTypeRef);
}

/// kCGScrollEventUnitLine.
const SCROLL_LINES: u32 = 1;

const ON_SCREEN_ONLY: u32 = 1;
const EXCLUDE_DESKTOP: u32 = 16;
const AX_POINT: u32 = 1;
const AX_SIZE: u32 = 2;

/// How long the parts of all front windows may take, and one program's answer.
const PARTS_TIME: Duration = Duration::from_secs(6);
const AX_TIMEOUT: f32 = 1.0;

/// Said when the Mac's Accessibility allow is missing (macOS shows its own question at the same time).
pub const NEEDS_ACCESSIBILITY: &str = "Jagnar needs the Mac's Accessibility allow to use the mouse, keys and \
windows. macOS shows its question now: in System Settings, Privacy & Security, Accessibility, turn on Jagnar Master \
(once); then ask again. Jagnar's Settings, Mac permissions shows the steps.";

/// Said when the Mac's Screen Recording allow is missing.
const NEEDS_SCREEN_RECORDING: &str = "The Mac's Screen Recording allow is missing, so the pictures show only the \
desktop and window titles are empty. In System Settings, Privacy & Security, Screen & System Audio Recording, turn on \
Jagnar Master (once; macOS may ask to reopen it). Jagnar's Settings, Mac permissions shows the steps.";

pub const LOCKED: &str = "The screen is locked. macOS lets no program onto the lock screen, so unlock it and Jagnar \
goes on (while Jagnar works, it keeps the Mac awake).";

// ---- Accessibility elements ----

/// One Accessibility element (released when dropped).
struct Ax(CFTypeRef);

// SAFETY: AXUIElementRef is a CF object; Accessibility calls are safe from any thread.
unsafe impl Send for Ax {}

impl Drop for Ax {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { CFRelease(self.0) };
    }
}

impl Clone for Ax {
    fn clone(&self) -> Self {
        // SAFETY: one more reference for the clone.
        unsafe { CFRetain(self.0) };
        Ax(self.0)
    }
}

fn cfs(s: &str) -> CFString {
    CFString::new(s)
}

impl Ax {
    fn app(pid: i32) -> Ax {
        // SAFETY: returns a new reference (create rule).
        let a = Ax(unsafe { AXUIElementCreateApplication(pid) });
        // SAFETY: plain setting on our element.
        unsafe { AXUIElementSetMessagingTimeout(a.0, AX_TIMEOUT) };
        a
    }

    fn system() -> Ax {
        // SAFETY: as above.
        Ax(unsafe { AXUIElementCreateSystemWide() })
    }

    fn get(&self, name: &str) -> Option<CFType> {
        let mut out: CFTypeRef = std::ptr::null();
        // SAFETY: copy rule; `out` is ours when the call succeeds.
        let err = unsafe {
            AXUIElementCopyAttributeValue(self.0, cfs(name).as_concrete_TypeRef(), &mut out)
        };
        (err == 0 && !out.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(out) })
    }

    fn set(&self, name: &str, value: &CFType) -> bool {
        // SAFETY: the value is a live CF object for the call.
        unsafe {
            AXUIElementSetAttributeValue(
                self.0,
                cfs(name).as_concrete_TypeRef(),
                value.as_CFTypeRef(),
            ) == 0
        }
    }

    fn set_bool(&self, name: &str, on: bool) -> bool {
        let b = if on {
            CFBoolean::true_value()
        } else {
            CFBoolean::false_value()
        };
        self.set(name, &b.as_CFType())
    }

    fn press(&self, action: &str) -> bool {
        // SAFETY: plain action on our element.
        unsafe { AXUIElementPerformAction(self.0, cfs(action).as_concrete_TypeRef()) == 0 }
    }

    fn string(&self, name: &str) -> String {
        self.get(name).map(|v| text_of(&v)).unwrap_or_default()
    }

    fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(|v| bool_of(&v))
    }

    fn element(&self, name: &str) -> Option<Ax> {
        self.get(name).and_then(|v| ax_of(&v))
    }

    fn elements(&self, name: &str) -> Vec<Ax> {
        self.get(name).map(|v| list_of(&v)).unwrap_or_default()
    }

    fn window_id(&self) -> Option<u64> {
        let mut id = 0u32;
        // SAFETY: fills a local number.
        (unsafe { _AXUIElementGetWindow(self.0, &mut id) } == 0 && id != 0).then_some(u64::from(id))
    }

    fn frame(&self) -> Option<Rect> {
        let p = self.get("AXPosition").and_then(|v| point_of(&v))?;
        let s = self.get("AXSize").and_then(|v| size_of(&v))?;
        Some(rect(p, s))
    }

    /// Several attributes at once (one trip to the program); missing ones are None.
    fn many(&self, names: &CFArray<CFString>) -> Vec<Option<CFType>> {
        let mut out: CFArrayRef = std::ptr::null();
        // SAFETY: copy rule; the names array lives for the call.
        let err = unsafe {
            AXUIElementCopyMultipleAttributeValues(self.0, names.as_concrete_TypeRef(), 0, &mut out)
        };
        if err != 0 || out.is_null() {
            // Some programs (WebKit's web parts) refuse the batch: one attribute at a time then.
            return names.iter().map(|n| self.get(&n.to_string())).collect();
        }
        // SAFETY: we own the returned array.
        let arr: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(out) };
        arr.iter()
            .map(|v| {
                let v: CFType = (*v).clone();
                // An AXValue of the "error" kind stands for a missing attribute.
                if is_ax_value(&v) && unsafe { AXValueGetType(v.as_CFTypeRef()) } == 5 {
                    None
                } else {
                    Some(v)
                }
            })
            .collect()
    }
}

fn is_ax_value(v: &CFType) -> bool {
    // SAFETY: plain type checks.
    unsafe { CFGetTypeID(v.as_CFTypeRef()) == AXValueGetTypeID() }
}

fn ax_of(v: &CFType) -> Option<Ax> {
    let r = v.as_CFTypeRef();
    if r.is_null() || v.instance_of::<CFString>() || is_ax_value(v) {
        return None;
    }
    // SAFETY: one more reference for the Ax we give out.
    unsafe { CFRetain(r) };
    Some(Ax(r))
}

fn list_of(v: &CFType) -> Vec<Ax> {
    array_of(v)
        .map(|a| a.iter().filter_map(|x| ax_of(&x)).collect())
        .unwrap_or_default()
}

fn array_of(v: &CFType) -> Option<CFArray<CFType>> {
    // SAFETY: the type is checked first; get rule (another reference).
    (unsafe { CFGetTypeID(v.as_CFTypeRef()) == CFArrayGetTypeID() })
        .then(|| unsafe { CFArray::wrap_under_get_rule(v.as_CFTypeRef() as CFArrayRef) })
}

fn dict_of(v: &CFType) -> Option<CFDictionary<CFString, CFType>> {
    // SAFETY: as above.
    (unsafe { CFGetTypeID(v.as_CFTypeRef()) == CFDictionaryGetTypeID() })
        .then(|| unsafe { CFDictionary::wrap_under_get_rule(v.as_CFTypeRef() as CFDictionaryRef) })
}

fn text_of(v: &CFType) -> String {
    if let Some(s) = v.downcast::<CFString>() {
        return s.to_string();
    }
    if let Some(n) = v.downcast::<CFNumber>() {
        if let Some(i) = n.to_i64()
            && n.to_f64().is_none_or(|f| f == i as f64)
        {
            return i.to_string();
        }
        if let Some(f) = n.to_f64() {
            return format!("{f:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string();
        }
    }
    String::new()
}

fn bool_of(v: &CFType) -> Option<bool> {
    if let Some(b) = v.downcast::<CFBoolean>() {
        return Some(bool::from(b));
    }
    v.downcast::<CFNumber>()
        .and_then(|n| n.to_i64())
        .map(|i| i != 0)
}

fn point_of(v: &CFType) -> Option<CGPoint> {
    let mut p = CGPoint::new(0.0, 0.0);
    // SAFETY: the type is checked by AXValueGetValue itself (false when it is not a point).
    (is_ax_value(v)
        && unsafe { AXValueGetValue(v.as_CFTypeRef(), AX_POINT, (&mut p as *mut CGPoint).cast()) })
    .then_some(p)
}

fn size_of(v: &CFType) -> Option<CGSize> {
    let mut s = CGSize::new(0.0, 0.0);
    // SAFETY: as above.
    (is_ax_value(v)
        && unsafe { AXValueGetValue(v.as_CFTypeRef(), AX_SIZE, (&mut s as *mut CGSize).cast()) })
    .then_some(s)
}

fn rect(p: CGPoint, s: CGSize) -> Rect {
    Rect {
        x: p.x.round() as i32,
        y: p.y.round() as i32,
        width: s.width.round() as i32,
        height: s.height.round() as i32,
    }
}

fn ax_point(x: f64, y: f64) -> CFType {
    let p = CGPoint::new(x, y);
    // SAFETY: create rule; AXValueCreate copies the point.
    unsafe {
        CFType::wrap_under_create_rule(AXValueCreate(AX_POINT, (&p as *const CGPoint).cast()))
    }
}

fn ax_size(w: f64, h: f64) -> CFType {
    let s = CGSize::new(w, h);
    // SAFETY: as above.
    unsafe { CFType::wrap_under_create_rule(AXValueCreate(AX_SIZE, (&s as *const CGSize).cast())) }
}

// ---- Permissions and the session ----

/// Whether Jagnar may use the mouse, keys and other programs' parts. Without it, macOS is asked to show its own
/// question (once per start; it shows it only while the answer is missing).
pub fn trusted() -> bool {
    // SAFETY: plain query.
    if unsafe { AXIsProcessTrusted() } {
        return true;
    }
    static ASKED: Mutex<bool> = Mutex::new(false);
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if !*asked {
        *asked = true;
        let opts = CFDictionary::from_CFType_pairs(&[(
            cfs("AXTrustedCheckOptionPrompt").as_CFType(),
            CFBoolean::true_value().as_CFType(),
        )]);
        // SAFETY: the dictionary lives for the call.
        unsafe { AXIsProcessTrustedWithOptions(opts.as_concrete_TypeRef()) };
    }
    false
}

/// Whether the two allows are on now (Screen Recording, Accessibility), asking macOS nothing.
pub fn allows_now() -> (bool, bool) {
    // SAFETY: plain queries.
    unsafe { (CGPreflightScreenCaptureAccess(), AXIsProcessTrusted()) }
}

fn may_record() -> bool {
    // SAFETY: plain query.
    if unsafe { CGPreflightScreenCaptureAccess() } {
        return true;
    }
    static ASKED: Mutex<bool> = Mutex::new(false);
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if !*asked {
        *asked = true;
        // SAFETY: shows macOS's own question once.
        unsafe { CGRequestScreenCaptureAccess() };
    }
    false
}

/// The signed-in session's state: None when this process has no screen (started by the system with nobody's
/// desktop, or over a plain remote shell without one).
fn session() -> Option<CFDictionary<CFString, CFType>> {
    // SAFETY: copy rule; null when there is no window session.
    let d = unsafe { CGSessionCopyCurrentDictionary() };
    (!d.is_null()).then(|| unsafe { CFDictionary::wrap_under_create_rule(d) })
}

pub fn locked() -> bool {
    session()
        .and_then(|d| {
            d.find(cfs("CGSSessionScreenIsLocked"))
                .map(|v| bool_of(&v).unwrap_or(false))
        })
        .unwrap_or(false)
}

// ---- V1 See ----

pub fn see(look: &Look) -> Result<Seen, String> {
    if session().is_none() {
        return Err("This Mac's Jagnar runs with nobody's desktop (started by the system, or nobody is signed in), \
                    so there is no screen to see. Sign in on the Mac, and it can see and use it."
            .into());
    }
    let look = look.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(look_here(&look));
    });
    rx.recv_timeout(PARTS_TIME + Duration::from_secs(15))
        .map_err(|_| "The screen did not answer in time.".to_string())?
}

fn look_here(look: &Look) -> Result<Seen, String> {
    let mut notes = Vec::new();
    if locked() {
        notes.push(
            "The screen is locked: the picture shows the lock screen, not the desktop.".into(),
        );
    }
    if !may_record() {
        notes.push(NEEDS_SCREEN_RECORDING.into());
    }
    let screens = screens(look.max_side, &mut notes)?;
    let (windows, mut axw) = windows();
    let elements = if look.windows_deep > 0 && look.max_elements > 0 {
        if trusted() {
            let front: Vec<(u64, i32)> = windows
                .iter()
                .filter(|w| !w.minimized)
                .take(look.windows_deep)
                .map(|w| (w.id, w.pid as i32))
                .collect();
            parts(&front, &mut axw, look.max_elements, &mut notes)
        } else {
            notes.push(NEEDS_ACCESSIBILITY.into());
            Vec::new()
        }
    } else {
        Vec::new()
    };
    Ok(Seen {
        screens,
        windows,
        elements,
        notes,
    })
}

fn displays() -> Vec<(CGDisplay, Rect)> {
    CGDisplay::active_displays()
        .unwrap_or_default()
        .into_iter()
        .map(|id| {
            let d = CGDisplay::new(id);
            let b = d.bounds();
            (d, rect(b.origin, b.size))
        })
        .collect()
}

fn screens(max_side: u32, notes: &mut Vec<String>) -> Result<Vec<Screen>, String> {
    let mut list: Vec<(bool, Rect)> = displays()
        .into_iter()
        .map(|(d, r)| (d.is_main(), r))
        .collect();
    if list.is_empty() {
        return Err("No screen was found.".into());
    }
    // The main screen first, as on Windows.
    list.sort_by_key(|(main, r)| (!*main, r.x, r.y));
    let dir = std::env::temp_dir().join(format!("jagnar-look-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mut out = Vec::new();
    for (index, (primary, r)) in list.into_iter().enumerate() {
        let (mut scale, mut png) = (1.0, String::new());
        if max_side > 0 {
            match shot(&dir, index, &r, max_side) {
                Ok((s, bytes)) => {
                    scale = s;
                    png = base64::engine::general_purpose::STANDARD.encode(bytes);
                }
                Err(e) => notes.push(format!("Screen {index}: no picture ({e}).")),
            }
        }
        out.push(Screen {
            index,
            primary,
            rect: r,
            scale,
            png,
        });
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(out)
}

/// A picture of one screen's rectangle, scaled to `max_side`: (picture pixels per point, PNG bytes).
fn shot(
    dir: &std::path::Path,
    index: usize,
    r: &Rect,
    max_side: u32,
) -> Result<(f64, Vec<u8>), String> {
    let file = dir.join(format!("screen-{index}.png"));
    let ok = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-x", "-t", "png"])
        .arg(format!("-R{},{},{},{}", r.x, r.y, r.width, r.height))
        .arg(&file)
        .output()
        .map_err(|e| e.to_string())?;
    if !file.exists() {
        return Err(String::from_utf8_lossy(&ok.stderr).trim().to_string());
    }
    let (w, h) = png_size(&std::fs::read(&file).map_err(|e| e.to_string())?)?;
    if w.max(h) > max_side {
        let _ = std::process::Command::new("/usr/bin/sips")
            .args(["-Z", &max_side.to_string()])
            .arg(&file)
            .output();
    }
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let (w, _) = png_size(&bytes)?;
    Ok((f64::from(w) / f64::from(r.width.max(1)), bytes))
}

/// Width and height from a PNG's header.
pub fn png_size(b: &[u8]) -> Result<(u32, u32), String> {
    if b.len() < 24 || &b[1..4] != b"PNG" {
        return Err("not a PNG picture".into());
    }
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Ok((n(16), n(20)))
}

/// One window's facts from Accessibility.
struct AxWindow {
    el: Ax,
    title: String,
    minimized: bool,
    full: bool,
}

/// The open windows, front first (minimized ones last), and each one's Accessibility element by id.
fn windows() -> (Vec<Window>, HashMap<u64, AxWindow>) {
    let trusted = trusted();
    let focused_pid = Ax::system()
        .element("AXFocusedApplication")
        .and_then(|a| {
            let mut pid = 0i32;
            // SAFETY: fills a local number.
            (unsafe { AXUIElementGetPid(a.0, &mut pid) } == 0).then_some(pid)
        })
        .unwrap_or(-1);
    let mut list = Vec::new();
    let mut seen_pids: Vec<(i32, String)> = Vec::new();
    for info in window_list(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0) {
        let num = |k: &str| {
            info.find(cfs(k))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_f64())
        };
        let txt = |k: &str| info.find(cfs(k)).map(|v| text_of(&v)).unwrap_or_default();
        if num("kCGWindowLayer") != Some(0.0) || num("kCGWindowAlpha").is_some_and(|a| a <= 0.0) {
            continue;
        }
        let Some(id) = num("kCGWindowNumber") else {
            continue;
        };
        let pid = num("kCGWindowOwnerPID").unwrap_or(0.0) as i32;
        let app = txt("kCGWindowOwnerName");
        let r = bounds_of(&info);
        if r.width <= 1 || r.height <= 1 {
            continue;
        }
        if !seen_pids.iter().any(|(p, _)| *p == pid) {
            seen_pids.push((pid, app.clone()));
        }
        list.push(Window {
            id: id as u64,
            title: txt("kCGWindowName"),
            app,
            pid: pid as u32,
            rect: r,
            focused: false,
            minimized: false,
            maximized: false,
        });
    }
    let mut axw: HashMap<u64, AxWindow> = HashMap::new();
    let mut focused_id = None;
    if trusted {
        // Regular apps with no window on screen may still have minimized ones.
        for (pid, name) in regular_apps() {
            if !seen_pids.iter().any(|(p, _)| *p == pid) {
                seen_pids.push((pid, name));
            }
        }
        for (pid, app_name) in &seen_pids {
            let app = Ax::app(*pid);
            let wins = ax_windows(*pid);
            if *pid == focused_pid
                && let Some(f) = app.element("AXFocusedWindow")
            {
                // SAFETY: plain comparison of two live CF objects.
                focused_id = wins
                    .iter()
                    .find(|(_, w)| unsafe { CFEqual(w.0, f.0) } != 0)
                    .map(|(id, _)| *id);
            }
            for (id, w) in wins {
                let minimized = w.flag("AXMinimized").unwrap_or(false);
                let full = w.flag("AXFullScreen").unwrap_or(false);
                let title = w.string("AXTitle");
                if minimized && !list.iter().any(|x| x.id == id) {
                    list.push(Window {
                        id,
                        title: title.clone(),
                        app: app_name.clone(),
                        pid: *pid as u32,
                        rect: w.frame().unwrap_or(Rect {
                            x: 0,
                            y: 0,
                            width: 0,
                            height: 0,
                        }),
                        focused: false,
                        minimized: true,
                        maximized: false,
                    });
                }
                axw.insert(
                    id,
                    AxWindow {
                        el: w,
                        title,
                        minimized,
                        full,
                    },
                );
            }
        }
    }
    // When the focused window is not matched as an object (TextEdit), the front app's frontmost window is the one
    // (the list is front first here).
    if focused_id.is_none() {
        focused_id = list
            .iter()
            .find(|w| w.pid as i32 == focused_pid && !w.minimized)
            .map(|w| w.id);
    }
    for w in &mut list {
        if let Some(a) = axw.get(&w.id) {
            if w.title.is_empty() {
                w.title = a.title.clone();
            }
            w.minimized = a.minimized;
            w.maximized = a.full;
        }
        w.focused = Some(w.id) == focused_id;
    }
    // Windows with no title and no Accessibility window are small helpers (status items, overlays).
    list.retain(|w| !w.title.is_empty() || axw.contains_key(&w.id));
    // The focused window first (the window list is already front first otherwise).
    list.sort_by_key(|w| (w.minimized, !w.focused));
    (list, axw)
}

fn bounds_of(info: &CFDictionary<CFString, CFType>) -> Rect {
    info.find(cfs("kCGWindowBounds"))
        .and_then(|v| dict_of(&v))
        .map(|d| {
            let g = |k: &str| {
                d.find(cfs(k))
                    .and_then(|n| n.downcast::<CFNumber>())
                    .and_then(|n| n.to_f64())
                    .unwrap_or(0.0)
            };
            Rect {
                x: g("X").round() as i32,
                y: g("Y").round() as i32,
                width: g("Width").round() as i32,
                height: g("Height").round() as i32,
            }
        })
        .unwrap_or(Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        })
}

/// An app's Accessibility windows with their window numbers. The number comes from the system when it gives it;
/// otherwise the app's window of the same place and size in the window list (or its only one left) is the one.
fn ax_windows(pid: i32) -> Vec<(u64, Ax)> {
    let wins = Ax::app(pid).elements("AXWindows");
    let mut cg: Vec<(u64, Rect)> = window_list(EXCLUDE_DESKTOP, 0)
        .iter()
        .filter(|d| {
            let n = |k: &str| {
                d.find(cfs(k))
                    .and_then(|v| v.downcast::<CFNumber>())
                    .and_then(|n| n.to_i64())
            };
            n("kCGWindowOwnerPID") == Some(i64::from(pid)) && n("kCGWindowLayer") == Some(0)
        })
        .filter_map(|d| {
            let id = d
                .find(cfs("kCGWindowNumber"))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_i64())?;
            Some((id as u64, bounds_of(d)))
        })
        .collect();
    let mut out = Vec::new();
    let mut rest = Vec::new();
    for w in wins {
        match w.window_id() {
            Some(id) => {
                cg.retain(|(c, _)| *c != id);
                out.push((id, w));
            }
            None => rest.push(w),
        }
    }
    let near = |a: &Rect, b: &Rect| {
        (a.x - b.x).abs() <= 2
            && (a.y - b.y).abs() <= 2
            && (a.width - b.width).abs() <= 2
            && (a.height - b.height).abs() <= 2
    };
    let mut unmatched = Vec::new();
    for w in rest {
        let f = w.frame();
        match f.and_then(|f| cg.iter().position(|(_, r)| near(r, &f))) {
            Some(i) => out.push((cg.remove(i).0, w)),
            None => unmatched.push(w),
        }
    }
    if unmatched.len() == 1 && cg.len() == 1 {
        out.push((cg[0].0, unmatched.remove(0)));
    }
    out
}

/// Pids and names of the apps that have windows of their own (layer 0) anywhere, on screen or not.
fn regular_apps() -> Vec<(i32, String)> {
    let mut out: Vec<(i32, String)> = Vec::new();
    for info in window_list(EXCLUDE_DESKTOP, 0) {
        let layer = info
            .find(cfs("kCGWindowLayer"))
            .and_then(|v| v.downcast::<CFNumber>())
            .and_then(|n| n.to_i64());
        let pid = info
            .find(cfs("kCGWindowOwnerPID"))
            .and_then(|v| v.downcast::<CFNumber>())
            .and_then(|n| n.to_i64());
        if layer == Some(0)
            && let Some(pid) = pid
            && !out.iter().any(|(p, _)| *p == pid as i32)
        {
            let name = info
                .find(cfs("kCGWindowOwnerName"))
                .map(|v| text_of(&v))
                .unwrap_or_default();
            out.push((pid as i32, name));
        }
    }
    out
}

fn window_list(option: u32, relative_to: u32) -> Vec<CFDictionary<CFString, CFType>> {
    // SAFETY: copy rule; null when the window server does not answer.
    let arr = unsafe { CGWindowListCopyWindowInfo(option, relative_to) };
    if arr.is_null() {
        return Vec::new();
    }
    // SAFETY: we own the array; each item is a dictionary we take another reference to.
    let arr: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(arr) };
    arr.iter().filter_map(|v| dict_of(&v)).collect()
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementGetPid(el: CFTypeRef, pid: *mut i32) -> i32;
}

/// Plain words for an Accessibility role, as Windows' parts are named (so the voice reads both the same way).
pub fn role_word(role: &str, subrole: &str) -> &'static str {
    match (role, subrole) {
        ("AXCheckBox", "AXToggle") => "button",
        (_, "AXSwitch") | ("AXCheckBox", _) => "check box",
        (_, "AXTabButton") => "tab item",
        (_, "AXSearchField") => "edit",
        ("AXButton" | "AXMenuButton" | "AXDisclosureTriangle" | "AXColorWell", _) => "button",
        ("AXTextField" | "AXTextArea" | "AXSecureTextField", _) => "edit",
        ("AXComboBox" | "AXPopUpButton", _) => "combo box",
        ("AXLink", _) => "hyperlink",
        ("AXStaticText" | "AXHeading", _) => "text",
        ("AXImage", _) => "image",
        ("AXRadioButton", _) => "radio button",
        ("AXMenuItem" | "AXMenuBarItem", _) => "menu item",
        ("AXMenu", _) => "menu",
        ("AXMenuBar", _) => "menu bar",
        ("AXList", _) => "list",
        ("AXRow", "AXOutlineRow") => "tree item",
        ("AXRow" | "AXCell", _) => "list item",
        ("AXTable" | "AXGrid", _) => "table",
        ("AXOutline" | "AXBrowser", _) => "tree",
        ("AXTabGroup", _) => "tab",
        ("AXToolbar", _) => "tool bar",
        ("AXSlider", _) => "slider",
        ("AXIncrementor" | "AXStepper", _) => "spinner",
        ("AXProgressIndicator" | "AXBusyIndicator" | "AXLevelIndicator", _) => "progress bar",
        ("AXWebArea", _) => "document",
        ("AXScrollBar", _) => "scroll bar",
        ("AXSplitter", _) => "separator",
        ("AXValueIndicator", _) => "thumb",
        ("AXWindow" | "AXSheet" | "AXDrawer", _) => "window",
        ("AXScrollArea" | "AXSplitGroup" | "AXLayoutArea" | "AXLayoutItem", _) => "pane",
        ("AXGroup" | "AXRadioGroup" | "AXUnknown", _) => "group",
        ("AXDateField" | "AXTimeField", _) => "edit",
        _ => "custom",
    }
}

/// Apps already asked to build their whole Accessibility tree (browsers and Electron apps build it only when asked).
static WOKEN: Mutex<Option<HashSet<i32>>> = Mutex::new(None);

fn wake(pid: i32) -> bool {
    let mut w = WOKEN.lock().unwrap_or_else(|e| e.into_inner());
    let set = w.get_or_insert_with(HashSet::new);
    if !set.insert(pid) {
        return false;
    }
    let app = Ax::app(pid);
    let a = app.set_bool("AXEnhancedUserInterface", true);
    let b = app.set_bool("AXManualAccessibility", true);
    a || b
}

const ATTRS: [&str; 11] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXFocused",
    "AXChildren",
    "AXPlaceholderValue",
];

fn parts(
    front: &[(u64, i32)],
    axw: &mut HashMap<u64, AxWindow>,
    max: usize,
    notes: &mut Vec<String>,
) -> Vec<Element> {
    let names: CFArray<CFString> = CFArray::from_CFTypes(&ATTRS.map(cfs));
    let until = Instant::now() + PARTS_TIME;
    let mut out = Vec::new();
    for (i, (id, pid)) in front.iter().enumerate() {
        let Some(win) = axw.get(id) else { continue };
        let el = win.el.clone();
        let fresh = wake(*pid);
        let start = out.len();
        walk(&el, *id, &names, 0, &mut out, max, until);
        // A browser or Electron app just asked builds its parts a moment later: read once more.
        if fresh && out.len() - start < 12 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(600));
            out.truncate(start);
            walk(&el, *id, &names, 0, &mut out, max, until);
        }
        // The front app's menu bar (File, Edit ...) belongs to its front window here.
        if i == 0
            && let Some(bar) = Ax::app(*pid).element("AXMenuBar")
        {
            for item in bar.elements("AXChildren") {
                let name = item.string("AXTitle");
                if let (false, Some(r)) = (name.is_empty() || name == "Apple", item.frame()) {
                    out.push(Element {
                        window: *id,
                        role: "menu item".into(),
                        name: clip(&name),
                        value: String::new(),
                        state: None,
                        rect: r,
                        enabled: true,
                        focused: false,
                        password: false,
                    });
                }
            }
        }
        if out.len() >= max {
            notes.push(format!("Only the first {max} parts are given."));
            break;
        }
        if Instant::now() >= until {
            notes.push("A window took too long to answer; some of its parts are left out.".into());
            break;
        }
    }
    out.truncate(max);
    out
}

fn walk(
    el: &Ax,
    window: u64,
    names: &CFArray<CFString>,
    depth: usize,
    out: &mut Vec<Element>,
    max: usize,
    until: Instant,
) {
    if depth > 60 || out.len() >= max || Instant::now() >= until {
        return;
    }
    let v = el.many(names);
    let s = |i: usize| v[i].as_ref().map(text_of).unwrap_or_default();
    let (role, subrole) = (s(0), s(1));
    let password = role == "AXSecureTextField" || subrole == "AXSecureTextField";
    let word = role_word(&role, &subrole);
    let raw_value = if password { String::new() } else { s(4) };
    let mut name = s(2);
    if name.trim().is_empty() {
        name = s(3);
    }
    if name.trim().is_empty() && word == "text" {
        name = raw_value.clone();
    }
    if name.trim().is_empty() {
        name = s(10);
    }
    // A window's own buttons have no title: their kind names them.
    if name.trim().is_empty() {
        name = match subrole.as_str() {
            "AXCloseButton" => "Close",
            "AXMinimizeButton" => "Minimize",
            "AXZoomButton" => "Zoom",
            "AXFullScreenButton" => "Full screen",
            _ => "",
        }
        .to_string();
    }
    let toggle = subrole == "AXToggle";
    let (value, state) = match word {
        _ if toggle => (
            String::new(),
            match raw_value.as_str() {
                "1" => Some("on".to_string()),
                "0" => Some("off".to_string()),
                _ => None,
            },
        ),
        "check box" | "radio button" | "tab item" => (
            String::new(),
            match raw_value.as_str() {
                "1" => Some("on".to_string()),
                "0" => Some("off".to_string()),
                "2" => Some("mixed".to_string()),
                _ => None,
            },
        ),
        "text" => (String::new(), None),
        "edit" | "combo box" | "slider" | "spinner" | "progress bar" => (raw_value, None),
        _ => (String::new(), None),
    };
    let r = match (
        v[5].as_ref().and_then(point_of),
        v[6].as_ref().and_then(size_of),
    ) {
        (Some(p), Some(sz)) => rect(p, sz),
        _ => Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        },
    };
    let name = clip(&name);
    let value = clip(&value);
    if depth > 0 && worth_giving(word, &name, &value, &r) {
        out.push(Element {
            window,
            role: word.to_string(),
            name,
            value,
            state,
            rect: r,
            enabled: v[7].as_ref().and_then(bool_of).unwrap_or(true),
            focused: v[8].as_ref().and_then(bool_of).unwrap_or(false),
            password,
        });
    }
    // A text's own parts are its words and lines: nothing more to read inside.
    if word == "text" && role == "AXStaticText" {
        return;
    }
    for c in v[9].as_ref().map(list_of).unwrap_or_default() {
        walk(&c, window, names, depth + 1, out, max, until);
        if out.len() >= max || Instant::now() >= until {
            return;
        }
    }
}

// ---- V2 Act ----

/// Where Jagnar's last act left the pointer, and when. Older than this, it no longer counts.
static LAST: Mutex<Option<(CGPoint, Instant)>> = Mutex::new(None);
const LAST_COUNTS: Duration = Duration::from_secs(120);

fn source() -> Result<CGEventSource, String> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| "macOS gave no event source.".to_string())
}

fn cursor() -> CGPoint {
    source()
        .ok()
        .and_then(|s| CGEvent::new(s).ok())
        .map(|e| e.location())
        .unwrap_or(CGPoint::new(0.0, 0.0))
}

fn guard() -> Result<(), String> {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, at)) = *last
        && at.elapsed() < LAST_COUNTS
    {
        let now = cursor();
        if crate::screen_act::moved_away((p.x, p.y), (now.x, now.y)) {
            *last = None;
            return Err(format!("{STOPPED}, so Jagnar left it to you."));
        }
    }
    Ok(())
}

fn remember() {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((cursor(), Instant::now()));
    keep_awake(Duration::from_secs(5 * 60));
}

/// Forgets where Jagnar's last act left the pointer: the user's Allow for an asked act moved it to press Allow.
pub fn forget() {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

static AWAKE_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Keeps the Mac awake and its screen on until `for_` from now (macOS's own `caffeinate`, which ends by itself).
pub fn keep_awake(for_: Duration) {
    let until = Instant::now() + for_;
    let mut awake = AWAKE_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
    // A running caffeinate that lasts at least another minute beyond what is asked is enough.
    if awake.is_some_and(|u| u >= until) {
        return;
    }
    *awake = Some(until + Duration::from_secs(60));
    let _ = std::process::Command::new("/usr/bin/caffeinate")
        .args(["-d", "-i", "-u", "-t", &(for_.as_secs() + 60).to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|mut c| {
            std::thread::spawn(move || {
                let _ = c.wait();
            })
        });
}

fn on_screen(x: i32, y: i32) -> Result<(), String> {
    let ds = displays();
    if ds
        .iter()
        .any(|(_, r)| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
    {
        return Ok(());
    }
    Err(format!(
        "{x},{y} is outside every screen, so there is nothing there to use: the place was worked out wrong. Look \
         again and take the place from the new look."
    ))
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn post(e: CGEvent) {
    e.post(CGEventTapLocation::HID);
}

fn mouse(kind: CGEventType, x: f64, y: f64, b: CGMouseButton, clicks: i64) -> Result<(), String> {
    let e = CGEvent::new_mouse_event(source()?, kind, CGPoint::new(x, y), b)
        .map_err(|_| "macOS did not take the mouse event.".to_string())?;
    if clicks > 0 {
        e.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
    }
    post(e);
    Ok(())
}

fn kinds(b: Button) -> (CGEventType, CGEventType, CGEventType, CGMouseButton) {
    match b {
        Button::Left => (
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::LeftMouseDragged,
            CGMouseButton::Left,
        ),
        Button::Right => (
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::RightMouseDragged,
            CGMouseButton::Right,
        ),
        Button::Middle => (
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGEventType::OtherMouseDragged,
            CGMouseButton::Center,
        ),
    }
}

fn point_to(x: i32, y: i32) -> Result<(), String> {
    on_screen(x, y)?;
    mouse(
        CGEventType::MouseMoved,
        f64::from(x),
        f64::from(y),
        CGMouseButton::Left,
        0,
    )
}

pub fn act(a: &Act) -> Result<Value, String> {
    if !matches!(a, Act::Cursor | Act::Awake { .. }) {
        if session().is_none() {
            return Err("This Mac's Jagnar runs with nobody's desktop, so there is no screen to use. Sign in on the \
                        Mac, and it can use it."
                .into());
        }
        if !trusted() {
            return Err(NEEDS_ACCESSIBILITY.into());
        }
    }
    if !matches!(a, Act::Cursor | Act::Window { .. } | Act::Awake { .. }) {
        if locked() {
            return Err(LOCKED.into());
        }
        guard()?;
    }
    let done = match a {
        Act::Cursor => {
            let p = cursor();
            return Ok(json!({"x": p.x.round() as i32, "y": p.y.round() as i32}));
        }
        Act::Awake { minutes } => {
            let minutes = (*minutes).clamp(1, 240);
            keep_awake(Duration::from_secs(u64::from(minutes) * 60));
            return Ok(json!({"done": format!("The Mac stays awake for {minutes} minutes.")}));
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
            point_to(*x, *y)?;
            pause(40);
            let (down, up, _, b) = kinds(*button);
            let (fx, fy) = (f64::from(*x), f64::from(*y));
            for i in 1..=i64::from((*count).clamp(1, 3)) {
                if i > 1 {
                    pause(40);
                }
                mouse(down, fx, fy, b, i)?;
                mouse(up, fx, fy, b, i)?;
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
            point_to(*x, *y)?;
            pause(40);
            let (down, up, dragged, b) = kinds(*button);
            mouse(down, f64::from(*x), f64::from(*y), b, 1)?;
            const STEPS: i32 = 12;
            for i in 1..=STEPS {
                pause(15);
                let (px, py) = (x + (to_x - x) * i / STEPS, y + (to_y - y) * i / STEPS);
                mouse(dragged, f64::from(px), f64::from(py), b, 0)?;
            }
            pause(40);
            mouse(up, f64::from(*to_x), f64::from(*to_y), b, 1)?;
            format!("Dragged from {x},{y} to {to_x},{to_y}.")
        }
        Act::Scroll { x, y, dx, dy } => {
            point_to(*x, *y)?;
            pause(30);
            // One notch = three lines, as a wheel; macOS counts up as positive.
            // SAFETY: a new event (create rule), posted and released here; no source = the system's own.
            unsafe {
                let e = CGEventCreateScrollWheelEvent(
                    std::ptr::null(),
                    SCROLL_LINES,
                    2,
                    -dy * 3,
                    -dx * 3,
                );
                if e.is_null() {
                    return Err("macOS did not take the scroll.".into());
                }
                CGEventPost(0, e);
                CFRelease(e);
            }
            format!("Scrolled at {x},{y}.")
        }
        Act::Type { text } => {
            type_text(text)?;
            format!("Typed {} characters.", text.chars().count())
        }
        Act::Keys { keys } => {
            let chords = parse_keys(keys)?;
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

// ---- Keys ----

const CMD: u16 = 55;
const SHIFT: u16 = 56;
const OPTION: u16 = 58;
const CONTROL: u16 = 59;

/// The Mac key code of a letter, digit or sign on a US keyboard, and whether Shift gives it there.
pub fn us_key(c: char) -> Option<(u16, bool)> {
    const BASE: &str = "asdfhgzxcv\u{0}bqweryt123465=97-80]ou[ip\u{0}lj'k;\\,/nm.\u{0}\u{0}`";
    const SHIFTED: [(char, char); 21] = [
        ('~', '`'),
        ('!', '1'),
        ('@', '2'),
        ('#', '3'),
        ('$', '4'),
        ('%', '5'),
        ('^', '6'),
        ('&', '7'),
        ('*', '8'),
        ('(', '9'),
        (')', '0'),
        ('_', '-'),
        ('+', '='),
        ('{', '['),
        ('}', ']'),
        ('|', '\\'),
        (':', ';'),
        ('"', '\''),
        ('<', ','),
        ('>', '.'),
        ('?', '/'),
    ];
    let (base, shift) = if c.is_ascii_uppercase() {
        (c.to_ascii_lowercase(), true)
    } else if let Some((_, b)) = SHIFTED.iter().find(|(s, _)| *s == c) {
        (*b, true)
    } else {
        (c, false)
    };
    if base == '\u{0}' {
        return None;
    }
    BASE.chars()
        .position(|k| k == base)
        .map(|i| (i as u16, shift))
}

/// A Windows virtual key (as `parse_keys` gives it) as the Mac's key code and the flag it holds, if any.
pub fn mac_key(vk: u16) -> Option<u16> {
    Some(match vk {
        0x41..=0x5A => us_key((vk as u8 as char).to_ascii_lowercase())?.0,
        0x30..=0x39 => us_key(vk as u8 as char)?.0,
        0x70..=0x83 => [
            122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80,
            90,
        ][usize::from(vk - 0x70)],
        0x0D => 36,
        0x09 => 48,
        0x1B => 53,
        0x20 => 49,
        0x08 => 51,
        0x2E => 117,
        0x2D => 114,
        0x24 => 115,
        0x23 => 119,
        0x21 => 116,
        0x22 => 121,
        0x25 => 123,
        0x27 => 124,
        0x28 => 125,
        0x26 => 126,
        0x14 => 57,
        0xBB => 24,
        0xBD => 27,
        0xAF => 72,
        0xAE => 73,
        0xAD => 74,
        0x11 => CONTROL,
        0x10 => SHIFT,
        0x12 => OPTION,
        0x5B => CMD,
        _ => return None,
    })
}

fn flag_of(code: u16) -> CGEventFlags {
    match code {
        CMD => CGEventFlags::CGEventFlagCommand,
        SHIFT => CGEventFlags::CGEventFlagShift,
        OPTION => CGEventFlags::CGEventFlagAlternate,
        CONTROL => CGEventFlags::CGEventFlagControl,
        _ => CGEventFlags::CGEventFlagNull,
    }
}

fn key_event(code: u16, down: bool, flags: CGEventFlags, text: Option<&str>) -> Result<(), String> {
    let e = CGEvent::new_keyboard_event(source()?, code, down)
        .map_err(|_| "macOS did not take the key.".to_string())?;
    e.set_flags(flags);
    if let Some(t) = text {
        e.set_string(t);
    }
    post(e);
    Ok(())
}

fn press(c: &Chord) -> Result<(), String> {
    let mut mods: Vec<u16> = Vec::new();
    for m in &c.mods {
        mods.push(mac_key(*m).ok_or("A held key has no Mac key.")?);
    }
    let (code, text) = match c.key {
        Key::Vk(vk) => (
            mac_key(vk).ok_or_else(|| "That key is not on a Mac keyboard.".to_string())?,
            None,
        ),
        Key::Char(ch) => match us_key(ch) {
            Some((code, shift)) => {
                if shift && !mods.contains(&SHIFT) {
                    mods.push(SHIFT);
                }
                (code, None)
            }
            None => (0, Some(ch.to_string())),
        },
    };
    let mut flags = CGEventFlags::CGEventFlagNull;
    for m in &mods {
        flags |= flag_of(*m);
        key_event(*m, true, flags, None)?;
    }
    if !mods.contains(&code) {
        key_event(code, true, flags, text.as_deref())?;
        pause(10);
        key_event(code, false, flags, text.as_deref())?;
    }
    for m in mods.iter().rev() {
        flags.remove(flag_of(*m));
        key_event(*m, false, flags, None)?;
    }
    Ok(())
}

/// Text typed as it is: each character as its own key press carrying the character (any language); letters and
/// signs of a US keyboard also carry their key, as some windows (system dialogs) read only the key.
fn type_text(text: &str) -> Result<(), String> {
    for ch in text.chars() {
        match ch {
            '\r' => continue,
            '\n' => {
                key_event(36, true, CGEventFlags::CGEventFlagNull, None)?;
                key_event(36, false, CGEventFlags::CGEventFlagNull, None)?;
            }
            '\t' => {
                key_event(48, true, CGEventFlags::CGEventFlagNull, None)?;
                key_event(48, false, CGEventFlags::CGEventFlagNull, None)?;
            }
            c => {
                let s = c.to_string();
                let (code, shift) = if c == ' ' {
                    (49, false)
                } else {
                    us_key(c).unwrap_or((0, false))
                };
                let flags = if shift {
                    CGEventFlags::CGEventFlagShift
                } else {
                    CGEventFlags::CGEventFlagNull
                };
                key_event(code, true, flags, Some(&s))?;
                key_event(code, false, flags, Some(&s))?;
            }
        }
        pause(4);
    }
    Ok(())
}

// ---- Windows ----

/// A window's frame before Jagnar zoomed it, for "restore".
static BEFORE_ZOOM: Mutex<Option<HashMap<u64, Rect>>> = Mutex::new(None);

/// The owner pid and Accessibility element of a window by its number.
fn find_window(id: u64) -> Result<(i32, String, Ax), String> {
    // Every window (a minimized one is not in the on-screen list), the one with this number.
    let info: Vec<_> = window_list(EXCLUDE_DESKTOP, 0)
        .into_iter()
        .filter(|d| {
            d.find(cfs("kCGWindowNumber"))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_i64())
                == Some(id as i64)
        })
        .collect();
    let pid = info
        .first()
        .and_then(|d| {
            d.find(cfs("kCGWindowOwnerPID"))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_i64())
        })
        .ok_or("That window is not open any more.")? as i32;
    let app_name = info
        .first()
        .and_then(|d| d.find(cfs("kCGWindowOwnerName")).map(|v| text_of(&v)))
        .unwrap_or_default();
    let w = ax_windows(pid)
        .into_iter()
        .find(|(w, _)| *w == id)
        .map(|(_, w)| w)
        .ok_or("That window cannot be reached (it has no Accessibility window).")?;
    Ok((pid, app_name, w))
}

/// Places (and sizes) a window: place first, then size; a window still settling drops a change made too soon, so
/// both are set again after a moment until they hold (three tries). Whether the place held.
fn set_frame(w: &Ax, x: i32, y: i32, size: Option<(i32, i32)>) -> bool {
    let place = ax_point(f64::from(x), f64::from(y));
    for _ in 0..3 {
        w.set("AXPosition", &place);
        pause(120);
        if let Some((wd, ht)) = size {
            w.set("AXSize", &ax_size(f64::from(wd), f64::from(ht)));
            pause(120);
        }
        if w.frame().is_some_and(|f| f.x == x && f.y == y) {
            // The size once more after a moment: it may still have been cut by the old place (macOS keeps the
            // height above the Dock, so the size itself cannot be checked).
            if let Some((wd, ht)) = size {
                pause(150);
                w.set("AXSize", &ax_size(f64::from(wd), f64::from(ht)));
            }
            return true;
        }
    }
    false
}

fn window(
    id: u64,
    action: &str,
    x: Option<i32>,
    y: Option<i32>,
    width: Option<i32>,
    height: Option<i32>,
) -> Result<String, String> {
    let (pid, app_name, w) = find_window(id)?;
    let title = {
        let t = w.string("AXTitle");
        if t.is_empty() { app_name.clone() } else { t }
    };
    let app = Ax::app(pid);
    match action {
        "focus" => {
            if w.flag("AXMinimized") == Some(true) {
                w.set_bool("AXMinimized", false);
            }
            app.set_bool("AXFrontmost", true);
            w.press("AXRaise");
            w.set_bool("AXMain", true);
            pause(150);
            let front = Ax::system().element("AXFocusedApplication").and_then(|a| {
                let mut p = 0i32;
                // SAFETY: fills a local number.
                (unsafe { AXUIElementGetPid(a.0, &mut p) } == 0).then_some(p)
            });
            if front != Some(pid) {
                // Bring the app forward the way the Dock does.
                let _ = std::process::Command::new("/usr/bin/open")
                    .args(["-a", &app_name])
                    .output();
                pause(200);
                w.press("AXRaise");
            }
            Ok(format!("\"{title}\" is in front."))
        }
        "minimize" => {
            w.set_bool("AXMinimized", true);
            Ok(format!("Minimized \"{title}\"."))
        }
        "maximize" => {
            let r = w.frame().ok_or("That window gave no place.")?;
            let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
            let ds = displays();
            let screen = ds
                .iter()
                .find(|(_, d)| cx >= d.x && cy >= d.y && cx < d.x + d.width && cy < d.y + d.height)
                .or(ds.first())
                .map(|(_, d)| d.clone())
                .ok_or("No screen was found.")?;
            BEFORE_ZOOM
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(id, r);
            // The menu bar stays visible at the top of each screen (its real height: macOS refuses a place under
            // it, and its height differs between Macs).
            let menu_bar = app
                .element("AXMenuBar")
                .and_then(|b| b.frame())
                .map(|r| r.height)
                .filter(|h| (20..=60).contains(h))
                .unwrap_or(30);
            set_frame(
                &w,
                screen.x,
                screen.y + menu_bar,
                Some((screen.width, screen.height - menu_bar)),
            );
            Ok(format!("Maximized \"{title}\"."))
        }
        "restore" => {
            if w.flag("AXMinimized") == Some(true) {
                w.set_bool("AXMinimized", false);
            } else if w.flag("AXFullScreen") == Some(true) {
                w.set_bool("AXFullScreen", false);
            } else if let Some(r) = BEFORE_ZOOM
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
                .and_then(|m| m.remove(&id))
            {
                set_frame(&w, r.x, r.y, Some((r.width, r.height)));
            }
            Ok(format!("Restored \"{title}\"."))
        }
        "move" => {
            let (Some(x), Some(y)) = (x, y) else {
                return Err("Moving a window needs x and y.".into());
            };
            if !set_frame(&w, x, y, width.zip(height)) {
                return Err(format!("\"{title}\" could not be moved there."));
            }
            Ok(format!("Moved \"{title}\" to {x},{y}."))
        }
        "close" => {
            let b = w
                .element("AXCloseButton")
                .ok_or_else(|| format!("\"{title}\" has no close button."))?;
            if !b.press("AXPress") {
                return Err(format!("\"{title}\" could not be closed."));
            }
            Ok(format!("Asked \"{title}\" to close."))
        }
        "hide" | "show" => {
            if !app_name.to_lowercase().starts_with("jagnar") {
                return Err("Only Jagnar's own windows are hidden or shown this way.".into());
            }
            app.set_bool("AXHidden", action == "hide");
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

/// The windows on screen, front first, as (owner's pid, place in points), for the face's "is Jagnar covered" check
/// (window_cover.rs). Only plain app windows (layer 0, not see-through); no names are read, so no permission is needed.
pub fn front_windows() -> Option<Vec<(u32, Rect)>> {
    let mut out = Vec::new();
    for info in window_list(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0) {
        let num = |k: &str| {
            info.find(cfs(k))
                .and_then(|v| v.downcast::<CFNumber>())
                .and_then(|n| n.to_f64())
        };
        if num("kCGWindowLayer") != Some(0.0) || num("kCGWindowAlpha").is_some_and(|a| a <= 0.05) {
            continue;
        }
        let r = bounds_of(&info);
        if r.width <= 1 || r.height <= 1 {
            continue;
        }
        out.push((num("kCGWindowOwnerPID").unwrap_or(0.0) as u32, r));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_keys_match_the_mac_key_codes() {
        assert_eq!(us_key('a'), Some((0, false)));
        assert_eq!(us_key('A'), Some((0, true)));
        assert_eq!(us_key('v'), Some((9, false)));
        assert_eq!(us_key('b'), Some((11, false)));
        assert_eq!(us_key('q'), Some((12, false)));
        assert_eq!(us_key('1'), Some((18, false)));
        assert_eq!(us_key('5'), Some((23, false)));
        assert_eq!(us_key('0'), Some((29, false)));
        assert_eq!(us_key('l'), Some((37, false)));
        assert_eq!(us_key('/'), Some((44, false)));
        assert_eq!(us_key('?'), Some((44, true)));
        assert_eq!(us_key('m'), Some((46, false)));
        assert_eq!(us_key('.'), Some((47, false)));
        assert_eq!(us_key('`'), Some((50, false)));
        assert_eq!(us_key('é'), None);
    }

    #[test]
    fn windows_keys_become_mac_keys() {
        let c = &parse_keys("cmd+l").unwrap()[0];
        assert_eq!(mac_key(c.mods[0]), Some(CMD));
        assert_eq!(c.key, Key::Vk(0x4C));
        assert_eq!(mac_key(0x4C), Some(37));
        assert_eq!(mac_key(0x0D), Some(36));
        assert_eq!(mac_key(0x70), Some(122));
        assert_eq!(mac_key(0x7B), Some(111));
        assert_eq!(mac_key(0x26), Some(126));
        assert_eq!(mac_key(0x5D), None);
    }

    #[test]
    fn roles_read_as_on_windows() {
        assert_eq!(role_word("AXButton", ""), "button");
        assert_eq!(role_word("AXTextField", "AXSearchField"), "edit");
        assert_eq!(role_word("AXRadioButton", "AXTabButton"), "tab item");
        assert_eq!(role_word("AXCheckBox", "AXSwitch"), "check box");
        assert_eq!(role_word("AXCheckBox", "AXToggle"), "button");
        assert_eq!(role_word("AXLink", ""), "hyperlink");
        assert_eq!(role_word("AXStaticText", ""), "text");
        assert_eq!(role_word("AXRow", "AXOutlineRow"), "tree item");
        assert_eq!(role_word("AXWebArea", ""), "document");
    }

    #[test]
    fn png_size_reads_the_header() {
        let mut b = vec![
            0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        ];
        b.extend(1568u32.to_be_bytes());
        b.extend(980u32.to_be_bytes());
        assert_eq!(png_size(&b), Ok((1568, 980)));
        assert!(png_size(b"nope").is_err());
    }

    /// By hand on a Mac with a desktop: cargo test --lib screen_mac::tests::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live() {
        let t = Instant::now();
        let s = see(&Look::default()).expect("a look");
        eprintln!("look took {:?}", t.elapsed());
        for sc in &s.screens {
            eprintln!(
                "screen {} main={} {:?} scale {:.3} png {} chars",
                sc.index,
                sc.primary,
                sc.rect,
                sc.scale,
                sc.png.len()
            );
        }
        for w in s.windows.iter().take(12) {
            eprintln!(
                "window {} [{}] {:?} focused={} min={} {:?}",
                w.id, w.app, w.title, w.focused, w.minimized, w.rect
            );
        }
        for e in s.elements.iter().take(60) {
            eprintln!(
                "  {} {:?} = {:?} {:?} {:?}",
                e.role, e.name, e.value, e.state, e.rect
            );
        }
        eprintln!("{} parts; notes: {:?}", s.elements.len(), s.notes);
        let c = act(&Act::Cursor).expect("cursor");
        eprintln!("cursor {c}");
        assert!(!s.screens.is_empty());
    }
}
